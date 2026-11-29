# Desktop finish: import, migration, diagnostics, find, and the parity audit

Branch `rust/desktop-finish`, from `a6364e6`. Commits, oldest first:

| Commit | What |
| --- | --- |
| `4126e47` | Import plan, Postman migration, log stream, resource sampler and proto root in the shell |
| `d209470` | Import and migrate panes, workspace search, command palette, create-and-open |
| `9904e94` | Settings tabs (Protos, Diagnostics with the live log, Resources), page panic report, live specs; `@wdio/tauri-service` dropped |
| `7b86ede` | Orphaned tabs, degraded and copyable banners, sidebar resize and remembered layout, Recent heading, divider keys |
| `f498e61` | A panic in the shell or an engine host is logged at `fatal` |
| this file | the handoff |

Out of scope, left to the sessions that own them: the updater (`Check for Updates…` stays greyed
out in `menu.rs`), packaging, the perf budgets, and the `phases` engine call (a perf instrument;
`EngineCall` documents that it is left out).

## 1. Import and migration

### Import from cURL or grpcurl

- `core-api-rs`: `ImportPlan` deserializes (the kind tag is read back by `kind_from_tag`) and is
  `PartialEq`; `host::MutateOp::ImportRequest { parent_id, plan, name }`, applied with
  `apply_import_plan` into `require_directory(parent_id)`; `EngineHost::plan_import`.
- `preman-protocol`: `EngineCall::PlanImport { text, format, parentId }`, `import.rs` (the page's
  `ImportPlan` with `label()` and `target()`, `DroppedFlag`), `MutateOp::ImportRequest`.
- `app/live.rs`: the `plan-import` arm; an `import-request` mutation drops the proto cache, as
  `host.ts` does (`protos = undefined`).
- `ui/import_pane.rs` + `ui/model/import.rs`: `ImportPane.tsx`. Reads the clipboard on open and
  keeps it only when its first word is `curl`, `curl.exe`, `grpcurl` or `grpcurl.exe`; Paste
  button; plans on commit with a stale-answer guard; Name and In (indented targets, default =
  asked parent, else the selected group, else the first); Not imported, Warnings, YAML preview;
  chip coloured by method; Import opens the new request. Opened from File > Import from cURL or
  grpcurl…, the sidebar header button, a group's context menu (with its parent) and the palette.
  The clipboard comes from `tauri-plugin-clipboard-manager` (`read_clipboard` command): WebKit's
  `navigator.clipboard.readText` shows a paste prompt Chromium does not.

### Migrate from Postman

- `app/migration.rs`: `list_postman_workspaces` and `migrate_postman_workspace` on
  `core_api_rs::migrate` (`list_cloud_workspaces`, `migrate_cloud_workspace`), each on its own
  thread with a current-thread tokio runtime. App data = `dirs::config_dir()/Postman`, as
  Electron's `join(app.getPath("appData"), "Postman")`. Progress is the `migrate-progress` event,
  unthrottled as in Electron. The destination dialog (`dialogs.rs::migrate_destination`) has the
  title "Choose an empty directory for the migrated workspace"; its button is the system's
  (ADR-042: rfd cannot name it "Migrate here").
- Menu: File > Migrate from Postman… is enabled (`menu.rs`).
- `ui/migrate_pane.rs` + `ui/model/migration.rs`: `MigratePane.tsx` stage for stage (listing,
  choosing, working with phase message and bar, done report with counts in Electron's kind order
  and Not migrated, failed with details); cancel at the destination returns to choosing; not
  dismissible while working; on success the migrated root is opened.
- e2e seams (feature `e2e` only): `PREMAN_E2E_POSTMAN_APP_DATA` (point at a fixture app data
  directory) and `PREMAN_E2E_POSTMAN_PROXY` (skip the token harvest, talk to the fake proxy from
  `test/support/postman-cloud.ts` with token `e2e-token`).

## 2. Diagnostics

