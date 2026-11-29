# Desktop round 3: the request editor, the response pane, the console

Branch `rust/desktop-round-3`, from `8e6d13a`. The Tauri 2 + Dioxus 0.7 shell in `rust/desktop`
now opens a request in a tab, edits it field by field, sends it and shows what came back, all
against a stub engine in the shell process. Everything leaves the page the way ADR-030 has it,
plus one query command (see "Proposed" below).

## What landed

### `preman-protocol` (`protocol/src`)

- `run.rs`: the run's vocabulary, mirroring `packages/desktop/src/engine/protocol.ts` and core's
  run events: `RunEvent` (13 kinds), `ResponseHead`, `ResponseBody`, `ResponseFailure`,
  `SseFrame`, `SentRequest`, `ConsoleLine`, `TestResult`, `SideRequestRecord`, `Status` (a gRPC
  name or an HTTP code), `Timings`, `RunArgs`, exit codes.
- `engine.rs`: `EngineRequest` / `EngineCall` (every request kind the renderer sends), the
  `EngineResponse` ok/err envelope, `EnginePush` (run-event, run-done, catalog, external-change,
  git-status, degraded), `NodeDocument`, `FieldEdit` (with `undefined` vs `null` kept apart),
  `BodyWindow`, `BodyMatch`, `MethodChoices`.
- `intent.rs`: `send` carries the environment (absent, `null` or a name), new `cancel {runId}`,
  `select-environment`, and `save` carries the field edits or the YAML text.
- `MutateOp` gained `create-environment` and `duplicate-environment`.
- `sample.rs`: a `responses` sample (Large Body, Event Stream, Created), the recorded runs
  (`recorded_pushes`), and `document(catalog, nodeId)` for every request of every sample.
- Fixtures, all generated from the real engine so the serde round trips are byte-identical:
  `fixtures/run-events.jsonl` (74 pushes from `runSelection` against a local HTTP server, an
  unreachable gRPC target, a build failure, an empty run and an SSE stream;
  `node --import ./rust/ts-source.mjs rust/desktop/protocol/scripts/run-events.ts`) and
  `fixtures/{ws,http-ws}.documents.jsonl` (`scripts/fixtures.ts`).

### Stub engine (`app/src`)

- `bodies.rs`: core's `BodyStore` ported: 256 KB preview, 20 retained bodies, windows aligned
  to UTF-8 boundaries, search with line numbers, pretty-print up to 2 MB, release.
- `engine.rs`: answers the `engine` command (catalog, git status, read-node, list-methods,
  message-skeleton, body head/window/search/format/release; anything else is an `EngineError`
  naming the kind) and plays a run for `send` as `engine-push` events on a thread: a recorded
  run where one exists (http-ws, ws Echo), 12 SSE frames 250 ms apart for Event Stream, a 5 MB
  JSON body for Large Body, a small OK otherwise. `cancel` stops a run between steps.

### UI (`ui/src`), the panes

| Electron | Rust |
| --- | --- |
| `RequestEditor.tsx` (bar, TLS toggle, method picker, Params/Metadata, Auth, Headers, Body/Message, Scripts, Settings, YAML; breadcrumb) | `request_editor.rs` |
| `KeyValueGrid.tsx` | `key_value_grid.rs` |
| `ResponsePane.tsx`, `ResponseFailure.tsx` | `response_pane.rs` |
| `BodyViewer.tsx`, `CopyButton.tsx` | `body_viewer.rs`, `controls.rs` |
| `StreamViewer.tsx` | `stream_viewer.rs` |
| `ConsoleDrawer.tsx` | `console_drawer.rs` |
| `Dialog.tsx` (name, confirm, create) | `dialog.rs` |
| `Controls.tsx`, `Banner.tsx`, `Tabs.tsx` triggers, `Skeleton.tsx` | `controls.rs` |
| `stores/session.ts`, `stores/runs.ts`, half of `actions.ts` | `session.rs` |
| `App.tsx` TabBar (+ button, environment picker), VacantEditor, skeletons, splits, StatusBar | `shell.rs`, `sidebar.rs` |

Round 2's leftovers are in: the opening skeleton (sidebar and editor, after 150 ms), the Rename
and Delete prompts and every other name prompt, the `+` button with the create dialog, the
environment picker (with sole-environment adoption), the workspace name in the title bar.

