# Handoff: Phase C foundation (Tauri 2 + Dioxus 0.7 shell, appearance)

Branch `rust/desktop-foundation`, started from `rust-migration` at 7aa46ba. Nothing under
`packages/` was changed; the Electron app still builds and runs as before.

## Done

| Step | Where | State |
| --- | --- | --- |
| 1. Tauri 2 shell, Dioxus 0.7 UI | `rust/desktop/app`, `rust/desktop/ui` | builds and runs on macOS arm64, debug and release `.app`/`.dmg` |
| 2. Appearance + theme generator | `rust/desktop/appearance` | all 43 themes match the TypeScript token for token, test-enforced |
| 3. CodeMirror 6 island (ADR-015) | `rust/desktop/web`, `ui/src/editor.rs` | JSON editor with the existing editorTheme, highlight style, keymap and `{{token}}` language |
| 4. WebdriverIO + Tauri service smoke | `rust/desktop/e2e` | 3 passing, gated behind `PREMAN_TAURI_APP=1` |

### Workspace `rust/desktop/`

- `appearance/` (`preman-appearance`, lib `appearance`): `color`, `oklab`, `theme`, `density`,
  `fonts`, `islands`, `apply` (CSS declarations in `applyPreferences` order, 80 of them),
  `preferences` (Electron's `state.json` shape, feature `serde`), `themes/` (hand-written
  `preman_dark.rs` + generated `generated.rs`), `generate` + `audit` + `palettes` (feature
  `generator`, default). Bin `generate-themes` reads `packages/desktop/scripts/palettes/*.json`;
  `--check` fails when `generated.rs` is stale. `libm` keeps pow/cbrt/atan2/sin/cos bit-identical
  to V8 (fdlibm), and `oklab::js_hypot` copies V8's hypot.
- `ui/` (`preman-ui`, wasm32 only): Dioxus web renderer. `shell.rs` (layout skeleton: title bar,
  sidebar, tab strip, request editor, response pane, status bar), `settings.rs` (theme, density,
  window style, editor font size, mono/sans font with availability check), `style.rs` (writes
  declarations onto `documentElement.style`), `bridge.rs` (~100 lines of own `wasm_bindgen` externs
  over `window.__TAURI__`, boot read from `window.__PREMAN_BOOT__`), `editor.rs` (typed island
  bridge: `EditorCommand` / `EditorEvent` serde enums, `CodeEditor` component).
- `web/`: Vite build of the island (`island/main.ts`, `island/protocol.ts`) to
  `ui/public/editor.js` (IIFE, global `PremanEditor`) plus `shell.css`, which imports
  `packages/desktop/src/renderer/app.css` unchanged and adds `@source "../ui/src"` so Tailwind
  sees the class literals in the `.rs` files. Bare `@codemirror/*`/`@lezer/*` imports resolve from
  `packages/desktop/node_modules`; nothing new is installed at the root.
