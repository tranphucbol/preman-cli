# Desktop engine round 2: concurrency, a run seam, a live e2e suite, the renderer leftovers

Branch `rust/desktop-engine-2`, from `151a8eb`. No runner and no wave-5b api file was ported; the
run side stays stubbed behind a trait that core-runner-rs can drop into.

## What landed

### `core-api-rs` (`src/host.rs`) — 8c4ed1c

- Writes still hold the host lock. File-only reads (document, variables, preview, grep, git) take
  the lock only to locate what they read and do the I/O after it; the atomic rename on write makes
  a half-written read impossible. Every push still leaves under the lock, so push order is state
  order.
- `HostOptions { debounce, git: GitReader }` with `Default`, `EngineHost::with_options(root,
  options, post)`; `with_debounce` delegates. `GitReader = Arc<dyn Fn(&str) -> GitStatus + Send +
  Sync>` exists so a test can hang git.
- The catalog is held as `Arc<Catalog>`; new `shared_catalog()` hands out a snapshot (grep and the
  desktop's node lookup use it).
- The debounced git read runs without the lock, then locks and posts only if the host is not
  disposed and its generation is still current; a stale read is dropped, so a git-status push
  never overtakes the catalog it describes.
- Tests (`tests/host.rs`, 15): `given_a_git_status_that_hangs_when_saving_then_the_save_does_not_wait_for_it`
  and `given_a_watcher_batch_when_git_is_read_then_its_push_follows_the_catalog_and_a_stale_read_is_dropped`
  (a `GatedGit` helper gates reads on a condvar).

### Desktop app (`rust/desktop/app`) — 02cc316

- `catalog`, `git_status`, `intent`, `engine` are `#[tauri::command(async)]`: their bodies run on
  Tauri's thread pool, never the main thread, so a 5 s `git status` no longer blocks a save.
- Ordering: the host lock orders pushes. Intents are ordered page-side: `ui/src/bridge.rs` chains
  every `intent`/`intent_answer` call behind the previous one (`INTENT_TAIL`, a oneshot chain);
  queries (`engine`) are not queued and stay concurrent.
- **Run seam** (`app/src/runs.rs`):
  - `pub trait Runner: Send + Sync { fn run(&self, run: &Run) -> Result<Vec<String>, EngineError>; }`
    The `Ok` value is the run's warnings.
  - `Run` gives the runner `run_id()`, `args()` (`preman_protocol::RunArgs`), `node()`
    (`Option<CatalogNode>`), `emit(RunEvent)`, `publish(bytes, content_type) -> ResponseBody`
    (stores the body in the shared `BodyStore`), `is_cancelled()`, `wait(Duration)` (wakes early on
    cancel).
  - `Runs::start(args, node) -> "run-N"` (from 1, a thread per run) and `Runs::cancel(run_id)`
    mirror Electron's `host.ts`: frames batched per node (`FRAME_FLUSH` 32 ms, `FRAME_BATCH_MAX`
    500, excess trimmed from the front into `dropped`, any other event flushes first); a failure
    before `run-start` is reported the way `reportUnstarted` does (run-start total 1, then for a
    request request-start/response-failure stage build/request-end, then run-end, then run-done
    with the error); cancel discards pending frames and posts `run-done {cancelled: true}` once,
    after which the sink is silent.
  - Implementations today: `engine::Engine` (the sample stub, plays its recorded steps through
    `Run`) and `runs::NotPorted` (answers `not_ported("run")`), used when `PREMAN_WORKSPACE` is open.
  - The one swap after wave 5a: in `main.rs` setup, the line commented "The run seam's one swap"
    picks `NotPorted` for a live workspace; replace it with an adapter around core-runner-rs that
    maps its events to `RunEvent` via `run.emit`, its bodies via `run.publish`, and checks
    `run.is_cancelled()`/an abort.
  - 6 unit tests (ids and success, unstarted build failure, group boundary only, 600 fast frames →
    one batch of 500 with 100 dropped and the byte length, timer flush under 150 ms, cancel is the
    last word).
