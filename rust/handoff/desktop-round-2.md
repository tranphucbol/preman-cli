# Handoff: Phase C desktop round 2 (live traffic lights, sidebar, tab strip)

Branch `rust/desktop-round-2`, started from 7e5fbc5 (ADR-029 recorded). Nothing under `packages/`
was changed; the Electron app builds and runs as before.

## Done

| Step | Where | State |
| --- | --- | --- |
| 1. Window buttons follow the density live (ADR-029) | `app/src/traffic_lights.rs` | placed, re-placed on density change, resize and scale change; e2e proves the frame |
| 2. Shared protocol crate | `rust/desktop/protocol` (`preman-protocol`, lib `protocol`) | byte-identical to `buildCatalog` output for three committed fixtures |
| 3. Sidebar, filter box, tab strip in Dioxus | `ui/src/sidebar.rs`, `tab_strip.rs`, `menu.rs`, `workspace.rs`, `model/` | Electron's markup and classes, virtualized, over a sample catalog |
| 4. Engine work as typed intents | `protocol/src/intent.rs`, `app/src/workspace.rs` | logged to stderr as `preman intent: {json}` and kept for e2e |
| 5. WebdriverIO specs | `rust/desktop/e2e/specs` | 21 passing, 1 skipped (screenshots, opt-in) |

Commits: f547e8c (traffic lights), dcd657b (protocol crate + UI model), fce5874 (Dioxus sidebar,
tab strip, intents stub, specs), f90d6b1 (rows remount on density change, screenshots), plus the
commit carrying this file.

### Traffic lights (ADR-029)

- `app/src/traffic_lights.rs` (113 lines) owns the placement. The window is built **without**
  `traffic_light_position`: tao keeps its own inset in the view's ivars and re-applies it in
  `drawRect:`, `set_title` and on leaving full screen, so moving the buttons beside it would be
  undone on the next redraw. Tauri 2.12's public `Window` has no setter (the runtime's
  `set_traffic_light_position` is not reachable). The module stores the position in managed state
  and re-applies it on `Resized` and `ScaleFactorChanged`.
- Two `unsafe` blocks, each with `// SAFETY:`: turning `ns_window()` into `&NSWindow` (on the main
  thread, checked with `MainThreadMarker`) and `close.superview().superview()` (the titlebar
  container). Everything else goes through objc2's safe bindings.
- Lint choice: `forbid` cannot be lifted for one module, and Cargo cannot merge
  `[lints] workspace = true` with local keys. So `app/Cargo.toml` copies the workspace lint table
  with `unsafe_code = "deny"`, and `main.rs` lifts it for the one module with
  `#[expect(unsafe_code, reason = "ADR-029: …")]`. Every other module in the app crate still
  fails on `unsafe` (deny), and every other crate keeps `forbid`.
- Found on the way: tao's arithmetic (container height = button height + y) left AppKit's own
  offset inside the container, so the foundation's lights sat 9pt above where Electron puts them
  (visible in `shell-preman-dark-islands-default.png`). They are now centred in the bar, as
  `main.ts` centres them (`y = round((bar - 12) / 2)`).
- Proof: e2e-only command `e2e_traffic_light_frame` returns the close button's frame in points
  from the window's top-left; `specs/traffic-lights.e2e.ts` picks each density and asserts the
  button's middle is within 0.5pt of the bar's middle, x = 12, and the tops strictly increase;
  a second test resizes the window and asserts the frame is unchanged.

### Protocol crate: what is mirrored

From `packages/desktop/src/engine/protocol.ts` and `packages/core/src/api/catalog.ts`, same JSON
shape (camelCase, optional fields omitted, integral `order` written as an integer):

- `Catalog`, `CatalogNode`, `CatalogNodeKind`, `CatalogProtocol`, `SnapshotEnvironment`
- `GitStatus`, `GitFileStatus`
- `RequestKind`, `DocumentKind`, `SessionTab`
- `MutateOp` (tag `op`): `create-request`, `create-folder`, `create-collection`, `duplicate`,
  `rename`, `move`, `delete`, `reorder`; `MutateResult`, `EngineError`
- constants `ORDER_STEP`, `ORDER_ABSENT`, `GROUP_DEFINITION_SUFFIX`, `SUB_TABS`, `DEFAULT_SUB_TAB`

Not mirrored yet (nothing reads them): `create-environment`, `duplicate-environment`,
`import-request` (needs the import plan type), `EngineRequest`/`EngineResponse`, `EnginePush`,
`SessionSnapshot`, `SessionDraft`, the run and read/write-node payloads.

