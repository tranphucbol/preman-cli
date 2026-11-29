# Handoff: wave 4, `packages/core/src/postman/`

Branch `rust/wave-4-postman`, from `b1cbcb6`. Nothing under `packages/` or `test/` changed and
nothing is enabled: the TypeScript still runs everywhere. One new bridged crate,
`rust/core-postman-rs`; no existing crate was edited.

| Commit | What |
| --- | --- |
| `c90885a` | `core-postman-rs`: port, bridge surface, recording 118/118, error replay, Node wire fixtures, the three postman suites as cargo tests |
| this one | handoff |

## State

| Check | Result |
| --- | --- |
| `rust-anything gate rust/core-postman-rs` | passed: 41 tests / 111 assertions, size 2.1x (1909 / 892), coverage 85%, 4 exports |
| `rust-anything diff rust/core-postman-rs` | 118/118 (52 of them failures), no known diffs |
| `cargo test` | 43 passed: unit 4, auth 8, convert 13, errors 1 (52 TS-written failures), fetch 14, session 2, wire 1 (36 Node cases) |
| fmt / clippy `--all-targets -D warnings` | clean with and without default features; `cargo build --no-default-features` clean |
| repo `typecheck`, `lint`, `format:check`, Vitest | not re-run: nothing outside `rust/core-postman-rs` and this file changed (`rust/` is prettier- and eslint-ignored) |

`session` takes 10 s: one test waits out the real harvest timeout (a paused tokio clock also
fires the HTTP deadline of the `/json/list` read, so it cannot be used).

## Bench

`PREMAN_NATIVE=off rust-anything bench rust/core-postman-rs`: 7.9x slower overall (geometric
mean). `planWorkspace` 1.4x faster (77 us -> 57 us); `shape` 33x and `unwrapEnvelope` 50x slower
(sub-microsecond JS against one napi crossing); `harvestToken` failure paths 3.2x slower (31 us ->
97 us, async crossing). Do not enable: this crate is a library for `api/migrate.ts` (wave 5),
where nothing crosses napi.

## Layout

`src/port.rs` is the bridge surface only (JSON in, JSON out); `src/port/` is the Rust API. Values
are `core_yaml_rs::Value` (JS key order), YAML through `core_yaml_rs::emit::stringify` (ADR-013),
schemas through `core_yaml_rs::check`.

| TS | Rust |
| --- | --- |
| `plan.ts` | `port::convert::{FilePlan, PlannedFile, SkippedItem}` (`counts` is an ordered `Vec<(String, usize)>`) |
| `model.ts` | `port::model` (`parse_response`, `unwrap_envelope`, the zod schemas as `check::Schema` statics, the source structs) |
| `convert.ts` | `port::convert` (`shape`, `plan_workspace`, key orders, dropped keys; claims via `core_workspace_rs::port::paths`) |
| `progress.ts` | `port::progress` (`trait ProgressTracker: Send + Sync`, `NoProgress`, `migration_progress(Option<MigrationReporter>)`) |
| `write.ts` | `port::write::apply_plan` (over `core_workspace_rs::port::atomic::write_file_atomic`) |
| `proxy.ts` | `port::proxy` (`trait ProxyClient`, `PostmanProxy::new(&session, url).with_tls(..)`, `ProxyCall`) |
| `fetch.ts` | `port::fetch` (`fetch_workspace_list`, `fetch_cloud_workspace`; FIFO `tokio::sync::Semaphore(8)` around every call) |
| `session.ts` | `port::session::harvest_token` + `port::ws` (WebSocket client) |
| undici `fetch` | `port::web` (header list, redirects, decoding, V8 `JSON.parse` texts over `core_http_rs::port::transport::send`) |

js_only in the bridge (proven by cargo tests instead): `fetchWorkspaceList`,
`fetchCloudWorkspace`, `parseResponse` (generic over a zod schema), `migrationProgress`,
`postmanProxy`, `applyPlan` (all take functions or trackers). `port::source_from_js` turns the
`PostmanWorkspaceSource` JSON into the Rust struct (used by the bridge and the tests).

The fetch walk runs in the caller's task (`try_join_all`, boxed recursion), never spawned, so
progress counters only grow, as on Node's single thread.

## Rebuild, re-record, measure

All from the repo root with `PATH=$HOME/.cargo/bin:$PATH`.

- Bridge refresh: `rust-anything refresh rust/core-postman-rs`, then
  `python3 rust/core-postman-rs/record/napi-feature.py` and `cargo fmt` (bindings back behind the
  default `napi` feature, for wave 5 to depend on with `default-features = false`).