- `live.rs` answers the new calls `variables`, `write-variable`, `preview` (core-scripts-rs
  `FakerSource::from_env()` per call), `grep`. `Intent::Send` is no longer answered by `Live`; it
  goes to `Runs`.
- `preman-protocol` gains `EngineCall::{Variables, WriteVariable, Preview, Grep}` and
  `VariableScope`, `VariableWrite`, `VariableLayer`, `VariableBinding`, `VariableView`,
  `TextPreview` (shapes from `core/api/variables.ts` and `preview.ts`).
- `rust/desktop/Cargo.toml`: `[profile.dev.package.rquickjs-sys] opt-level = 2` (core-scripts-rs is
  now a dependency of the app).

### Renderer (`rust/desktop/ui`) — 5e72e5d, 08fcf6b, 90983f9, 039f906

- **Stream viewer virtualization**: `model/stream.rs::row_window` and `stream_viewer.rs` as in
  `StreamViewer.tsx` (overscan 12, row estimate = density row + 1 px rule, measured heights only for
  expanded rows). The sample gains `Long Stream` (1000 events in bursts of 100); the response spec
  asserts fewer than 250 rows painted and that scrolling to the bottom shows the first event.
- **Token pills and token box**: `model/tokens.rs` (spans in UTF-16 units, `token_state`),
  `token_box.rs` (`TokenOverlay`, `TokenBox` with Electron's texts: dynamic, no environment,
  `Value in LABEL`, overrides, `Define in X`). Wired into `Field`, `CellField`, the key/value grid's
  value column, the request bar (authority, URL, method path) and the CodeMirror island (the
  island's `tokenClick` now carries the pill's rect).
- **Body Preview tab** (`body_preview.rs`): asks `preview`, re-asks on text, environment, tab,
  catalog and variable writes, drops stale answers, shows the unresolved banner and the footer
  notes.
- **Collection/folder editor** (`GroupEditor` in `request_editor.rs`): `#group-editor`, Auth,
  Variables (collection only), YAML, save, conflict banner.
