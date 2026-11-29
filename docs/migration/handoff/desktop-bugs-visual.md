# Desktop: three visual bugs (status text, find bar, checkbox)

Branch `rust/desktop-bugs-visual`, based on `rust-migration` at 00170fb. In all three bugs the
Electron renderer is the reference. Screenshots are 2x crops from 1200x800 windows, default density,
the `http-ws` fixture.

## 1. Theme text in the status bar

**Symptom.** The right of the status bar read `Catppuccin · dark · default`, next to the console
toggle.

**Root cause.** `StatusBar` in `ui/src/shell.rs` rendered `span#status-theme` (theme · variant ·
density). Electron's `StatusBar` (`App.tsx`) shows no such text. The span was added as a debugging
aid, and `shell.e2e.ts` asserted it, which kept it in place.

**Fix.** Removed the span and the preference reads it needed. `shell.e2e.ts` now asserts that
`#status-theme` does not exist. Theme changes are still checked the way a user sees them: the
canvas colour and `color-scheme` assertions next to it stay as they were.

| Electron | Tauri before | Tauri after |
| --- | --- | --- |
| ![](bugs-visual-status-electron.png) | ![](bugs-visual-status-tauri-before.png) | ![](bugs-visual-status-tauri-after.png) |

## 2. Find / replace panel layout

**Symptom.** In Tauri the Replace input started at the panel's left edge, under the chevron
instead of under the Find input, and the match counter had no reserved width. Other utilities
from the same components were missing too (see below).

**Root cause.** The island (`web/island/main.ts`) bundles Electron's React modules from
`packages/desktop/src/renderer/ui` (`FindBar.tsx`, `findPanel.ts`, `Controls.tsx`,
`TokenOverlay.tsx`, `icons.ts`, …). Tailwind only generates classes it finds in its sources. Vite's
root is `web/`, and `web/shell.css` only listed `@source "../ui/src"` and `@source "./island"`, so
Tailwind never scanned `renderer/ui`. Any class that appeared only in those files was missing from
`shell.css`. Two of them affect the find bar's layout: `pl-[calc(var(--spacing-control)+2px)]`, which
indents the Replace row under the Find field, and `min-w-14`, the counter's width. The audit found
more classes used only there: `-inset-y-1`, `-outline-offset-2`,
`[transition-duration:var(--duration-tooltip)]`, `bg-accent/40`, `bg-glyph`, `bottom-0`,
`data-placeholder:text-ink-faint`, `h-9`, `invert`, `italic`, `max-h-[var(--radix-select-content-available-height)]`,
`max-w-72`, `min-w-[var(--radix-select-trigger-width)]`, `rounded-tooltip`, `shadow`, `z-tooltip`,
and others (used by tooltips, the Radix select and the token overlay).

**Fix.** `web/shell.css` adds `@source "../../../packages/desktop/src/renderer/ui"`, with a comment
saying why. Every find bar in the app is the same island `FindBar`: the request body, the scripts,
and the response `BodyViewer`. All of them are fixed. Measured after the fix, the Tauri bar matches
Electron: the Find and Replace inputs share a left edge, both are 30px tall, Find has 32px lead
padding (the icon sits inside the field), Replace has 8px, and the counter has a 56px minimum width.

| Electron | Tauri before | Tauri after |
| --- | --- | --- |
| ![](bugs-visual-find-electron.png) | ![](bugs-visual-find-tauri-before.png) | ![](bugs-visual-find-tauri-after.png) |

## 3. Checkboxes

**Symptom.** The include checkbox in the key-value grid was drawn as WebKit's native control:
grey, rounded and glossy, unlike Chromium's flat 12px accent box.

**Root cause.** All three checkboxes use the same classes as Electron, `size-3 accent-accent`:
`key_value_grid.rs` (include), `runner_pane.rs` (`#runner-bail`) and `update.rs`
(`#update-auto-check`). Chromium draws these as a flat box in the accent colour. WebKit applies
the 12px size but ignores `accent-color` and keeps its native look.

**Fix.** One `@layer base` rule set in `web/shell.css` (Tauri-only, so Electron is unchanged)
redraws every `input[type=checkbox]` with tokens to match Chromium:

- `appearance: none`, a 1px `ink-dim` border, a 2px corner, and a `control` fill
- hover: the border turns `ink`
- checked: `accent` border and fill, plus a clip-path tick in `canvas` (the ink a primary button
  uses on the accent)
- disabled: `line-strong`
- keyboard focus: `app.css`'s `:focus-visible` ring, which still draws on an `appearance: none`
  input

No Rust file changed for this bug, so every current checkbox and any future one is covered.

Measured in Electron (dark): 12x12, checked fill ≈ accent, tick `#3b3b3b`, unchecked fill
`#3b3b3b` with a `#acacac` border. Chromium's unchecked colours are neutral greys that don't follow
the theme. The closest tokens are `control` for the fill (Chromium uses white in light themes) and
`ink-dim` for the border (≈ `#acacac` in dark).

| | Electron | Tauri before | Tauri after |
| --- | --- | --- | --- |
| checked | ![](bugs-visual-checkbox-electron.png) | ![](bugs-visual-checkbox-tauri-before.png) | ![](bugs-visual-checkbox-tauri-after.png) |
| unchecked | ![](bugs-visual-checkbox-unchecked-electron.png) | | ![](bugs-visual-checkbox-unchecked-tauri-after.png) |
| focus | ![](bugs-visual-checkbox-focus-electron.png) | | |

## Tests

- `e2e/specs/visual.e2e.ts` (new) has four tests. All of them failed on the code before the fix
  and pass after it:
  - no `#status-theme`
  - the body find bar with replace open: no unstyled class, Replace left edge equals Find left
    edge, 30px heights, 32px and 8px paddings, 56px counter
  - the include checkbox: 12x12, `appearance: none`, accent fill, canvas tick; unchecked it is
    `control` with an `ink-dim` border
  - the Settings › Diagnostics auto-check box: 12x12, `appearance: none`

  If `PREMAN_SCREENSHOT_DIR` is set, the spec saves screenshots and element rects there. That is
  how the Tauri images above were made.
- `e2e/support.ts` gains `unstyledClasses(selector)`. It lists every class under an element that no
  CSS rule mentions (CodeMirror's `cm-*`/`ͼ*` are skipped). A component imported from the Electron
  renderer that Tailwind never scanned therefore fails a test.
- `e2e/specs/response.e2e.ts` runs the same check on the response `BodyViewer` find bar.
- `e2e/specs/shell.e2e.ts` asserts that `#status-theme` is absent.

WebKit driver note: wdio's `scrollIntoView` timed out in the Settings pane. The spec scrolls with
`browser.execute(q => document.querySelector(q)?.scrollIntoView(), …)` instead.

## Checks

- `cargo fmt --check`, plus clippy `-D warnings` on the workspace (`--all-targets`), on
  `-p preman-desktop --features e2e`, and on `-p preman-ui --target wasm32-unknown-unknown`: clean
- `cargo test --workspace` (rust/desktop): green
- `bun run typecheck`, `lint`, `format:check`: clean. `npx tsc --noEmit -p .` in `rust/desktop/e2e`:
  clean
- `bun run tauri:test`: green. Packaged run: 12/12 spec files pass, including `visual.e2e.ts`.
  Live run: 8/8 spec files pass. No reruns were needed.

## Decisions

No ADR is needed. The checkbox rule is the only judgement call: using `control`/`ink-dim` for
Chromium's theme-neutral greys. It lives in a commented CSS block and is easy to revisit.
