# Desktop UI in Rust on Tauri 2: research

Status: research only. Nothing under `packages/` changes because of this file.
Fixed by the user: the shell is **Tauri 2**, and the UI becomes Rust too, replacing the React 19 +
Zustand + Tailwind v4 + CodeMirror 6 + Radix renderer in `packages/desktop/src/renderer/`.
Every claim about a third-party tool links its primary source. Claims about preman link a path in
this repo. Versions are as of 28 Nov 2026.

---

## 0. What has to be replaced

### 0.1 Renderer (`packages/desktop/src/renderer/`)

About 31k lines across renderer, main, preload and engine host. The 44 files in
`appearance/themes/` are not counted: 43 generated themes plus an index, each about 72 lines of data.

| Area | Files (lines) | What it does |
|---|---|---|
| Shell view | `App.tsx` 1675, `actions.ts` 825, `client.ts` 194, `persist.ts` 177 | layout, commands, port client, persistence |
| Panes | `RequestEditor` 1618, `SettingsPane` 1339, `Sidebar` 873, `ProtosPane` 584, `VariablesPane` 463, `RunnerPane` 447, `MigratePane` 423, `ImportPane` 411, `ConsoleDrawer` 379, `ResponsePane` 375, `BodyViewer` 303, `CommandPane` 278, `KeyValueGrid` 274, `CommandPalette` 262, `StreamViewer` 220, `DocumentChrome` 212, `SearchPane` 195, `TabStrip` 158, plus `GroupEditor`, `BodyPreview`, `ResponseFailure` | every visible surface |
| Stores (Zustand) | `runs.ts` 622, `session.ts` 470, `tabs.ts` 318, `catalog.ts` 301, `appearance.ts` 164, `update` | one store per subscription |
| Model (pure) | `response.ts` 653, `request.ts` 479, `body.ts` 373, `auth.ts` 345, `stream.ts` 154, `find.ts` 162, `command`, `comments`, `protos`, `order`, `import`, `log`, `resources`, `update` | can be ported mechanically, and tested without a UI |
| UI kit | `Controls.tsx` 598, `Dialog.tsx` 412, `CodeEditor.tsx` 445, `template.ts` 389, `TokenBox.tsx` 328, `FindBar.tsx` 315, `editorTheme.ts` 233, `findPanel.ts` 219, `palette.ts` 212, `format.ts` 211, `TokenOverlay` 205, `Banner` 203, `Menu.tsx` 149, `icons.ts` 148, `Tabs.tsx`, `motion.tsx`, `Skeleton`, `Progress`, `highlight.ts`, `editorKeymap.ts`, `shell.ts`, `cn` | Radix wrappers, the editor, the token-aware inputs |
| Appearance | `app.css` 471, `apply.ts` 154, `tokens.ts` 169, `islands.ts` 153, `density.ts`, `fonts.ts`, `theme.ts`, `contrast.ts`, `themes/` (43) | design tokens as data, applied as CSS custom properties |

Dependencies that need a replacement (`packages/desktop/package.json`): react 19, zustand 5,
tailwindcss 4.3 (CSS-first `@theme`, no config file), seven `@radix-ui/react-*` packages (select,
context-menu, dialog, dropdown-menu, popover, tabs, tooltip), `@tanstack/react-virtual` (7 uses),
`react-resizable-panels` v4, `motion` 13 (LazyMotion/domMax), `@dnd-kit/core` (sidebar reorder,
with screen-reader instructions), `@phosphor-icons/react`, and the CodeMirror 6 packages listed in §2.

CSS features the renderer depends on: `@starting-style` (10 uses, enter animations without JS),
`oklab` (6), `color-mix` (6), `@layer` (4), `scrollbar-width`/`scrollbar-color`, `inert`, `:has()`
(through `has-[:focus-visible]`), `overscroll-behavior`, `<details>` (`group-open:`), and
`-webkit-app-region` (`app.css` lines 257 and 261, the title-bar drag region).

### 0.2 Main process and preload

- `main/main.ts` (1115): one `BrowserWindow` with `titleBarStyle: "hiddenInset"`, a traffic-light
  position computed from the bar height and **moved live** with `setWindowButtonPosition` when the
  density changes; the app menu; about six `showOpenDialog` sites, `showSaveDialog` for report
  export, `showMessageBox`; `shell.showItemInFolder`; crash handling (`render-process-gone`).
- `main/hosts.ts` (307): one `utilityProcess` per open workspace, forked lazily and reaped when
  idle. `MessageChannelMain` hands one port to the engine and one to the renderer, so the main
  process is not in the request path (ADR 002).
- `main/store.ts` (267): `state.json` (workspaces, tabs, drafts, window bounds; tells EACCES apart).
- `main/diagnostics.ts` (295) and `logstream.ts`: one log file plus the host output tail
  (ADR 035/036/056).
- `main/update/` (`updater.ts` 451, `manifest.ts` 203, `swap.ts` 134): the self-updater described
  in ADR 054 (see §3.6).