`fixtures/{ws,http-ws,big}.catalog.json` are `buildCatalog` output (root rewritten to
`/workspace`), regenerated with
`node --import ./rust/ts-source.mjs rust/desktop/protocol/scripts/fixtures.ts`. Tests prove each
round-trips byte for byte, and that feature `sample`'s generator (`big-workspace.ts`'s shape)
writes `big.catalog.json` byte for byte.

### UI port

- `model/` (pure, host-tested): `tree.rs` (`filterTree`, `splitName`, `computeVisible`, fold,
  and the new keyboard walk), `order.rs` (`orderBetween`, `resolveDrop`, exact port), `git.rs`
  (`deriveGitDecorations`, marks and titles), `tabs.rs` (open, close with Electron's neighbour
  rule, activate, reorder).
- `workspace.rs`: `WorkspaceStore`, the catalog and tabs stores as Dioxus signals.
- `sidebar.rs`: header (fold all, search, new collection, import), filter box, virtualized tree
  (rows absolutely placed at `index * row`, the height from `Density::tokens().row`, 8 rows of
  overscan, a new row height remounts the rows like Electron's `key={rowHeight}`), empty states,
  git and unsaved marks, filter highlight, pointer drag with Electron's drop sides and
  indicators, context menu with Electron's items in Electron's order.
- `tab_strip.rs`: tabs with Electron's classes, middle-click close, dirty dot that turns into the
  close button on hover, close confirmation for an unsaved tab, reorder.
- `menu.rs`: the context menu (Radix's behaviour Electron relies on: opens at the pointer, arrow
  keys, Enter, Escape, click outside, clamped into the window).
- `shortcuts.rs`: Cmd+F (filter), Cmd+B (sidebar), Cmd+, (settings), Cmd+S (save), Cmd+Enter
  (send), Ctrl+Tab / Ctrl+Shift+Tab (next/previous tab).

### Sample data

`PREMAN_SAMPLE_CATALOG` picks what the shell serves: `ws` (test/fixtures/ws, with a synthetic git
status: Echo modified, nested/Deep Echo untracked), `http-ws`, `big` (5000 requests, 5600 nodes)
or `big:N`. Unset means no workspace ("No workspace open."). `wdio.conf.ts` sets `ws`. The e2e
build adds `e2e_load_sample(name)`, which pushes another sample over the `catalog` event.

### Intents (engine work the stub logs)

`protocol::Intent`, tag `intent`, sent through the `intent` command:

| Intent | Raised by |
| --- | --- |
| `send {nodeId}` | context menu Send, Cmd+Enter |
| `run {nodeId}` | context menu Run… |
| `copy-as-command {nodeId}` | Copy as cURL or grpcurl |
| `create-request {parentId, kind}` | New HTTP request, New gRPC request |
| `create-folder {parentId}` | New folder |
| `create-collection` | header New collection |
| `import {parentId?}` | Import from cURL or grpcurl…, header Import |
| `duplicate {nodeId}` | Duplicate |
| `rename {nodeId}` | Rename (Electron asks for the name first; no dialog yet) |
| `delete {nodeId}` | Delete (Electron confirms first; no dialog yet) |
| `reveal {file}` | Reveal in Finder |
| `search {text}` | Enter in the filter, header Search |
| `save {nodeId}` | Cmd+S |
| `apply {ops: MutateOp[]}` | a drop in the tree (`resolveDrop`'s plan) |

## Commands

From `rust/desktop` with `PATH=$HOME/.cargo/bin:$PATH`:

- `cargo test -p preman-protocol --features sample`, `cargo test -p preman-ui` (host),
  `cargo test -p preman-desktop` (needs `bash scripts/build.sh web` first), `cargo test -p preman-appearance`
- `cargo clippy --all-targets -p preman-appearance -p preman-protocol -p preman-desktop --features preman-desktop/e2e,preman-protocol/sample -- -D warnings`
- `cargo clippy -p preman-ui --target wasm32-unknown-unknown -- -D warnings`, `cargo fmt --check`
- `bun run tauri:test` from the root: the whole e2e run
- Faster loop: `bash scripts/build.sh e2e`, then in `e2e/`:
  `PREMAN_TAURI_APP=1 npx wdio run wdio.conf.ts --spec specs/sidebar.e2e.ts`
- Screenshots: add `PREMAN_SCREENSHOT_DIR=<dir>` to that, with `--spec specs/screenshots.e2e.ts`
- `PREMAN_SAMPLE_CATALOG=big bun run tauri:run` to look at the 5000-request tree by hand

## Measured (macOS, arm64; debug Rust app, release wasm, WKWebView)

| What | Tauri (this branch) | Electron (`docs/performance.md`) |
| --- | --- | --- |
| Launch to first row painted (page time) | 174-208 ms | cold start to first row 403-435 ms, budget 800 |
| Catalog invoke to first row (fixture) | 66-82 ms | — |
| 5000 requests: catalog received to first row | 25-34 ms | 36 ms (crosses the port, re-index, first paint) |
| 5000 requests: scroll, 175 frames | median 17.0 ms, worst 18-19 ms, 39 rows mounted | budget: no gap ≥ 2 refresh periods, ≤ 200 rows |
| Filter keystroke to painted tree (5000) | 28-33 ms, including two rAF waits | 4 ms budget is `filterTree` alone at 1000 requests |
| wasm bundle | 1.24 MB | — |

The 5000-request number starts where the catalog reaches the page: there is no engine, so
Electron's 2.0-2.2 s open (1.3 s of it `buildCatalog`) has nothing to compare against yet. The
filter number is not the same measure as Electron's budget; a host benchmark of
`Tree::filter` would be.

## Screenshots

`tauri-sidebar-tabs-{compact,default,comfortable}.png` next to
`electron-sidebar-tabs-{compact,default,comfortable}.png`: the fixture workspace, Echo, Ping and
Deep Echo open, Echo active, preman Dark, islands. The selected row's band lands on the same
pixel rows in both at every density. Electron's were taken with `test/app/harness.ts` against a
git-initialised copy of `test/fixtures/ws` (Echo modified, Deep Echo untracked); the script is
not committed.

## Deviations from the TypeScript

- Tree keyboard navigation (Electron has none, its rows are `tabIndex=-1` "yet"): the tree is one
  tab stop with `aria-activedescendant`; Up/Down/Home/End move, Right unfolds or enters, Left
  folds or goes to the parent, Enter activates, ContextMenu or Shift+F10 opens the menu. ArrowDown
  in the filter box moves into the tree.
- Tab reorder (Electron has none): pointer drag, and Alt+Left/Right. Left/Right/Home/End walk the
  tabs. Ctrl+Tab and Ctrl+Shift+Tab switch tabs.
- No opening skeleton: the opening state is the quiet empty pane.
- Header Search, New collection and Import raise intents instead of opening their panes and
  dialogs; Rename and Delete raise intents without the name prompt and the confirmation.
- Tooltips are `title` attributes. The context menu is positioned by hand (clamped to the
  window), not by Radix.
- The tab bar row has no + button and no environment picker; the title bar still says
  "No workspace".
- The editor below the tabs is the foundation's sample, not per tab; an edit marks the active tab
  unsaved, which is what the close confirmation and Cmd+S are tested against.
- The tree is `select-none` so a drag never selects text in WKWebView.
- Activating a tab does not move the tree selection (Electron's App does not either, as far as
  the screenshots show; worth confirming once the session store lands).

## Next

- Engine round: replace the intent stub with the engine (catalog from `buildCatalog`, mutations,
  save, run), mirror `EngineRequest`/`EngineResponse`/`EnginePush` in `preman-protocol`.
- Dialogs: name prompt (create, rename), delete confirmation, import.
- Session: persist open tabs, active node and collapsed ids (`SessionSnapshot`).
- Title bar workspace picker; tab bar + button and environment picker.
- Measure first-row and scroll on a release `.app`, and add a host benchmark for `Tree::filter`.

## Risks

- The traffic-light placement depends on AppKit's view hierarchy (`close.superview.superview`)
  and on tao not starting to manage the inset itself: re-check on each Tauri or macOS upgrade
  (ADR-029's stated cost). The e2e spec is the tripwire.
- WebDriver in WKWebView cannot right-click (the specs dispatch `contextmenu`) or pick a native
  `<select>` option; menu behaviour under a real right click is checked by hand only.
- `bg-selected` renders a shade apart (27,39,65 vs Electron's 30,39,63): the same token through
  WebKit's colour mixing; harmless, but a pixel diff would flag it.
- Dioxus ignores `key` outside a list. Three places that need a remount (rows per height, filter
  box per root, menu per opening) are written as one-item lists; any new keyed remount must be
  too.