The CodeMirror island (`web/island`, ADR-015) grew to what `CodeEditor.tsx` does: languages
(json, json-template, yaml, javascript, xml, shell, text), gutter on/off, placeholder, scroll
edges, reveal, append-when-the-text-grows, and Electron's own React `FindBar` with remote find
for windowed bodies. `PremanEditor.flush()` commits the focused editor before a save or a send.

### UI model ports (`ui/src/model`, ADR-028)

Plain cargo-tested ports, like round 2's: no rust-anything bridge or gate, because nothing in
TypeScript calls them; the Vitest cases came across as cargo tests.

| TypeScript | Rust | Tests |
| --- | --- | --- |
| `model/request.ts` | `request.rs` | 17 |
| `model/body.ts` | `body.rs` | 22 |
| `model/response.ts` | `response.rs` | 26 |
| `model/stream.ts` | `stream.rs` | 12 |
| `model/auth.ts` | `auth.rs` | 42 |
| `ui/format.ts` (`formatJsonTemplate`) | `format.rs` | 22 |
| `core/json/comments.ts` (the mask) | `comments.rs` | 14 |
| `stores/runs.ts` | `runs.rs` | 37 (incl. a replay of `run-events.jsonl`) |
| `model/opening.ts` | `opening.rs` | 20 |
| `model/destination.ts` | `destination.rs` | 8 |
| `model/breadcrumb.ts` | `breadcrumb.rs` | 6 |
| `stores/tabs.ts` (sub tabs, drafts) | `tabs.rs` | 9 |

What stays TypeScript: the CodeMirror island and the FindBar (ADR-015), and every test that
scans TSX source or needs the core runtime.

## Element ids the specs use

Request: `#request-editor` (`data-node`, `data-dirty`), `#request-method`, `#request-url`,
`#request-authority`, `#request-tls`, `#request-method-path`, `#request-pick-method`,
`#method-picker`, `#request-send`, `#request-cancel`, `#request-save`, `#request-tab-*`,
`#breadcrumb`, `#body-type`, `#request-beautify`, `#request-generate`, `#auth-type`,
`#request-name`, `#script-phase-{type}`. Response: `#response-pane` (`data-run`, `data-status`),
`#response-tab-*`, `#response-summary`, `#response-size`, `#response-failure`, `#body-viewer`,
`#body-pretty`, `#body-range`, `#stream-viewer`, `#stream-count`, `#stream-state`, `[data-frame]`.
Console: `#console-drawer`, `#console-list`, `[data-console=line|side-request|call]`. Shell:
`#create-node`, `#environment-select`, `#toggle-sidebar`, `#toggle-console`, `#empty-editor`,
`#editor-skeleton`, `#ask-dialog`, `#ask-name`, `#ask-submit`, `#failure-banner`.

## Tests

- `cargo test -p preman-protocol --features sample`: 15. `cargo test -p preman-ui`: 261.
  `cargo test -p preman-desktop`: 16. `cargo test -p preman-appearance`: 24 + 4 parity.
- clippy `-D warnings` clean on all four crates (ui on wasm32 and host), `cargo fmt --check`.
- `bun run typecheck`, `bun run lint`, `bun run format:check` clean.
- `bun run tauri:test`: 9 spec files, 40 passing, 6 skipped (4 screenshots without
  `PREMAN_SCREENSHOT_DIR`, and the 2 frame-timed sidebar budgets, see below). New specs:
  `editor.e2e.ts` (8), `response.e2e.ts` (5), `editor-perf.e2e.ts` (3), and 4 shots in
  `screenshots.e2e.ts`.

## Measured (macOS arm64, debug Rust app, release wasm, WKWebView)

The screen of the machine this ran on was locked throughout: the page is `hidden`, so WebKit
runs no animation frames, clamps timers to about a second and advances no transitions. The
budgets below are therefore measured Electron's way, as main-thread blocking time with a
`MessageChannel` probe (`test/renderer/perf.app.test.ts`), which needs no frames.

| What | Tauri | Electron (`docs/performance.md`) |
| --- | --- | --- |
| Tab switch, blocking, p50 of 10 | 4-7 ms (worst 14-16) | 4.7 ms, budget 16 |
| Keystroke in the message editor, p50 of 30 | 2 ms (worst 9-11) | 6.1 ms, budget 8 |
| 5 MB body: Send click to first window on screen | 257-276 ms (incl. the stub making 5 MB) | — |
| 5 MB body: body push received to first window on screen | 9-11 ms, longest block 6-10 ms | — |
| wasm | 1,921,580 B (665 KB gzip); round 2 1.24 MB | — |
| `editor.js` (CodeMirror + React FindBar) | 777,320 B (254 KB gzip) | — |