- `preload/bridge.ts` (717) + `preload.ts` (229): the `contextBridge` surface, `DEFAULT_PREFERENCES`
  and synchronous preferences at first paint (ADR 022).

### 0.3 The contract (`packages/desktop/src/engine/protocol.ts`, 620)

`EngineRequest` kinds: `catalog`, `mutate` (`MutateOp` union), `run`, `cancel`, `variables`,
`preview`, `grep`, `specs`, `phases`, plus body window, search and format. `EngineResponse`
is `{id, ok, data | error}`. Pushes are `run-event`, `run-done`, `catalog`, `external-change`,
`git-status` and `degraded`. Constants: `VARIABLE_TOKEN_SOURCE`, `ORDER_STEP` 1000,
`BODY_WINDOW_BYTES` 64 KiB, `BODY_FORMAT_LIMIT_BYTES` 2 MiB, `SHARED_PROTO_ROOT`, `PHASES`,
`LOG_LEVELS`. This file is the spec for the Rust IPC types. Port it first, as `serde` types shared by
the core crate and the UI crate.

### 0.4 Tests

- `test/app/harness.ts` (143) launches the built `dist/main/main.js` through
  `playwright-core`'s `_electron.launch` with a throwaway profile and 1200×800 content.
  `smoke.test.ts` (190) and `islands.test.ts` (251) run on it, and `docker/` runs it on Linux
  under Xvfb with macOS-metric fonts.
- `test/app/media/recorder.ts` records the README GIFs through a CDP DevTools screencast and ffmpeg.
- `test/renderer/perf.app.test.ts` (1191) launches Electron 12 times and checks these budgets:
  start 800 ms, idle RSS 450 MB, dropped frame 32 ms, tab switch 16 ms, keystroke 8 ms,
  long task 50 ms, theme switch 16 ms, tab open 8 ms, banner 1000 ms, open big 4000 ms,
  skeleton 2000 ms. The renderer probe (`RENDERER_PROBE_KEY`) is built on `requestAnimationFrame`
  and `performance.now()`, not on the Long Tasks API. The main-process probe goes through
  `app.evaluate`.

### 0.5 ADRs this migration reverses or touches

- **001 Electron, not Tauri.** It rejected Tauri because the core is Node: grpc-js and the
  `node:vm` pm sandbox with chai, cheerio, crypto-js, xml2js, lodash, moment and faker. It called a
  Rust rewrite of `pm.*` "unbounded". **This must be superseded by a new ADR before any code.** The
  pm sandbox still needs a JavaScript engine wherever it ends up; that is out of scope here, but the
  UI plan must not assume it disappears.
- 002 (three processes, direct port), 008 (React + Zustand), 009 (Radix fenced), 012 (one window,
  many workspaces), 013 (bodies stay in the engine), 014 (CodeMirror everywhere), 016/017 (perf
  budget asserted, blocking read at the median), 020/021 (themes and density are data owned by the
  TypeScript), 022 (preferences synchronous at first paint), 052 (SSE as a response in parts),
  054/055 (self-updater, update in the title bar), 058 (islands).

---

## 1. UI framework

### 1.1 Two families, and why only one fits the decision

**Web-in-webview.** Rust compiled to wasm drives the DOM inside Tauri's webview. CSS, Tailwind and
the 43 themes carry over as they are. Candidates: Leptos, Dioxus (web renderer), Yew, Sycamore.

**Native.** Slint, egui, Iced and GPUI draw with their own renderer and **replace** the webview.
Dioxus desktop and Dioxus Native are a separate case, covered below.

