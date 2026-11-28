# Desktop main round (Phase C: main process, preload, e2e harness)

Branch `rust/desktop-main`, from `04f1d03`. Commits:

- `5b17bc5` main process: Electron app data, diagnostics, engine host per workspace, lifecycle
- `919dd6e` sessions, workspace switching and an app per e2e spec
- `52ab0cf` two harness races the per-spec apps exposed
- this handoff

## What landed

### App data (`app/src/store.rs`, ADR-004)

- The Tauri app reads and writes **Electron's own file in place**: `state.json` in Electron's
  `userData` (`<config dir>/preman`: `~/Library/Application Support/preman` on macOS,
  `%APPDATA%\preman` on Windows, `~/.config/preman` on Linux). No migration step and no second
  file, so either app can be opened after the other. `PREMAN_PROFILE_DIR` overrides the directory
  (a throwaway profile).
- The whole `AppState` of `main/store.ts`: `version` 1, `window` (default `{x:null, y:null,
  width:1440, height:900}`), `preferences`, `activeRoot`, `workspaces[]` (`{root, lastOpenedAt,
  activeEnvironment?, activeNodeId, collapsedIds, tabs[{nodeId, subTab}], drafts[{nodeId, edits,
  text}]}`), `lastUpdateCheckAt?`, `skippedUpdateVersion?`. `reconcile` matches `store.ts`:
  non-object or another version is an empty state, legacy `canvas` becomes `background`.
- Written as `JSON.stringify(state, null, 2)` writes it: 2-space indent, no trailing newline,
  whole numbers as integers (`js()`), via `state.json.partial` then rename.
- Preferences keep every key the Rust `Preferences` does not model (`sharedProtoRoot`,
  `autoCheckUpdates`, …) and the shell also writes `background` and `barHeightPx` as Electron
  derives them, so Electron reopens with the right window colour.
- `EPERM`/`EACCES` on read logs `the app data file could not be read (<code>): <file>` at error,
  as Electron does, and starts empty.
- Fixture: `app/tests/fixtures/electron-state.json`, a sanitized copy of this machine's real
  Electron 43.4.1 profile (key order and number shapes kept; roots and names changed, one
  `sharedProtoRoot` set). Read by `store.rs` tests and by `live/lifecycle.e2e.ts`.

### Diagnostics (`app/src/diagnostics.rs`, repo ADRs 035/036)

- One log file `preman.log`, rotated to `preman.log.1` at 2 MiB before the append; levels
  `info warn error fatal`; line `<ISO time> <LEVEL padded to 5> <text>\n`, also written to stderr;
  write errors swallowed. Directory: `~/Library/Logs/preman` on macOS, else `<userData>/logs`;
  under `PREMAN_PROFILE_DIR` always `<profile>/logs` (deviation, below).
- `parse_log` (records by ISO stamp + level column, continuation lines joined, leading orphan
  dropped, last N) and `read_tail`. `read_log` command returns the last 500 (`LOG_TAIL_LINES`).