Not measured this round: the sidebar's scroll and filter budgets (`perf.e2e.ts` skips them when
the page is hidden; they need frames) and launch-to-first-row (on a hidden page it includes the
250 ms frame fallback twice, so the 645-770 ms it printed says nothing). Rerun
`bun run tauri:test` on an unlocked screen for those.

## Screenshots

`tauri-editor-grpc.png`, `tauri-response-failure.png` (ws Echo: unreachable), `tauri-editor-http.png`,
`tauri-response-body.png`, `tauri-console.png` (http-ws Login), `tauri-response-stream.png`,
`tauri-response-large-body.png` (responses sample), beside `electron-editor-grpc.png`,
`electron-editor-http.png`, `electron-response-failure.png` (Electron's taken with
`test/app/harness.ts` against git-initialised copies of the fixtures; script not committed).
Round 2's `tauri-sidebar-tabs-*.png` were retaken: the editor island changed under them.
On a locked screen CodeMirror never measures, so the gutter's line numbers sit a little off
their lines in the Tauri shots; that is the screen, not the layout.

## Deviations from the TypeScript

- `{{token}}` pills in single-line fields (`TokenOverlay`) are not ported: the URL and authority
  show the raw text. The JSON editors do have token highlighting and unresolved marks.
- The body Preview tab says the engine is stubbed instead of resolving tokens.
- Collections and folders open as a notice: `GroupEditor` (variables, auth, scripts of a group)
  is not ported. The command aside, the variables overlay and Manage protos are buttons that do
  nothing yet.
- The stream viewer renders every kept frame (at most 1000) without virtualization.
- The stub engine writes no files, so a save moves the tab's baseline locally (the edits are
  projected onto the saved document). The engine round replaces this with `write-node`'s answer.
- Run timestamps: `frame_time` takes the UTC offset as an argument (the page passes
  `Date.getTimezoneOffset`).
- The status bar keeps the theme text (`#status-theme`), which Electron does not show; the
  shell e2e spec reads it.
- An environment choice that the next catalog does not have counts as no choice (then the sole
  environment is adopted), the way `persist.ts` treats a remembered one. The samples share one
  root, so switching sample needed it.
- Round 2's tab and tree keyboard behaviour and the selected-row shade are unchanged, as asked.
- e2e: WebDriver keys in this driver are untrusted events, so Enter never submits a form
  implicitly; the specs click the submit button. On a hidden page `wdio.conf.ts` switches CSS
  transitions off (menus and dialogs would otherwise stay at their `@starting-style` opacity 0
  and count as not displayed); nothing else changes.

## Risks

- Every measurement above was taken with the page hidden. The blocking-time numbers should
  hold; anything frame-based must be rerun unlocked.
- Island events reach Rust through a channel, a task later: code that flushes the editor and
  then reads the tab must yield once (`session::commit_and_save` does).
- wasm grew 0.68 MB with the panes and the model ports; no size budget exists yet.

## Proposed

- ADR-030 amendment: queries (read-node, list-methods, message-skeleton, body windows) go
  through a second command, `engine(request: EngineRequest) -> EngineResponse`, the same
  envelope `protocol.ts` uses over the port; runs come back as `engine-push` events carrying
  `EnginePush`. Intents stay one-way. The engine round implements both behind the same names.
- RULES.md: "A wait on `requestAnimationFrame` needs a timeout: a hidden page (locked screen,
  occluded window) never runs one." (`dom::next_frame_within`).
- GLOSSARY.md: *stub engine* (the shell-side `Engine` that answers queries and plays recorded
  runs until the engine round), *recorded run* (`fixtures/run-events.jsonl`).
- MAP.md: the ui model rows above as ported (ADR-028, no gate); `app/src/bodies.rs` as the Rust
  `BodyStore`.

## Next

The engine round: replace `app/src/engine.rs` with the real engine behind `engine` and
`intent`, write files on save, push catalogs and external changes. Then `GroupEditor`, the
token pills, the variables overlay, the command aside, Preview.