- Slint uses declarative `.slint` markup, and its licence is royalty-free, GPL or commercial
  (https://github.com/slint-ui/slint).
- egui is immediate mode, gets accessibility through AccessKit, and describes itself as "easier to
  use, but less powerful" (https://github.com/emilk/egui).
- Iced is Elm-inspired and "currently experimental software" (https://github.com/iced-rs/iced).
- GPUI is "pre-1.0. There will often be breaking changes"
  (https://github.com/zed-industries/zed/tree/main/crates/gpui).
- floem, from Lapce, last released 0.2.0 in Nov 2024 (https://crates.io/crates/floem).

None of the native options reads CSS, so `app.css`, `@theme`, the themes as custom properties, the
contrast audit and `docs/design-system.md` would all be rewritten as code. None of them runs inside
Tauri, so choosing one means dropping Tauri. **Rejected:** they contradict the Tauri decision and
throw away the design system.

Dioxus desktop is its own webview shell: `dioxus-desktop` 0.7.10 calls itself a "WebView renderer
for Dioxus" (https://crates.io/crates/dioxus-desktop). It competes with Tauri rather than running in
it. Dioxus Native (Blitz) is "currently in a beta state", and its git versions track Dioxus
0.8.0-alpha (https://github.com/DioxusLabs/blitz). Both are out.

### 1.2 What Tauri documents for Rust frontends

Tauri's frontend page lists only **Leptos** and **Trunk** under Rust. Yew, Sycamore and Dioxus have
no pages, but "Framework not listed? … may work without additional configuration"
(https://v2.tauri.app/start/frontend/). The Leptos guide, written for Leptos 0.6, asks for:

- CSR or SSG only ("Tauri doesn't officially support server based solutions");
- `serve.ws_protocol = "ws"`;
- `withGlobalTauri: true`, so the APIs on `window.__TAURI__` "can be imported using wasm-bindgen";
- `beforeDevCommand: trunk serve`, `devUrl: http://localhost:1420`, `beforeBuildCommand: trunk build`,
  `frontendDist: ../dist`

(https://v2.tauri.app/start/frontend/leptos/, https://v2.tauri.app/start/frontend/trunk/). Any wasm
framework uses the same pattern, Dioxus web included: a static bundle plus wasm-bindgen calls into
`window.__TAURI__.core.invoke`.

There is no maintained typed Rust binding for `@tauri-apps/api`. `tauri-sys` is not on crates.io,
and `tauri-wasm-rs` 0.1.3 has about 30 downloads (https://crates.io/crates/tauri-wasm-rs). Plan on
**about 300 lines of our own `#[wasm_bindgen]` externs** for `invoke`, `Channel`, `listen`,
`getCurrentWindow`, the dialogs and drag-drop.

### 1.3 Version facts

- leptos 0.8.23 (https://docs.rs/crate/leptos/latest)
- dioxus 0.7.10 (https://docs.rs/crate/dioxus/latest)
- tauri 2.12.7 (https://docs.rs/crate/tauri/latest)

### 1.4 Feature-by-feature: Leptos vs Dioxus (web) for this renderer

Yew and Sycamore are left out of the table. Neither has a Tauri page
(https://v2.tauri.app/start/frontend/), and neither has a primitives library comparable to the two
below, so they come out worse than Leptos on every row.

| Need (current lib) | Leptos 0.8 | Dioxus 0.7 (web) |
|---|---|---|
| Tailwind v4 / CSS tokens | Plain CSS; Tailwind scans `.rs` as text (https://tailwindcss.com/docs/detecting-classes-in-source-files) | README: "styled with HTML and CSS. Use the built-in TailwindCSS support" (https://github.com/DioxusLabs/dioxus) |
| Radix (select, context-menu, dialog, dropdown, popover, tabs, tooltip) | Rust Radix is **archived** ("This project is unmaintained"). Its Leptos port has menu, popper, dismissable-layer and focus-scope, but **no** select, dialog, context-menu, dropdown, popover, tabs or tooltip (https://github.com/RustForWeb/radix). Thaw 0.4.8 was last updated Aug 2025 (https://github.com/leptos-rs/awesome-leptos) | First-party primitives "modeled after shadcn/ui and Radix-Primitives" that "must adhere to WAI-ARIA APG": alert_dialog, context_menu, dialog, dropdown_menu, popover, select, tabs, tooltip, toast, menubar, combobox, scroll_area… (https://github.com/DioxusLabs/components). `main` targets 0.8 and the `v0.7` branch targets 0.7. The crates.io crate is a 0.0.0 placeholder, so it is a **git dependency** |
| Virtual list, 5000+ rows (`@tanstack/react-virtual`) | Only tiny crates: `leptos_virtual_scroller` 0.1.1, `leptoskit_virtual` 0.3.0 (crates.io). leptos-use 0.20 has no virtual list (https://docs.rs/leptos-use/latest/leptos_use/) | `virtual_list` primitive in the components repo (https://github.com/DioxusLabs/components) |
| Drag and drop (`@dnd-kit`) | leptos-use `use_draggable`, `use_drop_zone`; `leptos_dnd` 0.1.4, `leptos_drag_reorder` (awesome-leptos) | `drag_and_drop_list` primitive (https://github.com/DioxusLabs/components) |
| Resizable panels | none found; write it | none found; write it |
| Animation (`motion`) | `leptos_animate` 0.1.15: FLIP plus in/out (awesome-leptos) | `dioxus-motion` 0.4.0 (https://crates.io/crates/dioxus-motion) |
| Floating positioning | Rust Floating UI, Leptos port (https://floating-ui.rustforweb.org) | inside the popover and tooltip primitives |
| Tauri docs | yes (https://v2.tauri.app/start/frontend/leptos/) | no page; works as a static wasm bundle |

Whichever framework you pick, write the virtualizer, the resizable panels and the drag-reorder
yourself. The constraints are specific: rows positioned by `translateY(index * rowHeight)` with the
height read from the density tokens (`docs/design-system.md`, "Virtualized rows" and "Sidebar column
invariant"). Expect about 400 lines each for the virtualizer and the panels. Most animations can stay
in CSS (`@starting-style`, transitions on custom properties); only the banner, the overlay swap and
the title-bar chip use `motion` today.

### 1.5 Verdict

**Dioxus 0.7, web renderer, wasm, inside Tauri 2.** It is the only Rust web framework whose
maintainers ship an APG-conformant primitive set that covers all seven Radix packages in use. The
costs are a git dependency pinned to the `v0.7` branch and no Tauri documentation page. With Leptos,
we would write and maintain those seven primitives ourselves, because the only Radix port is
archived.

---

## 2. The code editor

### 2.1 What preman uses from CodeMirror 6

Found in `ui/CodeEditor.tsx`, `template.ts`, `editorTheme.ts`, `editorKeymap.ts`, `findPanel.ts`,
`FindBar.tsx`, `highlight.ts`, `shell.ts` and `model/find.ts`:

- `@codemirror/state`: EditorState, Compartment, StateField, StateEffect, Prec.
- `@codemirror/view`: EditorView, drawSelection, highlightActiveLine(Gutter), keymap, lineNumbers,
  placeholder, tooltips, runScopeHandlers, Panel.
- `@codemirror/commands`: history, defaultKeymap, indentWithTab, CommentTokens.
- `@codemirror/autocomplete`: `closeBrackets` only.
- `@codemirror/language`: bracketMatching, foldGutter, indentOnInput, `HighlightStyle`,
  `StreamLanguage` (the shell language), `LanguageSupport`.
- `@codemirror/search` and `@codemirror/lint`.
- `lang-json`, `lang-yaml`, `lang-xml`, `lang-javascript`.
- `@lezer/common` (Parser, Input, PartialParse, TreeFragment) and `@lezer/highlight`.

Custom parts:

- **`template.ts`.** JSON with `{{token}}`. It wraps the Lezer JSON parser in a length-preserving
  mask: each `{{…}}` becomes a JSON number of the same length, and comments are blanked (ADR 047).
  Positions therefore map 1:1 and incremental parsing still works. Tokens and comments are painted
  back as decorations, and a linter runs on top.
- **FindBar.** Our own React find widget, portaled into a CodeMirror panel (plan 023).
- **Theme.** `EditorView.theme` over the CSS variables, so all 43 themes reach the editor.
- **Uncontrolled editing.** The editor calls `onCommit` on blur.
- **`BodyViewer`.** Holds only a window of the body and appends the next 64 KiB window near the
  bottom. The find bar counts hits that the engine finds (ADR 013/053).

### 2.2 What exists in Rust

- `codemirror` 0.2.0 (https://crates.io/crates/codemirror): a thin wasm-bindgen wrapper, last
  released Aug 2024, about 2.9k downloads.
- `dioxus_codemirror` 0.3.1 (https://crates.io/crates/dioxus_codemirror): about 800 downloads.
- Monaco wrappers (`monaco-leptos`, `monaco-dioxus`, 0.1.3) and `rustaco-*`: about 100 downloads
  each.

**No Rust-native web code editor exists** with incremental parsing, folding, lint, search panels
and decorations. Building one means rewriting CodeMirror. Nothing here would survive review.

### 2.3 Strategy: keep CodeMirror as a JS island

- Keep the editor code as a small TypeScript package (`editor-island/`): `CodeEditor` without React,
  `template.ts`, `editorTheme.ts`, `editorKeymap.ts`, `findPanel.ts`, `shell.ts` and `highlight.ts`,
  about 1.6k lines kept nearly verbatim. Bundle it with esbuild or Vite into one ES module that Trunk
  or `dx` copies into the frontend dist.
- Expose a narrow imperative API: `create(el, opts) -> handle`, `setDoc`, `setLanguage`,
  `setReadOnly`, `appendWindow`, `focus`, `destroy`, and callbacks `onCommit`, `onFind` and
  `onRequestWindow`. Bind it with `#[wasm_bindgen(module = "/editor-island.js")]` externs, about
  150 lines. Dioxus mounts it on an element through `onmounted`.
- Port the FindBar UI to Rust. It talks to the island through a find-state callback, so the panel
  portal becomes a slot element that the island reserves.
- `{{token}}` inputs outside the editor (`TokenBox`, `TokenOverlay`) are plain inputs with overlays
  and can be Rust.

This is a deliberate exception to "the UI is Rust". It is about 5% of the UI and needs its own ADR.
It also keeps the length-preserving mask, which is subtle, under the tests that exercise it today.

---

## 3. Tauri 2 specifics

### 3.1 IPC

- **Commands** are the request/response path. They can be async, use managed `State`, and return
  raw bytes efficiently through `tauri::ipc::Response::new(bytes)`
  (https://v2.tauri.app/develop/calling-rust/). Map each `EngineRequest` kind to a command, or
  use one `engine(req)` command that keeps the existing `{id, ok, data|error}` envelope.
- **Streaming.** The event system is "not designed for low latency or high throughput", payloads
  are JSON strings, and async listeners may process events out of order. `tauri::ipc::Channel` is
  "designed to be fast and deliver ordered data", and Tauri itself uses channels for download
  progress, child-process output and WebSocket messages
  (https://v2.tauri.app/develop/calling-frontend/).
  → `run` takes a `Channel<RunEvent>`, so SSE frames and run events arrive in order.
  `frames.ts`, the rate limiter, moves to the Rust side of the channel. Unsolicited pushes
  (`catalog`, `external-change`, `git-status`, `degraded`) go on one long-lived channel per window,
  not on events, because their order matters.
- "Evaluating JavaScript … is not suitable for sending large data" (same page). Never push bodies
  by `eval`.
- **ADR 002 changes shape.** The renderer has no direct port to a worker any more. Everything goes
  through the Tauri core process, which owns the engine (https://v2.tauri.app/concept/process-model/).
  That is acceptable because the core is now Rust and async. The "main not in the request path"
  property becomes "the IPC handler does no work; it forwards to the workspace's task".

### 3.2 One worker per workspace

The Electron app forks a `utilityProcess` per workspace (`main/hosts.ts`). Tauri has no equivalent.
It offers its core process, a WebView process (https://v2.tauri.app/concept/process-model/) and
**sidecars**: external binaries declared in `bundle.externalBin` and suffixed with the target triple
(https://v2.tauri.app/develop/sidecar/). Two options:

1. **One tokio task, or a set of tasks, per workspace in the core process.** This is the cheapest
   option, but a panic or runaway loop in one workspace, including the pm script engine, can take
   down the whole app. What `render-process-gone` and the `degraded` push give the user today has
   to be rebuilt around `catch_unwind` and task supervision.
2. **One sidecar process per workspace** (the `preman` engine binary run in a host mode, over
   stdin/stdout or a local socket). This keeps crash isolation and the reap-when-idle logic, and it
   gives the pm sandbox's JavaScript engine its own heap. It costs a framed IPC protocol that we
   write and own. ADR 001 already counted that as a cost.

The recommendation is (2) if the pm sandbox embeds a JS engine, and (1) otherwise. Decide this
together with the core migration.

### 3.3 Window, title bar, menus, dialogs, files

- **Custom title bar.** Use `data-tauri-drag-region` or `window.startDragging()`
  (https://v2.tauri.app/learn/window-customization/). The `-webkit-app-region` rules at
  `app.css:257,261` become that attribute.
- **Traffic lights.** `WebviewWindowBuilder::traffic_light_position` "Requires titleBarStyle:
  Overlay and decorations: true"
  (https://docs.rs/tauri/latest/x86_64-apple-darwin/tauri/webview/struct.WebviewWindowBuilder.html).
  The style variants are Visible, Transparent and Overlay
  (https://docs.rs/tauri-utils/latest/tauri_utils/enum.TitleBarStyle.html). `Window` has
  `set_title_bar_style` but **no runtime setter for the traffic-light position**
  (https://docs.rs/tauri/latest/x86_64-apple-darwin/tauri/window/struct.Window.html). The live
  move on density change needs about 60 lines of `objc2` against `NSWindow`'s standard window
  buttons, or the move is dropped.
- **Menus.** JS or Rust, handled with `on_menu_event`. On macOS every top-level entry must be a
  Submenu. macOS injects Writing Tools into an Edit menu built from predefined items. The docs also
  warn about JS menu leaks (https://v2.tauri.app/learn/window-menu/). Build the menu in Rust.
- **Dialogs.** The dialog plugin covers ask, confirm and message dialogs, the file open picker and
  the save dialog, with Rust builders (https://v2.tauri.app/plugin/dialog/). It replaces every
  `showOpenDialog`, `showSaveDialog` and `showMessageBox` site.
- **Files.** The fs plugin offers `watch` (debounced) and `watchImmediate`
  (https://v2.tauri.app/plugin/file-system/). The engine will use `notify` 9.0.0 directly
  (https://crates.io/crates/notify) and push `external-change` itself. The UI never watches.
- **Multi-window.** ADR 012's one-window model maps to one `WebviewWindow`. A second window later is
  a builder call, but app data in `store.ts` assumes a single window's bounds; the window-state
  plugin, `tauri-plugin-window-state` 2.5.0 (https://crates.io/crates/tauri-plugin-window-state),
  can replace the bounds persistence.
- **Preferences at first paint (ADR 022).** Electron's preload makes these available
  synchronously. With Tauri, either inject them into the HTML or a `window.__PREMAN_BOOT__` script
  before the wasm starts (`WebviewWindowBuilder::initialization_script`,
  https://docs.rs/tauri/latest/tauri/webview/struct.WebviewWindowBuilder.html), or accept one
  async round trip and hold the first paint. Use the initialization script. Otherwise the theme
  flashes, which is exactly what ADR 022 exists to prevent.

### 3.4 WebView differences

- WebView2 is Chromium and evergreen. macOS WKWebView updates with the OS, so its Safari version
  follows macOS. Linux uses webkit2gtk and depends on the distro: Ubuntu 22.04 and Debian 11 ship
  webkitgtk 2.36, about Safari 16.0 (https://v2.tauri.app/reference/webview-versions/).
- Tailwind v4 needs Chrome 111, Safari 16.4 and Firefox 128 (https://tailwindcss.com/docs/compatibility).
- Support for the features preman uses (MDN BCD, https://github.com/mdn/browser-compat-data):

  | Feature | Chrome | Safari |
  |---|---|---|
  | `@starting-style` | 117 | 17.5 |
  | `color-mix` | 111 | 16.2 |
  | `oklab` | 111 | 15.4 |
  | `@layer` | 99 | 15.4 |
  | `@property` | 85 | 16.4 |
  | `inert` | 102 | 15.5 |
  | `transition-behavior` | 117 | 17.4 |
  | `scrollbar-width` | 121 | 18.2 |
  | `scrollbar-color` | 121 | **26.2** |

**Consequences:**

1. **macOS floor.** `@starting-style` needs Safari 17.5. In practice the app requires macOS 14.5+
   (Sonoma), or every popover, menu and dialog loses its enter animation on older systems.
   `scrollbar-color` is ignored below Safari 26.2, so themed scrollbars only appear on macOS 26.
   Set `bundle.macOS.minimumSystemVersion` to match.
2. **Linux.** Ubuntu 22.04's webkitgtk (≈ Safari 16.0) is below Tailwind v4's floor. Support
   24.04+ only, or say plainly that Linux is degraded. ADR 032 already accepts a partial Linux
   watcher.
3. **Windows.** No CSS risk.
4. **Fonts and metrics differ by engine.** The Docker box's macOS-metric fonts
   (`test/app/docker/fonts.conf`) still matter, but the GIFs and screenshots will be WebKitGTK's
   rendering, not Chromium's.
5. Every `-webkit-` assumption made under Chromium has to be checked again in WKWebView: scrollbar
   pseudo-elements, `field-sizing` (Safari 26.2), and focus-ring behaviour on buttons (Safari does
   not focus buttons on click).

### 3.5 Bundles

- DMG options are under `bundle.macOS.dmg`: appPosition, applicationFolderPosition, windowSize and
  windowPosition (https://v2.tauri.app/distribute/dmg/).
- Ad-hoc signing is `"signingIdentity": "-"`. It does not avoid Privacy & Security approval, and
  notarization needs a Developer ID (https://v2.tauri.app/distribute/sign/macos/).
- Linux needs `libwebkit2gtk-4.1-dev`, and macOS needs Xcode
  (https://v2.tauri.app/start/prerequisites/).

`electron-builder.yml` is replaced by `tauri.conf.json` `bundle`. `release.yml` changes from
`electron-builder` to `tauri build`, and its version comes from the tag (ADR 030), written into
`tauri.conf.json` at build time.

### 3.6 Updater vs ADR 054

What the official plugin does (https://v2.tauri.app/plugin/updater/):

- A signature is required and "cannot be disabled". The pubkey lives in `tauri.conf.json` or is set
  at runtime with `Builder::pubkey`.
- `bundle.createUpdaterArtifacts: true` produces `app.tar.gz` and a `.sig` on macOS.
- Endpoints can be templated or a static GitHub `latest.json`. TLS is enforced in production.
- It needs Rust ≥ 1.90 and `tauri-plugin-updater` 2.14.1 (https://crates.io/crates/tauri-plugin-updater).

How its macOS install works
(https://github.com/tauri-apps/plugins-workspace/blob/v2/plugins/updater/src/updater.rs):

- It verifies with `minisign_verify`, not Apple code signing. There is no `SecStaticCode` check, so
  **ad-hoc signed apps can update**. The reason ADR 054 rejected Squirrel does not apply.
- It extracts into a temp dir on the app's volume: the system temp if that is on the same volume,
  otherwise next to the app, otherwise `TempDirNotOnSameMountPoint`.
- It swaps atomically with `renamex_np(RENAME_SWAP)` and falls back to two renames with a restore.
- **On `PermissionDenied` it escalates through AppleScript `do shell script … with administrator
  privileges`.**

Where it conflicts with ADR 054:

| ADR 054 | Tauri updater |
|---|---|
| Refuses root-owned bundles and points to the DMG; never asks for an admin password | Asks for an admin password through osascript |
| Never stages in `$TMPDIR`; macOS 26 app-bound data protection gives EPERM (Sparkle #2880) | Prefers the system temp when it is on the same volume |
| Ed25519 signature over a manifest that chains the payload SHA-256 | minisign `.sig` per payload; `latest.json` is not itself signed (TLS only) |
| Four eligibility guards: not packaged, translocated or `/Volumes`, parent not writable, wrong arch | No equivalent guards documented; run them before calling `check()` |
| Never installs by itself; check, download and restart are separate presses | Split is possible (`check`, then `download`, then `install`, then `relaunch`) |

**Option A** is to keep our own updater, ported from `updater.ts`, `manifest.ts` and `swap.ts`,
about 900 lines of Rust with `ed25519-dalek`, `sha2` and `reqwest`. The detached `/bin/sh` swap
script survives as is. Its behaviour stays identical, including the refusals.

**Option B** is to adopt the plugin and run the four guards plus a root-owner refusal before
`install()`. B still gives up the manifest signature and the staging-location rule. Choose A unless
the user accepts both of those changes, because ADR 054 records them as deliberate.

---

## 4. Testing

### 4.1 Driving the built app

- The Tauri docs recommend WebdriverIO's `@wdio/tauri-service`, which works on Windows, Linux **and
  macOS**. By default it runs an embedded WebDriver server inside the app through
  `tauri-plugin-wdio` ("this is how macOS is supported"). It also provides `browser.tauri.execute()`,
  IPC command mocking, frontend and backend log capture, and multiremote
  (https://v2.tauri.app/develop/tests/webdriver/). `tauri-plugin-wdio` is at 1.5.1
  (https://crates.io/crates/tauri-plugin-wdio).
- `tauri-driver` is Windows and Linux only: "macOS has no WKWebView driver tool available". The
  CrabNebula fork covers every platform but needs a paid API key on macOS (same page).
- Renderer-only tests can use `mockIPC` from `@tauri-apps/api/mocks` with Vitest and jsdom
  (https://v2.tauri.app/develop/tests/mocking/). For a wasm UI, better options are
  `wasm-bindgen-test` in a headless browser, or Playwright against the `dx serve` or `trunk serve`
  dev server with the Tauri globals stubbed.

### 4.2 Replacement plan

1. **`test/app/harness.ts`** becomes a WebdriverIO harness. Gate `tauri-plugin-wdio` behind a cargo
   feature (`e2e`) so release builds do not carry an automation server. Keep the throwaway profile
   (point the app data directory at a temp dir through an env var) and the pinned 1200×800
   content. Smoke and islands port as tests that use selectors.
2. **Docker on Linux.** Keep Xvfb, openbox and the fonts. The webview becomes WebKitGTK, so use an
   image with webkitgtk 4.1 ≥ 2.44 (Ubuntu 24.04).
3. **Playwright against the dev server, in Chromium, with IPC stubbed.** Use it for fast layout and
   interaction tests. It tests Chromium, not the shipped WKWebView, so it cannot replace (1).
4. **`perf.app.test.ts`.** The in-page probe uses `requestAnimationFrame` and `performance.now()`,
   so it ports unchanged through WebDriver `execute`. The Long Tasks API and Long Animation Frames
   are **not available in Safari**, and Event Timing only arrived in Safari 26.2
   (https://github.com/mdn/browser-compat-data). The current design already avoids them. The
   main-process probe (`app.evaluate`) is replaced by a `phases`-style Tauri command, so the core
   reports its own phases (ADR 027). The idle RSS budget must now sum the Tauri process, the
   WebContent process (WKWebView runs out of process) and the workspace workers. Measure all three
   numbers again before keeping 450 MB. The start budget changes meaning, because wasm
   instantiation replaces JS parse. Re-baseline every number and record the new values in
   `docs/performance.md` with a new ADR that supersedes 016/017 where needed.
5. **README GIFs.** `recorder.ts` relies on the CDP screencast, which is Chromium only. On macOS,
   record the window with `screencapture -v` or ScreenCaptureKit. On Linux, use ffmpeg `x11grab` on
   the Xvfb display, still driven by `scenes.ts` and `timeline.ts`. `pace.ts` keeps working.

---

## 5. Recommendation

- **Framework:** Dioxus 0.7 web renderer, compiled to wasm, served as static files by Tauri 2.12.
  Use the DioxusLabs components primitives as a git dependency pinned to the `v0.7` branch, and move
  to 0.8 when it is released. Keep **Tailwind v4 and `app.css`**, and keep the 43 themes as data.
  `apply.ts` becomes a Rust function that writes the same custom properties through `web-sys`, and
  the theme generator emits a `.rs` table instead of `.ts`. Write our own virtualizer, resizable
  panels and drag-reorder against the density tokens. Keep animations in CSS, and use
  `dioxus-motion` only for the three places that use `motion` today. Move Zustand stores to Dioxus
  signals, one per subscription as today.
- **Editor:** keep CodeMirror 6 as a bundled TypeScript island with an imperative wasm-bindgen API.
  Port FindBar, TokenBox and TokenOverlay to Rust. Write an ADR that names the island as the one
  sanctioned exception.
- **Shell:** one `WebviewWindow` with `TitleBarStyle::Overlay`, menus and dialogs in Rust, ordered
  `Channel`s for run events and pushes, and preferences injected through `initialization_script`.
  Keep the ADR 054 updater (option A).
- **Order of work:**
  1. `protocol.ts` → shared `serde` crate.
  2. Model modules → pure Rust with tests ported 1:1.
  3. Appearance (tokens, themes, `apply`).
  4. UI kit (primitives wrappers, virtualizer, panels).
  5. Panes, smallest first; RequestEditor, App and Settings last.
  6. Updater and tests.

### Why not Leptos

It is the only Rust framework with a Tauri page, but its one Radix port is archived and lacks
select, dialog, context-menu, dropdown, popover, tabs and tooltip. We would write all seven plus
their focus and keyboard handling, about 3k lines of accessibility code, with nobody upstream to
share it.

---

## 6. Semantic traps

1. **One IPC hop becomes two.** wasm → JS `invoke` → Rust core → workspace worker. The current
   renderer talks to its host directly over a MessagePort. Watch the 8 ms keystroke budget if every
   keystroke calls `mutate`. Batch on blur, as `onCommit` already does.
2. **Ordering.** Events can arrive out of order; Channels cannot
   (https://v2.tauri.app/develop/calling-frontend/). Any push the UI folds into state must use a
   channel.
3. **Bytes.** Body windows must stay bytes end to end. Return `ipc::Response` (raw), not JSON
   strings, or a 64 KiB window doubles and UTF-8 boundaries break. `BODY_WINDOW_BYTES` cuts on byte
   offsets, and the UI must decode with a streaming `TextDecoder`, not per window.
4. **String offsets.** JS strings are UTF-16 and Rust strings are UTF-8. CodeMirror positions,
   find-match offsets from the engine (`BodyMatch`) and the template mask all count UTF-16 units
   today. Either the engine converts, or the island converts. Pick one and test it with non-ASCII.
5. **Preferences at first paint (ADR 022).** wasm start is async, so without an initialization
   script the default theme flashes.
6. **WKWebView focus and keys.** Buttons do not take focus on click, Cmd shortcuts reach the menu
   before the page, and `beforeinput` and IME behave differently. The editor keymap and the Send key
   must be checked again on macOS. Predefined Edit menu items take Cmd+C/V/X/A/Z first
   (https://v2.tauri.app/learn/window-menu/).
7. **Traffic lights.** Their position cannot be changed at runtime through the Tauri API (§3.3).
8. **Updater escalation.** If the plugin is adopted, it silently asks for an admin password, which
   ADR 054 forbids (§3.6).
9. **Crash isolation.** Without per-workspace processes, one bad script freezes every workspace (§3.2).
10. **Tailwind scanning.** Tailwind reads `.rs` files as plain text, so class names built with
    `format!` are invisible to it and get purged
    (https://tailwindcss.com/docs/detecting-classes-in-source-files). The `cn` helper must only join
    whole literal class strings, and the `@source` paths must include the Rust UI crate.
11. **CSS floors.** macOS < 14.5 and Ubuntu 22.04 render the app without enter animations or with
    broken colours (§3.4).
12. **Test harness meaning.** WebDriver timings include the WebDriver round trip. The perf probes
    must measure inside the page and only report through WebDriver, as they do now.

---

## 7. Estimate

| Part | Today (TS) | Rust to write | Kept TS |
|---|---|---|---|
| Panes + App + actions | ~13.5k | 15–18k (RSX is wordier than JSX for props and closures) | — |
| Stores + model | ~4.5k | 4.5–5.5k | — |
| UI kit (wrappers over primitives, virtualizer, panels, dnd, menus, FindBar, TokenBox/Overlay, banner, icons) | ~3.5k | 4–5k | — |
| Editor island + bindings | ~1.9k | ~0.3k bindings | ~1.6k |
| Appearance (apply, tokens, density, fonts, islands, contrast) + generator output | ~1k + 44 generated | ~1.2k + generated table | — |
| Tauri glue (commands, channels, `__TAURI__` externs) | preload ~0.95k | ~1k | — |
| Shell (window, menu, dialogs, app store, diagnostics, logstream, workspace workers) | ~2.4k | 2.5–3k | — |
| Updater (option A) | ~0.8k | ~0.9k | — |
| E2E + perf + media harness | ~2.2k | — | ~2.5k (WebdriverIO stays TS/JS) |
| **Total** | ~31k | **≈ 29–35k Rust** | **≈ 4k TS** |

This excludes the engine and pm sandbox migration, and the unit tests ported alongside the model.
The current renderer tests under `test/renderer/` would roughly double the Rust line count if all
of them are ported.

---

## 8. Open decisions for the user

1. **Framework.** Dioxus 0.7 (recommended: primitives exist, git dependency, no Tauri doc page) or
   Leptos 0.8 (Tauri doc page, but we write seven accessible primitives).
2. **Editor exception.** Accept CodeMirror 6 as a TypeScript island (recommended), or require a
   Rust editor, which does not exist and would be a project of its own.
3. **Workspace isolation.** Tokio tasks in one process, or one sidecar process per workspace
   (recommended if the pm sandbox embeds a JS engine).
4. **Updater.** Keep ADR 054's own updater ported to Rust (recommended), or adopt
   `tauri-plugin-updater` and accept the osascript escalation, `$TMPDIR` staging and the unsigned
   `latest.json`.
5. **Platform floors.** Minimum macOS (14.5 for `@starting-style`) and whether Linux targets Ubuntu
   24.04+ only. Windows has not been a target so far; say whether it becomes one.
6. **Traffic lights.** Keep the live move on density change (about 60 lines of `objc2`) or fix the
   position at window creation.
7. **E2E driver.** WebdriverIO with `tauri-plugin-wdio`, behind a cargo feature (recommended), or
   the paid CrabNebula driver.
8. **Perf budgets.** Re-baseline and write a superseding ADR, or treat the current numbers as hard
   targets the Rust UI must meet before it ships.
9. **README GIFs.** Accept a WebKit-rendered look, and the capture tool change, in the README media.
10. **ADR 001.** Who writes the superseding ADR, and whether it covers the UI and the core together.
