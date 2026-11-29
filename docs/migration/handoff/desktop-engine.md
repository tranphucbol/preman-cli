# Desktop engine round: the real engine behind `engine` and `intent`

Branch `rust/desktop-engine`, from `44f9ce2`. The Tauri shell now reads, edits and writes a real
workspace when `PREMAN_WORKSPACE` names one: the catalog comes from disk, Save writes the file,
the sidebar's create, rename, move, delete and reorder change the tree on disk, and an edit made
outside the app comes back as a new catalog plus an `external-change` push. Without
`PREMAN_WORKSPACE` the app is round 3's sample shell, so the e2e suite runs unchanged. Runs are
not part of this round: they need the run side of `core/api` (MAP wave 5).

## What landed

### `rust/core-api-rs`, the read side of `packages/core/src/api` and the engine host

A plain rlib with no napi bridge, the way the desktop crates depend on the core ports (RULES:
dependency crates keep napi behind a default feature; this one has none because nothing in
TypeScript calls it). Ported as cargo tests against the TypeScript's own fixtures (ADR-028), not
through `rust-anything gate`.

| TypeScript | Rust | What |
| --- | --- | --- |
| `api/catalog.ts` | `catalog.rs` | `buildCatalog`, `refreshCatalog` (request-only, surroundings-only or structural) |
| `api/mutate.ts` | `mutate.rs` | field edits, definition edits and seeding, `replaceFileText`, create/duplicate request, folder, collection, environment, rename, move, delete, reorder |
| `api/variables.ts`, `api/preview.ts`, `api/environments.ts` (write) | `variables.rs` | the variable layers and bindings, collection and environment writes, `previewText` |
| `api/grep.ts` | `grep.rs` | field-path search over request and definition files, UTF-16 offsets |
| `api/git.ts` | `git.rs` | `git status --porcelain=v1 -z -b -uall`, 5 s timeout, 4 MB cap |
| `api/watch.ts` | `watch.rs` | `notify` (FSEvents on macOS), 50 ms debounce, degraded messages |
| `desktop/src/engine/host.ts` | `host.rs` | `EngineHost`: cached catalog, watcher, own-write filtering, git-status debounce (400 ms), node-id resolution, every call `host.ts` answers except runs, protos and bodies |

Not ported, because the host does not call them: `inspect.ts` (`describeWorkspace`, the CLI's
`list`), `select.ts` / `selection.ts` (ambiguity ports for runs) and `environments.ts`'s
`selectEnvironment` (the run side picks the environment).

`build_catalog` lists the tree first, then reads every request header at once on up to eight
threads, then emits. Errors are raised during emission, in the same order the TypeScript throws
them (the first broken entry of a directory in `readdir` order, directories in tree order);
`given_many_requests_and_two_broken_…` pins that.

### `rust/core-yaml-rs`

- `edit_in.rs`: yaml's `doc.setIn` / `doc.deleteIn` followed by `toString`, done as splices of
  the original text (ADR-013): a replaced block pair is re-emitted at its key's column, a new
  pair goes after the map's last line, block sequence items are replaced or appended, and a
  delete removes whole lines. Flow collections, aliases, sparse indexes and deleting a map's last
  entry fall back to re-printing the document. Errors are yaml's own text.
- `Value::from_json`, `Map::get_mut`, `Map::remove`; a few `edit.rs` helpers became `pub(crate)`.

### Desktop shell (`rust/desktop/app`)

- `live.rs`: `Live(Option<EngineHost>)`, opened from `PREMAN_WORKSPACE`. It converts between
  the protocol crate's types and core-api-rs's with a serde round trip, the same JSON on both
  sides. It answers `engine` for `catalog`, `git-status`, `read-node`, `write-node`,
  `write-text` and `mutate`. Body calls fall through to the stub's `BodyStore`, and anything else
  is an `EngineError`, "the desktop engine does not do this yet". Host pushes become events:
  catalogs go out on the existing `catalog` event (the page already re-renders on it), and
  external changes, git status and degraded on `engine-push`.
- `main.rs`: the `intent` command now returns `Option<EngineResponse>`. In sample mode it returns
  `None` and behaves as before. With a real workspace, `save` answers the re-read `NodeDocument`,
  `apply` answers the last op's `MutateResult` (it stops at the first failing op), and `send`
  answers an error (runs wait for wave 5). The stub's run playback only runs in sample mode. A
  catalog that cannot be built is a `degraded` push and a `null` catalog.

### UI (`rust/desktop/ui`)

- `bridge::intent_answer::<T>(Intent) -> Result<Option<T>, EngineError>`: an intent that waits
  for what it did, used by save, apply and send. Plain `bridge::intent` stays fire-and-forget.
- `session.rs`: a save keeps the engine's re-read document as the tab's new baseline, falling
  back to the local projection when the answer is `None` (sample mode). A failed save shows the
  failure banner and keeps the draft dirty. A failed send drops its pending mark. Pushes are
  routed the way `stores/session.ts` routes them: `external-change` reloads a clean open tab and
  marks a dirty one conflicted, `git-status` re-decorates the tree, and `degraded` shows the
  failure banner.
- `request_editor.rs` + `model/tabs.rs`: Electron's conflict banner, "This file changed on disk
  while you were editing it.", with Take theirs (discard, reload) and Keep mine (`#conflict-banner`,
  `#conflict-theirs`, `#conflict-mine`). `Tab.conflicted` is cleared by a save, a discard and
  Keep mine.

## Tests