- **Variables overlay** (`variables_pane.rs`): header with environment, Duplicate dropdown, Reload,
  Close, Escape; virtualized table of layers with read-only and writable cells, add-key row or the
  globals hint. `SessionStore.overlay: Option<Overlay { Variables, Settings }>` replaces
  `settings_open`; overlays render under the tab strip as in Electron's `EditorPane`, and opening or
  activating a tab dismisses them (`Tabs.activations`, Electron's `revealEditor`).
- `menu.rs` labels are `Cow<'static, str>` (dynamic `Duplicate “NAME”…`); `icons::REFRESH`.

### e2e (`rust/desktop/e2e`) — 3afd6cd, 039f906

- `wdio.live.conf.ts` reuses `wdio.conf.ts` and sets `PREMAN_WORKSPACE` to a temp copy of
  `test/fixtures/ws` (or the one already given); specs in `live/`. `scripts/build.sh test` runs the
  sample suite, then the live one.
- `live/workspace.e2e.ts` (12): tree from disk; edit authority + save → bytes on disk (other lines
  and the line count kept); clean tab follows an outside write; dirty tab + outside write → conflict
  banner, Take theirs, Keep mine then save; rename, delete, drag-move via the sidebar (files
  checked); token pill → token box; Preview resolves `{{greeting}}`; Edit collection → group
  editor; variables overlay edit + add key writes `LOCAL.environment.yaml` keeping its comment;
  tab click dismisses the overlay.
- `live/screenshots.e2e.ts` (gated by `PREMAN_SCREENSHOT_DIR`).
- `specs/response.e2e.ts`: End/Start in the 5 MB body test are retried until the range matches. The
  body viewer drops a move while a window is in flight (same guard as Electron's
  `BodyViewer.tsx`), so a click landing during the editor's own edge load was lost: a test race,
  not an app bug.

## Numbers

- `bun run tauri:test` (with `PREMAN_SCREENSHOT_DIR`): sample 9 files, 42 passing; live 2 files,
  16 passing (12 + 4 screenshots). Exit 0.
- Cargo: `rust/desktop` `cargo test --workspace` appearance 24, app 4 + 30, protocol 15, ui 272;
  core-api-rs 2 + 15 + 15 + 43. fmt, clippy `-D warnings` (app with `--features e2e`, all targets;
  ui on `wasm32-unknown-unknown`), core-api-rs clippy: clean. Repo `bun run typecheck`, `lint`,
  `format:check`, `npx tsc -p rust/desktop/e2e`: clean.
- Frame timings (screen unlocked this time; `perf.e2e.ts`, best run):

| Measure | Value |
| --- | --- |
| launch to first row (page time) | 412 ms (an earlier cold run: 2104 ms) |
| catalog to first row | 18 ms (earlier: 3 ms) |
| 5000-request catalog push to first row | 24 ms |
| sidebar scroll, 175 frames | median 17 ms, worst 26 ms, 39 rows mounted |
| filter keystroke to painted tree | 24 / 33 / 32 / 33 ms |

- wasm: `preman-ui_bg-*.wasm` 2,104,676 B (724,381 B gzip -9), up from 1,921,580 B (665 KB) last
  round, +9.5% for tokens, preview, group editor, variables and virtualization. `editor.js`
  779,442 B (260,061 B gzip).

## Screenshots

`rust/handoff/tauri-{token-box,body-preview,group-editor,variables,response-stream}.png` beside
`electron-{token-box,body-preview,group-editor,variables}.png` (preman Dark, islands, default
density, LOCAL). They match; the only difference is Electron's status bar showing the git branch
(its copy was a git repo, the Tauri one is not). The Electron shots came from a throwaway Vitest
file over `test/app/harness.ts` on a `git init`'d copy of the fixture (not committed; without a
repo the Electron tree never appears in that harness).

## Record / replay

None this round: everything touched is a plain crate (`core-api-rs`, the desktop crates) tested by
cargo and wdio; no bridged unit changed, so nothing to re-record and no `rust-anything gate`.

## Deviations

- Intent ordering lives in the page (`bridge.rs` queue) rather than the shell, because an async
  Tauri command's body runs in a spawned task and arrival order is lost there.
- Overlays: only Variables and Settings; the runner and protos overlays wait for wave 5.
- Live workspace runs still answer `the desktop engine does not do this yet: run` (through the
  seam now), until core-runner-rs is swapped in.

## Risks

- `HostOptions` changes `core-api-rs`'s public surface (additive); wave 5b touches the same crate,
  so expect a trivial merge in `host.rs`/`lib.rs`.
- The live suite edits a temp copy; if `PREMAN_WORKSPACE` is set by the caller it edits that
  folder instead.
- Frame timings vary run to run (launch 412 ms vs 2104 ms cold); budgets are not asserted on them.

## Open questions

- After wave 5a: should the runner adapter own the abort (poll `is_cancelled`) or should `Run`
  grow an abort handle core-runner-rs can take? The seam supports the first today; the second is an
  additive change to `Run`.
- Should the page-side intent queue become an ADR-030 amendment (it is behaviour other front ends
  would need)?

## Proposed doc edits (for the orchestrator)

- MAP: desktop row — engine commands async; run seam `app/src/runs.rs` (`Runner`, `Run`, `Runs`);
  live e2e suite `e2e/live` + `wdio.live.conf.ts`.
- DECISIONS ADR-030 amendment: queries concurrent, intents serialized page-side; host reads outside
  the lock, pushes under it.
- GLOSSARY: "run seam" — the `Runner` trait the desktop shell runs selections through.
- RULES: "a wdio click that moves the body viewer must retry while a window is in flight".