- `app/` (`preman-desktop`, bin `preman`): `window.rs` (hidden-inset title bar via
  `TitleBarStyle::Overlay`, traffic lights at `(12, round((bar-12)/2))`, 1440x900, min 900x560,
  background = `window_background(theme, style)`, boot script that applies every declaration before
  first paint), `menu.rs` (Electron's menu skeleton; unimplemented items disabled), `store.rs`
  (`state.json` `{"preferences": ...}`, unknown keys kept, write-then-rename;
  `PREMAN_PROFILE_DIR` overrides the profile dir), `main.rs` (commands `save_preferences`,
  `page_ready`, `page_error`; window shown on `page_ready`, 3 s fallback). Feature `e2e` adds
  `tauri-plugin-wdio` + `tauri-plugin-wdio-webdriver`, their capability, the bundled
  `@wdio/tauri-plugin` frontend script and a pinned 1200x800 content size.
- `e2e/`: own npm package (webdriverio 9.33.1, `@wdio/tauri-service` 1.5.1), `wdio.conf.ts`,
  `specs/shell.e2e.ts`, `vite.plugin.config.ts`.
- `scripts/build.sh web|app|bundle|e2e|test`: runs the steps in their only working order
  (Vite -> dx -> cargo/tauri).

## Commands

All Rust commands need `PATH=$HOME/.cargo/bin:$PATH`. `dx` 0.7.10 is installed in `~/.cargo/bin`
and must match the `dioxus` crate (0.7.11 refuses it), and it must run from `rust/desktop` with
`-p preman-ui`.

```sh
bun run tauri:run        # build web + debug app, launch it
bun run tauri:package    # release .app + .dmg into rust/desktop/target/release/bundle/
bun run tauri:test       # e2e build + WebdriverIO smoke (PREMAN_TAURI_APP=1)

cd rust/desktop
cargo test -p preman-appearance                    # 24 unit + 4 parity tests
cargo run -p preman-appearance --bin generate-themes -- --check
cargo test -p preman-desktop                       # needs scripts/build.sh web first
cargo test -p preman-ui                            # host-side message shape test
cargo clippy --all-targets -p preman-appearance -p preman-desktop --features preman-desktop/e2e -- -D warnings
cargo clippy -p preman-ui --target wasm32-unknown-unknown -- -D warnings
cargo fmt --check
```

## Measured (macOS 27, arm64, M-series)

- Bundle: `preman.app` 6.50 MiB, `preman_0.1.0_aarch64.dmg` 4.55 MiB, release binary 5.41 MiB
  (assets embedded, brotli). Web assets: wasm 824 KiB (294 KiB gzip), Dioxus glue 52 KiB,
  `editor.js` 378 KiB (123 KiB gzip), `shell.css` 16 KiB.
- Startup, process start to Dioxus first render (window shown on `page_ready`), release `.app`,
  fresh profile: 1490 ms cold, then 338 / 326 / 425 / 405 / 500 / 597 ms (median warm ~405 ms).
- Memory after 6 s idle: app process 96 MiB RSS; WebKit WebContent ~66 MiB, GPU ~29 MiB,
  Networking ~12 MiB (attributed by process name, other WebKit clients may be counted).
- `bun run tauri:test`: 3 passing, 17.8 s wall including incremental build; the wdio run alone
  ~9.5 s.
- Generator: "42 palettes converted, 0 with violations, 1.04 minimum ladder step, 6 method colours
  each"; 0 token mismatches against the TypeScript files; frame colours for all 43 match
  `islands.ts` run under node.

Screenshots: `shell-preman-dark-islands-default.png`, `shell-solarized-light-classic-compact.png`
(editor font 14), `shell-tokyonight-dark-islands-comfortable.png` (mono font Menlo).

## Found on the way

- Dioxus with `default-features = false` needs the `mounted` feature, or `onmounted` never fires
  (the island silently never mounted).
- `serde_wasm_bindgen` turns `None` into `undefined`; `bridge::to_js` uses the JSON-compatible
  serializer so the island sees `null`.
- `dx` keeps stale hashed assets in its output, and Tauri embeds the whole `frontendDist`: the first
  bundle carried four wasm copies (7.30 MiB). `build.sh web` clears the dx output first.
- `@wdio/tauri-service` calls `plugin:wdio|get_window_states` before every command through the
  frontend plugin; without `@wdio/tauri-plugin` in the page each command waits 5 s. It is bundled to
  an IIFE and injected as an initialization script only in `e2e` builds.
- The embedded WebDriver's `selectByAttribute` clicks an `<option>` without selecting it
  (WKWebView's native popup). The spec sets the value and dispatches `change` instead.
- `PREMAN_SKIP_PERF=1 bun run test` has 2 failures in `test/events.test.ts`
  (`givenGrpcCallRejected_whenRun_then…`); they reproduce with this branch's changes stashed, so
  they predate this work.

## Deviations from the TypeScript

- `parse_color` rejects non-hex characters; `parseInt` would yield `NaN` or a prefix.
- `sanitise_family` trims with Rust's Unicode whitespace set, not JS `trim`'s (differs only for
  exotic code points).
- Live traffic-light moves on a density change are not done: Tauri has no runtime setter (Electron
  calls `setWindowButtonPosition`). The position is right at launch for the saved density; a change
  takes effect on next launch. ~60 lines of `objc2` would fix it, which needs `unsafe` (workspace
  forbids it).

## Next

1. Live traffic-light position (objc2, scoped `unsafe` in `app` only) or accept on-restart.
2. `cargo test`/clippy for `app` need `frontendDist` to exist; CI needs `build.sh web` (and so
   `dx` + Node) before any app check. Wire into `ci.yml` when Phase C lands.
3. ESLint/Prettier/tsc ignore `rust/**`, so `web/island/*.ts` and `e2e/*.ts` are only checked by
   `e2e`'s own `tsc`. Decide whether to lint them.
4. Engine process (ADR-016), IPC protocol, stores and panes were out of scope.

## Risks

- `dx` CLI version must track the `dioxus` crate exactly; pin it in CI.
- `@wdio/tauri-service` 1.x pins webdriverio 9; the root would otherwise pick 10.
- WebKit `<select>` automation is unreliable; prefer custom menus or `execute`-driven picks.