- `rust/core-api-rs`: 73 cargo tests. `tests/catalog.rs` (15): `build_catalog` of
  `test/fixtures/ws` and `http-ws` equals `protocol/fixtures/{ws,http-ws}.catalog.json` (written
  by the TypeScript engine); refresh cases; grep; the parallel read's order and errors.
  `tests/mutate.rs` (43): `test/mutate.test.ts` ported, byte-exact splices and every message.
  `tests/host.rs` (13): `read_node` of every fixture request equals `ws.documents.jsonl`;
  writes, mutations and their catalog pushes; variables and preview; a real watcher seeing an
  outside edit (external-change carries the node) and the host's own write (filtered out).
  Plus 2 git parser tests.
- `rust/core-yaml-rs`: 22 + 6 (7 new for `edit_in`).
- `cargo test -p preman-desktop`: 23 (16 + 7 for `live.rs`, against a temp copy of the fixture
  workspace). `cargo test -p preman-ui`: 262 (+1, the conflict choice).
- clippy `-D warnings` and `cargo fmt --check` clean on core-api-rs, core-yaml-rs, the desktop
  workspace, and ui on wasm32.
- `bun run tauri:test`: 9 spec files, all passed: 35 passing, 6 skipped (the 4 screenshots and
  the 2 frame-timed sidebar budgets). Round 3 reported 40 passing. In this run every `it` in the
  specs either passed or is one of the six skips, so the old figure was most likely a miscount.
  No spec drives a real workspace yet (see Next).

## Measured (macOS arm64, release)

| What | Rust | TypeScript |
| --- | --- | --- |
| `build_catalog`, 5000 requests (10 collections × 10 folders × 50) | 230-280 ms | 1276 ms (`docs/performance.md`) |
| same, header reads on one thread (before this round's change) | 760-1180 ms | — |
| parsing those 5000 files alone | 17 ms | — |
| 5000-request catalog as JSON | 1.53 MB | — |

The time is in opening files, not in YAML. On this machine one open costs about 150 µs, and
reading 5000 files took 590 ms on one thread, 410 ms on two, 260 ms on four, 200 ms on eight and
210 ms on sixteen. That curve is why `MAX_READERS` is 8. The 1000-request budget (400 ms) and the
43-request budget (50 ms) are not asserted in Rust yet.

## Deviations from the TypeScript

- `reorder` of folders: `host.ts` hands `reorderSiblings` the definition file of a group, and
  `reorderSiblings` appends `.resources/definition.yaml` again, so reordering folders fails in
  Electron. Only requests are covered by `test/desktop.protocol.test.ts`. The port passes the
  directory, so folders reorder. Tell upstream.
- Save and apply stay intents (the e2e specs assert them), but the `intent` command now answers
  them. `protocol.ts` sends `write-node` / `write-text` / `mutate` as engine requests instead.
  The `engine` command answers those too, so either path works.
- After a mutation the host publishes a fresh catalog at revision 1, as `host.ts`'s `rebuild()`
  does. Nothing on either side gates on revision, so the parity is kept rather than fixed.
- A read failure's detail is `Error: <io error>` in Rust's wording, not Node's (ADR-003:
  library text may differ).

## Risks

- No e2e spec runs the app against a real workspace. `live.rs`'s tests drive the same code path
  through the commands' bodies, but not through the WebView.
- The watcher respells canonical paths (`/private/var/…`) back to the root as given. A root
  reached through some other symlink than the one FSEvents reports would make every write look
  external: the tab reloads, or turns conflicted if dirty.
- Every host call holds one mutex, including `git status` (up to 5 s) and a full rebuild. A slow
  git blocks a save behind it. `host.ts` runs git asynchronously, so Electron does not have this
  wait; move `git status` out of the lock if it shows.
- The parallel read spawns up to eight threads per build. That is cheap next to the file opens,
  but it is a new thread pattern in the engine.

## Proposed

- ADR-030 amendment: an intent may answer. The `intent` command returns
  `Option<EngineResponse>`: `None` when nothing happened that the page needs to know about (the
  sample shell), the result or the `EngineError` otherwise. Intents stay commands the page sends,
  not queries, and the e2e log of intents is unchanged.
- ADR: `build_catalog` reads request headers on up to eight threads and raises errors in tree
  order. It costs a listing pass and a header vector; it gains 3-4× at 5000 requests on this
  machine.
- RULES.md: "A port that parallelises reads must raise errors in the order the original throws
  them: keep each result in traversal order and raise while emitting."
- GLOSSARY.md: *live engine* (`live.rs`, the core-api-rs host opened from `PREMAN_WORKSPACE`),
  *sample shell* (the app without one, answering from `protocol::sample`).
- MAP.md: row 5's read side as ported in `core-api-rs` (catalog, mutate, variables, preview,
  grep, git, watch); `inspect`, `select`, `selection` and the run side still open. Row 7's
  read side (`host.ts`) as ported in `core-api-rs/src/host.rs` + `app/src/live.rs`; runs,
  protos and bodies still on the stub.

## Next

1. A wdio spec with `PREMAN_WORKSPACE` set to a temp copy of `test/fixtures/ws`: save writes
   the file, an outside edit reloads a clean tab, and a dirty tab shows the conflict banner.
2. The panes the engine now makes possible: `GroupEditor` (variables, auth and scripts of a
   group: `write-node` on definitions already works), the variables overlay (`variables` /
   `write-variable` are in `EngineHost`; add the `EngineCall` kinds), Preview (`preview_text`),
   and search (`grep`).
3. Then the token pills and the command aside, and wave 5's run side to replace the stub's
   playback.