- `OutputTail` (200 lines, 4096 chars a line) holds each engine host's stderr for its failure.
- Engine hosts tag their stderr lines `<preman:LEVEL>text` (`tag_line`/`read_tagged_line`, the
  Electron host's protocol); the shell logs them as `preman-engine-<name>: <text>` at that level.
- Startup line `preman starting: <version> (tauri <ver>, webview <ver>)`; a page error logs
  `the page reported: …` at error.

### Engines: one process per workspace (`hosts.rs`, `engine_host.rs`, ADR-016)

**Processes, not threads.** ADR-016 asks for a crash in one workspace to leave the others
running. A Rust thread can catch a panic but not an abort, a stack overflow (the script sandbox
runs QuickJS, gRPC decoding recurses), an OOM or a stuck native call; only a process boundary
contains those, and killing it releases every socket, file watcher and channel the workspace held.
Cost, measured: ~11-13 MiB RSS per open workspace, one process spawn on open, and every answer
crossing a pipe as one JSON line (the catalog reaches the page 8-10 ms after it asked, launch
included).

- The app's own binary: `preman --engine-host <root>` (`ENGINE_HOST_FLAG`), no window. It holds
  `Live::for_root` (engine-2's live host), the stub `Engine` for the calls `Live` does not answer,
  the body store, and `Runs` over `LiveRunner`.
- Line protocol on stdio. In: `HostRequest {id, call: catalog | git-status | intent | engine}`
  JSON. Out: `R <id> <json>` answer, `C <id> <bytes>` catalog, `X <id> <EngineError json>` no
  catalog, `K <json>` catalog push, `P <json>` engine push. Each request runs on its own thread
  (as Tauri's async commands did). The host exits 0 when stdin closes.
- `Hosts` (`hosts.rs`) is `main/hosts.ts`: one host per root, `prewarm` before the window,
  `open`/`release` (reaped 5 min after release, `HOST_IDLE`), `close`, `close_all` on quit. On a
  non-zero exit it respawns up to 3 times (`warn engine host restarted for <root> (attempt n)`),
  then fails: `the engine for <root> stopped 4 times` with details `last exit code: <n>`,
  `check the workspace, then reopen it`, then the output tail or `the engine wrote nothing before
  it stopped`, logged at error with details indented two spaces, and sent as `host-failure`.
  Pending calls of a dead host answer `the engine stopped` / `the workspace's engine process is
  gone` / `reopen the workspace` (the renderer's port-closed banner text).
- After a respawn the shell emits `workspace` for the attached root, and the page resumes the
  session on the new engine as Electron's renderer does on a new port.
- Only the attached root's pushes reach the page; a failure always does.
- The sample shell (no workspace) still answers in process from `protocol::sample`.

### Lifecycle (`main.rs`, `lifecycle.rs`, `window.rs`, `menu.rs`, `dialogs.rs`)

- Which workspace: argv (`workspaceArgument`: last positional not starting with `-`, resolved
  against cwd) else `PREMAN_WORKSPACE` (the Tauri test seam since engine-2) else the stored
  `activeRoot` if it still looks like a workspace (`.postman/resources.yaml` or
  `postman/collections`, no walk-up). A requested directory that is not a workspace logs
  `asked to open a directory that is not a Postman workspace: <root>` at warn, shows the warning
  `That directory is not a Postman workspace` / `Expected .postman/resources.yaml or
  postman/collections inside:\n<root>`, and reopens the last one.
- `open_workspace(root)`: releases the previous root's host, stores `activeRoot` and
  `lastOpenedAt`, opens the host, emits `workspace`.
- Single instance, keyed on the app data directory: the first instance writes `<profile>/instance`
  (`<port> <token>`) and listens on localhost; a second launch sends its argv and cwd, gets `ok`
  and exits 0; the first opens the workspace (or just focuses). macOS `Opened` (open-file) and
  `Reopen` (dock click) are handled like Electron's `open-file`/`activate`. Throwaway e2e profiles
  never collide.
- Window bounds: restored from `state.window` (position only when both x and y are numbers),
  tracked on move/resize unless minimised or fullscreen, saved on close and on exit. The e2e build
  pins 1200x800 content only when no position is stored.
- Quit: macOS keeps running with no window (`ExitRequested` without code is prevented, hosts
  closed), as `window-all-closed` does; `Exit` saves bounds and closes every host.
- Menu: Open Workspace… (`CmdOrCtrl+Shift+O`, native folder dialog titled `Open a Postman
  workspace`), Create New Workspace…, Import from cURL or grpcurl…, Copy as cURL or grpcurl now
  enabled; Migrate from Postman… and Check for Updates… stay disabled (not ported / updater round).
- `create_workspace(name)`: `main/workspaces.ts` with its messages, under
  `~/.local/share/preman/workspace/<name>/postman/collections`.
- `reveal_in_file_manager` (`open -R`, `explorer /select,`, `xdg-open` parent).

### Page (`ui/`)

- `persist.rs`: the session snapshot (`activeEnvironment`, `activeNodeId`, `collapsedIds`, tabs
  with sub-tab id, drafts of dirty tabs with their edits and text), written 800 ms after the first
  change (`DRAFT_PERSIST_DEBOUNCE_MS`), flushed and awaited before a switch. Restore follows
  `session.ts`: folds before the first paint, then environment, tabs (existing nodes only), valid
  sub-tabs, drafts of opened tabs, active tab, then each opened tab loads.
- Workspace switching: the `workspace` event resets the stores and resumes the new root; the title
  bar picker (`#workspace-picker`) lists workspaces newest first, then Open workspace… and Create
  new workspace….
- Create workspace asks for a name and shows the refusal in `#ask-name-refusal`.
- Host failure banner `#host-failure-banner` with Retry (reopens the root).
- Menu items Create / Import / Copy wired; Settings as before.

### Preload APIs and their Tauri replacement

| preload (`PremanBridge`) | Tauri |
| --- | --- |
| `titleBarGutter`, `preferences` (sync) | boot script `window.__PREMAN_BOOT__` (foundation) |
| engine port (`ENGINE_PORT_WINDOW_MESSAGE`) | commands `catalog`, `git_status`, `intent`, `engine`; events `catalog`, `engine-push` (ADR-030) |
| `onHostFailure` | event `host-failure` (`HostFailure`) |
| `listWorkspaces` | `list_workspaces` → `WorkspaceHandle[]` |
| `pickWorkspaceDirectory` | `pick_workspace` (dialog + refusal box) |
| `openWorkspace` | `open_workspace`; the page follows event `workspace` |
| `reopening` | `reopening` |
| `createWorkspace` | `create_workspace` → `CreateWorkspaceResult` |
| `forgetWorkspace` | `forget_workspace` (no page caller yet) |
| `revealInFileManager` | `reveal_in_file_manager` (no page caller yet) |
| `pickDataFile`, `pickProtoFiles`, `pickProtoFolder`, `pickCheckout`, `saveReport` | `dialog` (`DialogAsk`, ADR-042) |
| `controlWindow` | `control_window` (close / minimise / maximise; no page caller yet) |
| `readSession`, `saveSession` | `read_session`, `save_session` (`SessionSnapshot`) |
| `savePreferences`, `setWindowChrome` | `save_preferences` (applies the chrome too) |
| `onOpenSettings`, `onCreateWorkspace`, `onImport`, `onCopyCommand`, `onMigrate` | event `menu` with the item id |
| `diagnostics` | `diagnostics` → `DiagnosticsInfo {logFile, directory, appVersion}` (no page caller yet) |
| `onLogLines`, `watchLog` | `read_log` (last 500 records, polled); the live tee is not ported |
| `onResourceSample`, `watchResources` | not ported (Electron `getAppMetrics`) |
| `listPostmanWorkspaces`, `migratePostmanWorkspace`, `onMigrateProgress` | not ported (Postman migration) |
| `onUpdateState`, `checkForUpdate`, `downloadUpdate`, `installUpdate`, `skipUpdate` | updater round (ADR-017) |

### E2E harness (`rust/desktop/e2e`)

- `launch.ts`: starts the binary with `TAURI_WEBDRIVER_PORT=<free port>` and
  `WDIO_EMBEDDED_SERVER=true`, waits for `/status`, stops with SIGTERM then SIGKILL.
- `wdio.conf.ts` `configFor(specs, environment)`: no `@wdio/tauri-service` (it started one app
  for the whole run, so state leaked between spec files). `onWorkerStart` starts **one app per
  spec file** with a fresh `PREMAN_PROFILE_DIR` (and in the live suite a fresh workspace copy and
  shared proto root); pinned 1200x800 content as before. `prepare()` installs the hidden-page
  `transition:none` style toggled on `visibilitychange` instead of once.
- Flakes: `#response-failure` (run.e2e.ts) was the `.body-enter` fade never finishing when the
  window was occluded mid-spec: the style now follows visibility. The first two protos tests: each
  spec cold-starts its engine now, so the method picker and skeleton waits allow 30 s
  (`COLD_PROTOS_TIMEOUT_MS`). The per-spec apps exposed two more races, fixed in `52ab0cf`:
  `measurement()` waits for the `data-*` value (written a frame after the row a wait sees), and
  `e2e_quit` is fired without awaiting its reply (the app could exit before answering).
- `live/lifecycle.e2e.ts` (9 tests, each with its own apps): reopen restores tabs, sub-tab, draft,
  fold, active tab and window bounds; the Electron profile fixture opens with its tabs,
  environment, folds, draft and bounds, lists both workspaces and keeps Electron's keys after a
  switch; second launch forwards to the first; a non-workspace argument is refused with Electron's
  text; create workspace refuses `a/b` and creates `orders`; menu items and their enabled state;
  Open Workspace… through the dialog; the engine respawns 3 times then shows the failure banner;
  diagnostics file and lines.

## Checks

- `bun run tauri:test` (sample + live): after `52ab0cf`, **3 runs in a row green**, 66 tests each
  (sample 9 spec files ~32-44 s, live 5 spec files ~28-34 s), load average 18 at the start.
  Before `52ab0cf`, of 3 runs 1 was green, one failed `perf.e2e.ts` first row (NaN, the
  measurement race) and one failed the lifecycle quit (socket closed under the reply).
- `cargo test`: preman-desktop 47, preman-protocol 21 (+3 session), preman-appearance 24 + 4.
- `cargo clippy --all-targets -p preman-appearance -p preman-desktop -p preman-protocol --features
  preman-desktop/e2e -- -D warnings`, `cargo clippy -p preman-ui --target wasm32-unknown-unknown
  -- -D warnings`, `cargo fmt --check`: clean.
- `bun run typecheck`, `bun run lint`, `bun run format:check`: clean. e2e `tsc --noEmit`: clean.
- Full Vitest not run: ports 47100-47133 were held by another session.

## Numbers (macOS arm64, release)

| | value |
| --- | --- |
| `preman.app` | 17.80 MiB (binary 17,523,712 B; foundation's 6.5 MiB had no engine: core crates, QuickJS, rustls, gRPC came with engine-2/runs) |
| DMG | 9.90 MiB (10,381,329 B) |
| wasm | 2,358,340 B (813,763 gzip -9), was 2,280,369 / 785,950 (+78 KB: persist, picker, banner) |
| JS glue | 58,292 B |
| launch to first row, warm | ~870 ms median of 5 (page origin ~240 ms after spawn, catalog in the page at ~128 ms page time) |
| launch to first row, cold | 4,050 ms (first launch of a fresh release binary, page origin 1,541 ms) |
| idle (15 s after first row) | app 95-130 MiB, engine host 11-13 MiB, WebKit 94-124 MiB (3 processes) |

Measured with the release binary built with `--features e2e` (for the webdriver), a throwaway
profile and a copy of `test/fixtures/ws`, from spawn to `performance.timeOrigin + firstRowMs`.
**Caveat:** the screen was locked (`CGSSessionScreenIsLocked`), the page was `hidden` and ran no
frames, so the first row waited out two 250 ms frame timeouts (`catalogMs` ≈ 510 ms while the
catalog arrived after 8-10 ms). With a visible window the warm figure should be ~360-400 ms;
re-measure unlocked before setting a budget.

## Deviations and risks

- Unknown top-level keys in `state.json` are kept; Electron drops them. Keeps the door open for
  either app adding a key.
- `sharedProtoRoot: null` leaves `PREMAN_SHARED_PROTO_ROOT` as the environment set it; Electron
  deletes it. Only a set preference is applied (the e2e suites pass the root through the
  environment).
- Under `PREMAN_PROFILE_DIR` the log goes to `<profile>/logs`, not `~/Library/Logs/preman`, so
  test runs never write to the real log.
- Single instance per app data directory: Electron has no lock (macOS forwards `open-file`); on
  Windows/Linux a second Electron launch starts a second app, ours forwards and exits.
- `create_workspace` and log/IO failures carry Rust's io error text (ADR-003).
- The warning box is non-blocking and its button label is the platform's (ADR-042).
- Startup line names tauri/webview instead of electron/chrome/node.
- Not ported: Node diagnostic reports (`writeReport`), `PREMAN_INSPECT`, the resource sampler,
  the live log tee, Postman migration, the updater. The Settings Diagnostics tab (page) does not
  exist yet, so `diagnostics`, `read_log`, `control_window`, `forget_workspace` and
  `reveal_in_file_manager` have no caller in the page.
- A menu event sent before the page listens is lost (Electron's too); the lifecycle spec retries.
- Engine answers cross a pipe as JSON: a very large body window costs a copy and an encode it did
  not cost in process.
- `@wdio/tauri-service` is still in `e2e/package.json` but unused; remove it when nobody needs
  `browser.tauri`.

## Open questions

1. Keep unknown top-level `state.json` keys (chosen, reversible) or drop them as Electron does?
2. Single instance on Windows/Linux: keep forwarding (chosen) or allow parallel apps per profile
   as Electron does there?
3. Size and launch budgets (ADR-020): set them from an unlocked-screen measurement; the .app grew
   to 17.8 MiB with the engine.
4. The Settings Diagnostics tab, the live log tee and the resource sampler: port them (next UI
   round) or drop the resource sampler (Electron-only metrics)?

## Proposed doc edits (for the orchestrator)

**MAP.md**: `packages/desktop/src/main/` (except `update/`) → ported, desktop-main
(`app/src/{main,store,diagnostics,hosts,engine_host,lifecycle,window,menu,dialogs}.rs`); not
ported inside it: `resources.ts` (sampler), `logstream.ts` live tee, Postman migration handlers,
`writeReport`. `preload/` → replaced by commands/events, table in `rust/handoff/desktop-main.md`.
`test/app/` harness part → done (`e2e/launch.ts`, app per spec file). Open questions: drop "e2e
throwaway profile", "live flakes" and "environment choice carries over"; add the four above and
the locked-screen caveat on launch numbers.

**DECISIONS.md**:
- ADR-043 Engine hosts are processes of the app's own binary (`--engine-host <root>`) speaking
  JSON lines on stdio; respawn ×3, 5 min reap, failure event — as `hosts.ts`. Cost: ~12 MiB and a
  pipe hop per workspace; threads rejected because they cannot contain an abort or stack overflow.
- ADR-044 The Tauri app uses Electron's `userData/state.json` in place, unknown keys kept, and is
  single-instance per app data directory (`<profile>/instance`).

**GLOSSARY.md**:
- Engine host — `preman --engine-host <root>`, `app/src/engine_host.rs`; one per open workspace.
- Hosts — the shell's registry of engine hosts, `app/src/hosts.rs` (`main/hosts.ts`).
- Throwaway profile — an app data directory from `PREMAN_PROFILE_DIR`; logs go under it too.
- Session snapshot — `protocol::session::SessionSnapshot`, a workspace's open state in
  `state.json`, written by `ui/src/persist.rs`.

**RULES.md**:
- Each wdio spec file gets its own app and throwaway profile (`e2e/launch.ts`); a spec never relies
  on what another spec left.
- A wdio read of a `data-*` measurement waits until the page wrote it.
- An e2e command that ends the app is fired without awaiting its reply.