- Settings has Electron's four tabs: Appearance, Protos, Diagnostics, Resources (`settings.rs`,
  `diagnostics_pane.rs`). Not remembered between openings, Escape closes (not while the log search
  holds Escape), the header button is the `Close settings` icon.
- Diagnostics: Versions `preman X · Tauri Y · WebView Z` (Electron: `Electron · Chromium · Node`),
  Engine root and Running/Stopped, Log file with stream toggle and Reveal the log folder.
- Live log (ADR 056): `diagnostics.rs` keeps the stream inside `Diagnostics`: the tail is read and
  the gate opened under the same lock `write` takes, so no line is lost or doubled between them;
  `seq` is never reset; 100 ms flush, 200-line cap dropping the oldest pending (the tail is
  exempt). The page keeps 500 lines, pins to the bottom unless scrolled up, finds with a counter,
  previous/next, clears, resizes (pointer and ArrowUp/Down ±24 px). The switch is the user's and
  survives closing the pane.
- Resources (ADR 040): `resources.rs` samples once a second only between `watch_resources(true)`
  and `(false)`, which the tab's mount and unmount send. Rows: Main (this process), `Engine — <root
  basename>` (descendants started with `--engine-host <root>`), Window (WebKit's content process),
  other descendants by name, plus on macOS WebKit's XPC services (`Network Service`, `GPU`). CPU %
  of one core, memory, peak, a one-minute sparkline, a Total row.
- Panics: the page's panic hook sends `page_error` (logged at `error`); the shell's hook logs
  `panic in the main process: …` at `fatal`; an engine host prints `the engine panicked: …` tagged
  `fatal`, which the shell's capture keeps at that level.

### The Node-only pieces, and what stands in for them

| Electron | Rust counterpart |
| --- | --- |
| Node diagnostic report on a host's `error` event (`hosts.ts` → `diagnostics.ts writeReport`) | None. A Rust host has no runtime to write a report. Its panic message is logged at `fatal` (above); its exit code and output tail already reach `HostFailure.details`. A core dump is the OS's business (`ulimit -c`, macOS crash reports in `~/Library/Logs/DiagnosticReports`, which already name the `preman` binary). |
| `PREMAN_INSPECT=1\|brk` (`--inspect` on the engine utility process) | None. There is no inspector protocol for a native process; attach a native debugger to the host instead (`lldb -p <pid>`; the Resources tab shows each host's pid). `RUST_LOG`-style tracing is not wired because core does not log through `tracing`. |

## 3. Find

Electron offers find in two places: every CodeMirror editor (Mod-f) and the body viewer's Find
button (remote find over a body that is not fully in the page). The island already carried
Electron's React `FindBar` + `findPanel`; this branch proves both with specs (json-template editor
Cmd+F in `live/settings.e2e.ts`; the body viewer button in `specs/response.e2e.ts`). The log pane
adds its own find, as Electron's does.

## 4. Parity audit

Walked `packages/desktop/src/renderer/{App.tsx, actions.ts, panes, stores, ui, model}` and
`packages/desktop/src/main`. Rows that were already at parity before this branch are grouped.

| Feature | Electron | Rust | Status |
| --- | --- | --- | --- |
| Editor, request/response, console, variables, protos, runner, command aside, drag and drop, native dialogs | `panes/*`, `stores/*` | `ui/src/*` | at parity before this branch |
| Import from cURL or grpcurl (menu, sidebar, group context, palette) | `panes/ImportPane.tsx`, `model/import.ts`, `engine/host.ts` | `ui/import_pane.rs`, `ui/model/import.rs`, `app/live.rs` | ported |
| Migrate from Postman (menu, palette) | `panes/MigratePane.tsx`, `model/migration.ts`, `main/main.ts` | `ui/migrate_pane.rs`, `app/migration.rs`, `app/menu.rs` | ported |
| Create request opens it | `actions.ts` `mutate(…, {open:true})` | `session.rs` `mutate_and_open` | ported |
| Duplicate lands below and opens | `actions.ts duplicateNode`, `model/order.ts planDuplicate` | `session.rs duplicate`, `model/order.rs plan_duplicate` | ported |
| Reveal in Finder | `actions.ts`, `main.ts` | `sidebar.rs` → `reveal_in_file_manager` | ported |
| New/duplicated environment is selected; name dialog keeps a refusal inline | `actions.ts` | `session.rs make_environment`, `shell.rs ask_create_environment`, `variables_pane.rs` | ported |
| Workspace search (⌘⇧F, sidebar mode, Enter in the filter) | `panes/SearchPane.tsx`, `stores/search.ts` | `ui/search_pane.rs`, `ui/model/search.rs`, `protocol/grep.rs` | ported |
| Command palette (⌘K, 15 commands, requests, environments) | `panes/CommandPalette.tsx`, `model/palette.ts` | `ui/palette.rs`, `ui/model/palette.rs` | ported |
| Sidebar resize (22 %, 14–40 %) with keyboard on the divider | `App.tsx` panels | `shell.rs Handle`, `ui/layout.rs` | ported |
| Layout remembered across launches | `App.tsx` localStorage `preman:panes/shell/exchange` | `layout.rs` → `save_layout` → `state.json` `layout` | ported (file, not localStorage) |
| Settings tabs; Escape closes | `panes/SettingsPane.tsx` | `settings.rs` | ported |
| Shared proto root (Settings > Protos), reaping hosts on change | `SettingsPane.tsx`, `main.ts` | `settings.rs`, `main.rs save_shared_proto_root` | ported |
| Diagnostics tab, live log | `SettingsPane.tsx`, `main/logstream.ts`, `stores/log.ts`, `model/log.ts` | `diagnostics_pane.rs`, `app/diagnostics.rs`, `model/log.rs` | ported |
| Resources tab | `SettingsPane.tsx`, `main/resources.ts`, `ui/Sparkline.tsx` | `diagnostics_pane.rs`, `app/resources.rs`, `model/resources.rs` | ported |
| Orphaned tab ("This file is gone from disk…"), deleted-while-editing conflict | `DocumentChrome.tsx` | `request_editor.rs`, `model/tabs.rs` | ported |
| Delete closes the node's tabs | `actions.ts deleteNode` | `sidebar.rs doomed_tabs` | ported |
| Banner Copy error | `ui/Banner.tsx` | `controls.rs` | ported |
| Degraded engine: warn banner with Dismiss | `App.tsx` | `shell.rs #degraded-banner` | ported |
| Workspace picker "Recent" heading | `App.tsx` | `menu.rs Entry::Label`, `shell.rs` | ported |
| Progress bar | `ui/Progress.tsx` | `controls.rs Progress` | ported |
| View menu: Reload, Force Reload, DevTools (debug), Actual Size, Zoom In/Out, Full Screen | `main.ts` `viewMenu` role | `menu.rs`, `main.rs view_menu` | ported (Force Reload = Reload) |
| Edit menu: Paste and Match Style, Delete, Speech; Window: Bring All to Front | `editMenu`/`windowMenu` roles | — | not portable: Tauri 2 has no such predefined items |
| Main-process crash log | `main.ts uncaughtExceptionMonitor` | `main.rs` panic hook | ported |
| Check for Updates… | `main/update/` | — | other session (updater) |
| Find in every editor and the body viewer | `ui/FindBar.tsx`, `BodyViewer.tsx` | island `FindBar`, `body_viewer.rs` | at parity, now covered by specs |
| Tooltips | Radix tooltips | native `title` | deliberate, unchanged |
| Overlay crossfade 0.14 s, console expand animation | `App.tsx` motion | — | not ported (cosmetic) |
| Sidebar menu shows "Enter" beside Send | `Sidebar.tsx` | `sidebar.rs` | same in both: nothing binds it |
| Forget a workspace | `main.ts` (no UI) | `forget_workspace` (no UI) | same in both |
| Theme picker: 43 swatch cards; density px sub-label; font hint wording | `SettingsPane.tsx` | `settings.rs` select | partial, unchanged (appearance round's choice) |
| Window minimum 900×560 | `main.ts` | `window.rs` | at parity |
| Extras in Rust only | — | Ctrl+Tab cycling, tree keyboard navigation, tab keyboard reorder, ArrowDown from filter to tree | kept |

`@wdio/tauri-service` is gone from `rust/desktop/e2e/package.json` (and the lock and tsconfig).

## Numbers

Unlocked desktop, Apple Silicon, debug e2e build.

- `bun run tauri:test`: sample suite 9/9 spec files green (32 s), live suite 8/8 spec files green
  (47 s). New live specs: `live/migrate.e2e.ts` (3), `live/panes.e2e.ts` (9), `live/settings.e2e.ts`
  (6); `live/lifecycle.e2e.ts` gained the remembered sidebar share and the new menus.
- `cargo test`: preman-ui 318, preman-desktop (e2e) 56, preman-protocol 24, preman-appearance
  4 + 20; core-api-rs 6 + 15 + 15 + 43 + 8 + 14.
- 58 files, +6.2k / −0.8k lines across the five commits.

## Checks

All clean at `f498e61`: `bun run typecheck`, `bun run lint`, `bun run format:check`;
`cargo fmt --all --check` (rust/desktop and rust/core-api-rs); clippy `-D warnings` on
preman-ui (`--target wasm32-unknown-unknown --all-targets`), preman-desktop
(`--features preman-desktop/e2e --all-targets`), preman-protocol, preman-appearance and
core-api-rs.

## Deviations from Electron

- Migration destination button is the system's "Open", not "Migrate here" (ADR-042).
- Memory in Resources is resident memory from `sysinfo`; Electron shows Chromium's working set.
  The caption says which. Peak is the highest seen while the tab was open (no OS peak via sysinfo).
- On macOS, WebKit's XPC services are not children of the app; they are counted when started
  after the shell. Another WebKit app launched later would be counted too. The tab says so.
- Force Reload is Reload: WKWebView has no cache-bypassing reload through Tauri.
- Layout is remembered in `state.json` (`layout`), not the page's localStorage, so it survives a
  profile copy and is read before the first frame.
- Versions line names Tauri and the WebView instead of Electron, Chromium and Node.
- Changing the shared proto root closes Settings, because the workspace is reopened (Electron's
  new engine port dismisses the overlay the same way).

## Open questions

1. Should the resource sampler stop counting WebKit XPC processes that it cannot tie to this app
   (safer, but the Window row then misses WebKit's GPU and network costs)? Kept counting.
2. Should `Force Reload` be dropped from the View menu rather than alias Reload? Kept, for the
   shortcut.
3. The theme picker as swatch cards (Electron) versus the select: left as is.

## Proposed doc edits (not applied; MAP, DECISIONS, GLOSSARY and RULES are not mine to edit)

- **ADR-048: No Node diagnostics in the Rust app.** Node diagnostic reports and `PREMAN_INSPECT`
  have no counterpart; a panic is logged at `fatal` from the shell and each host, and a native
  debugger attaches by the pid the Resources tab shows. Cost: no post-mortem heap or stack report
  in the log folder.
- **ADR-049: Resources counts WebKit's XPC services by start time.** On macOS the content,
  network and GPU processes are launchd's children, not the app's; counting those started after
  the shell is the only signal. Cost: a WebKit app launched later is counted too.
- **ADR-050: The layout lives in `state.json`.** Not localStorage: the shell reads it before the
  window exists (boot script). Cost: one more key Electron's state file does not have; Electron
  ignores unknown keys (ADR-046 keeps the file shared).
- **ADR-051: Migration and import run in the shell and the host they already use.** Migration in
  the shell process on its own tokio runtime per call (Electron: main process); import planning in
  the workspace's engine host. Cost: none new.
- MAP.md: mark "Import/migration window", "Diagnostics tab", "React find bar" and the parity audit
  done on `rust/desktop-finish`; leave "Check for Updates…" to desktop-update.
- GLOSSARY.md: "orphaned tab" — a tab whose file left the disk; it stays open and saving writes
  the file back.