- Record: `node --import ./rust/ts-source.mjs rust/core-postman-rs/record/inputs.mjs` (writes
  `record/inputs.jsonl` and the `tests/fixtures/appdata/*` port files), then
  `PREMAN_NATIVE=off rust-anything record rust/core-postman-rs --count 0 --inputs $PWD/rust/core-postman-rs/record/inputs.jsonl --module $PWD/rust/core-postman-rs/record/original.mjs --node-arg=--import=$PWD/rust/ts-source.mjs`.
  `harvestToken` inputs hold absolute paths into the checkout (`record` runs Node elsewhere), so a
  re-root needs a re-record; `diff` passes in this worktree.
- Error replay: `PREMAN_NATIVE=off node --import ./rust/ts-source.mjs rust/core-postman-rs/record/errors.mjs`
  writes `tests/errors.jsonl` (paths as `$CRATE` / `$REPO`); `tests/errors.rs` replays message,
  details and exit code.
- Wire fixtures: `PREMAN_NATIVE=off node --import ./rust/ts-source.mjs rust/core-postman-rs/record/wire.mjs`
  writes `tests/fixtures/wire.json` (36 cases: proxy POST bytes, `/json/list` GET bytes, the
  WebSocket handshake and client frames, and the result), replayed by `tests/wire.rs` against a
  raw tokio server. Re-run after a Node upgrade or a change to `proxy.ts`/`session.ts`.

## Deviations

1. **TS crash, Rust error.** A refused WebSocket upgrade (e.g. 403) makes `session.ts` recurse:
   its `error` listener calls `socket.close()`, which in `CONNECTING` fires `error` again, until
   `RangeError: Maximum call stack size exceeded` is thrown from `nextTick` and kills the process.
   Rust returns TRANSPORT `could not attach to Postman Desktop at {debuggerUrl}` (the message the
   listener meant). Covered by `tests/session.rs`, not recordable. Open question 2.
2. **Non-preman throws become `PremanError` (exit 1) with the same message**: `Invalid URL`,
   V8 `JSON.parse` `SyntaxError`s from `/json/list`, the WebSocket constructor's `SyntaxError`s
   (`Expected a ws: or wss: protocol, got ftp:`), and filesystem errors (`EISDIR: illegal
   operation on a directory, read`). The class name is lost; precedent `core-workspace-rs`
   `parse_request_file`.
3. **`JSON.parse` texts**: V8's are emulated for an empty body, a bad first token, a stray token
   inside, and trailing garbage (with UTF-16 positions); any other malformed JSON carries
   serde_json's text (ADR-003).
4. **Truncated bodies** read as `fetch failed`: `core-http-rs`'s transport fails a body cut short
   after the head with no status, so the proxy says `could not reach the Postman proxy for ...`
   (TS: `the Postman proxy returned 200 and no JSON for ...` [`terminated`]) and `/json/list` says
   `could not reach Postman Desktop on port ...` (TS: raw `TypeError: terminated`). Fixing it means
   changing `core-http-rs`; encoded in `tests/wire.rs` `CUT_SHORT`.
5. **No connection reuse** (as wave 3c): every proxy call dials a fresh connection with
   `connection: keep-alive` in the bytes; with eight calls in flight that is up to eight sockets
   (and TLS handshakes) per batch where undici pools.
6. **`wss:` debugger URLs are refused** (`could not attach ...`); Node would connect. Postman
   Desktop serves DevTools on `ws://127.0.0.1`.
7. undici `fetch` is emulated in `port::web`: its header list and order, `br` only over https,
   redirects (301/302 POST -> GET, 303 -> GET, 307/308 keep, 20 max), content decoding
   (gzip/x-gzip/deflate raw or zlib/br, unknown coding passed through), and its 300 s
   head/body timeouts. Byte-proven against Node 22 for every case in `wire.json`.
8. A write into a socket the window already hung up on waits out the 10 s timeout, as an abrupt
   close after `open` does in Node (no `error` event there). Inferred from Node's close behaviour,
   not recorded.

## Risks

- Coverage 85%: the WebSocket and success paths of `session.ts` cannot run under `record`
  without Postman Desktop; `tests/wire.rs` replays 15 harvests against Node's recorded bytes and
  results, and `tests/session.rs` the two Node cannot record.
- The proxy's header order is undici's in Node 22 (`wire.json`); a Node upgrade can change it.
- `tests/fixtures/appdata/refused*` dial port 1 and expect a refusal; a machine listening on
  port 1 would fail them.
- `harvest_token` uses a 10 s `tokio::time::timeout`: callers must run it on a runtime with the
  time driver enabled.

## Open questions

1. Wave 5 (`api/migrate.ts`): compose `fetch_cloud_workspace` -> `plan_workspace` ->
   `apply_plan` with one `migration_progress` tracker, as `tests/fetch.rs` `migrate` does; the
   proxy pool (deviation 5) belongs there too.
2. Should the TypeScript `session.ts` get the fix for deviation 1 (guard re-entry in its `error`
   listener)? It is a crash today on any non-101 answer.
