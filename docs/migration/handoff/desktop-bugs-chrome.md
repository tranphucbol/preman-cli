# Desktop bugs: window chrome, env picker, tab motion, menu anchoring

Branch `rust/desktop-bugs-chrome`, from `46d3260`. The user found four bugs by running the Tauri app
(`rust/desktop`) next to the Electron app (`packages/desktop`). Electron is the reference.
Each bug below gives the symptom, root cause, fix, tests and remaining differences. Proposed ADRs
start at 059. All screenshots are 1200x800 @2x, theme preman Dark, `default` density, `http-ws`
sample with Login open.

## 1. The window does not drag from its header

**Symptom.** Pressing and holding the title bar does not move the window.

**Electron.** Only `TitleBar` (`App.tsx`) is a `drag-region` (`-webkit-app-region: drag`). The
workspace-picker wrapper and the right group (update chip, settings) are `no-drag`. Nothing else is
draggable: the tab strip and sidebar header are not. A double click is AppKit's own title-bar
gesture, so it follows *System Settings › Desktop & Dock › Double-click a window's title bar*
(`AppleActionOnDoubleClick`: Zoom/Fill, Minimize, or Do Nothing).

**Root cause.** The header was marked `data-tauri-drag-region`. Tauri's injected `drag.js` handles
that marker by invoking `plugin:window|start_dragging`, and on macOS a double click by invoking
`plugin:window|internal_toggle_maximize`. But `app/capabilities/default.json` grants only
`core:event:allow-listen/unlisten`, so the ACL refuses both calls and nothing happens. Granting
`core:window:allow-start-dragging` would also have been wrong: `internal_toggle_maximize` always
maximizes and ignores the macOS double-click setting.

**Fix.** The page handles the gestures and asks the shell, so the window plugin is not used
(ADR-059 proposed):
- `ui/src/shell.rs` `TitleBar`: no more `data-tauri-drag-region`, which leaves `drag.js` with
  nothing to do. `onmousedown` handles a primary press (`drag_press`): if it is not inside
  `.no-drag`, `detail == 1` sends `bridge::control_window("drag")`. `detail == 2` records the
  position, and a `mouseup` with `detail == 2` at the same position sends
  `"title-bar-double-click"`, as AppKit does.
- `app/src/main.rs` `control_window`: `"drag"` calls `window.start_dragging()`, and
  `"title-bar-double-click"` calls `window::title_bar_double_click`. App commands do not go
  through the plugin ACL.
- `app/src/window.rs`: `double_click_action(Option<&str>)` maps the setting: `Minimize` minimizes,
  `None` does nothing, and anything else (including no setting) zooms. On macOS the value is read
  with `NSUserDefaults` (`AppleActionOnDoubleClick`). `traffic_lights::perform` calls
  `performZoom:`/`performMiniaturize:` on the main thread, which keeps the unsafe code in the one
  module ADR-029 allows. Other platforms toggle maximize.
- `objc2-foundation` features gain `NSString` and `NSUserDefaults`. `web-sys` gains `MouseEvent`
  and `UiEvent`.

**Tests.**
- `e2e/specs/chrome.e2e.ts` › "the title bar" has 5 specs: no drag-region marker is left; a press
  on the bar or its spacer asks for `drag`; presses on the picker, its label and settings ask for
  nothing; a double click released where it was pressed asks for `title-bar-double-click`, and one
  that moved or landed on a control does not; a real zoom and back is checked through `e2e_bounds`
  (darwin only, skipped when the setting is Minimize or None).
- The specs record what was asked through the e2e-only commands `e2e_record_gestures` and
  `e2e_gestures` (`E2eGestures` in `main.rs`), because the page cannot wrap `invoke`:
  `__TAURI_INTERNALS__.invoke` is non-writable and `__TAURI__.core` is a module namespace.
- Cargo: `window::tests::given_the_double_click_setting_when_mapped_then_only_minimize_and_none_are_not_a_zoom`.
- Before the fix, 4 of the 5 title-bar specs failed. The "control stays put" spec passed, as a guard
  would.

**Remaining.** The drag starts over IPC, so it is asynchronous. AppKit still treats it as the
current mouse-down drag, but there is one IPC hop more than Electron's synchronous app-region. The
real drag was checked by hand. The specs check the request, not the window moving under a
synthetic press, because WebDriver's synthetic events never reach the native drag.

## 2. The environment list is not Electron's

**Symptom.** The `QC ⌄` picker opened the macOS native menu (an NSMenu over the trigger), not
Electron's Radix list.

**Root cause.** `controls::Select` was a native `<select>` styled as Radix's trigger (ADR-019).
Its list is drawn by the OS, so the layout, tick, separator, command rows with `+`, width,
position, keyboard and motion could not match.

**Fix.** New `ui/src/select.rs`, re-exported from `controls.rs` (ADR-060 proposed; it supersedes
ADR-019's native select). Every `Select` in the app now uses it: the env picker, method, body type,
auth type, the dialog destinations and settings.
- Trigger: `button role=combobox` with Electron's `SELECT_TRIGGER_CLASS`, tier, mono and
  `w-full`/`w-fit`, plus a `value` attribute so `toHaveValue` specs still work. It also has
  `aria-expanded`, `aria-controls` and `data-state`. It opens on a primary pointerdown, or on
  Enter, Space or the arrow keys. Typeahead on the closed trigger picks the match, as Radix does.
- List: Radix popper, `side=bottom sideOffset=4 align=start`, collision padding 10, flip and
  shift. Its min-width is the trigger width (`w-max`). Max-height is the available height. It uses
  `surface-enter` (scale 0.97 and fade, 150ms, origin from `transform-origin`), the
  `SELECT_CONTENT_CLASS` look, and `role=listbox`.
- Rows use `SELECT_ITEM_CLASS` (gap-4, `data-highlighted:bg-hover`) with the tick
  (`ml-auto text-accent` check) on the selected row. `Choice::command` rows use the
  `SelectCommand` look (gap-2, leading icon). The separator is `-mx-1 my-1 h-px bg-line`.
- Keyboard follows Radix: the highlight starts on the selected row; ArrowUp and ArrowDown do not
  wrap and skip disabled rows; Home and End work; typeahead resets after 1000ms, and a space while
  typing is part of the search; Enter and Space pick; Escape closes; Tab is swallowed. Focus goes
  back to the trigger. `on_change` fires only when the value changes.
- `EnvironmentPicker` builds Electron's rows: the placeholder only while nothing is chosen, then
  `No environment`, the environments (`· personal`), a separator, `+ New environment…` and
  `+ New personal environment…`.
- A panic fixed on the way: the list's keydown held a `highlighted.peek()` borrow across
  `on_pick` (a match scrutinee temporary), which aborted the wasm with `AlreadyBorrowed`. It now
  copies the value first.

**Tests.**
- `e2e/specs/chrome.e2e.ts` › "the environment picker" has 4 specs: the list hangs 4px under the
  trigger, is at least as wide as it, and stays 10px inside the window; it has Electron's
  rows, tick, `aria-selected`, command icons and separator; keys move without wrapping, End and
  Home work, Enter picks and focus returns, and typeahead `q` + Space + Enter picks QC; Escape
  closes and focuses the trigger.
- `e2e/support.ts` `pick()` now drives the custom list, which the editor, motion and live specs
  use.
- Cargo: `select::tests` (stepping, typeahead match, typeahead reset).
- All 4 failed before the fix.

**Screenshots.** `electron-env-picker-open.png` and `tauri-env-picker-open.png` (after). There is
no "before" picture: WebDriver cannot capture the native NSMenu, which is drawn outside the page.

**Remaining.** The list does not close on window blur or resize, which Radix's does. Clicking
outside dismisses it and refocuses the trigger; Radix only refocuses when dismissed with the
keyboard. The list re-places itself when it resizes, but not when an ancestor scrolls.

## 3. No motion when the request tab changes

**Symptom.** Switching request tabs in the tab strip shows no motion. Electron shows some.

**Electron.** `TabStrip.tsx` itself does not animate. `RequestEditor` and `ResponsePane` are not
keyed by document, so one editor shows every tab:
- the section tabs' `useTabUnderline()` `layoutId` underline slides from the old request's section
  to the new one's (150ms, `--ease-out`). The body view switch and the group editor sections do the
  same.
- the response pane's tab (`useState`) carries across request tabs.

**Root cause.** `shell.rs` renders `Exchange { key: node_id }`, which remounts the editor for each
request. The new tablist mounts without the tab it left, so `slide_underline` never moves. The
response tab state is new each time and goes back to Body.

**Fix.**
- `motion.rs`: underline groups (`GROUPS` thread-local). When a `TabTrigger` with a `group` is
  dropped while active, it records when its tablist left (`underline_left`). When the next
  underline mounts in the same group within `SWAP_WINDOW_MS` (250ms), it slides from the
  remembered offset and width relative to its tablist. It does not slide if the movement is under
  0.5px, the first time a group shows an underline, or under reduced motion (ADR-053/057 style).
  Groups: `request-sections`, `group-sections`, `body-view` and `response-sections`.
- `response_pane.rs`: `ResponseTabMemory` context, given by `shell.rs` `ExchangeStage` around the
  keyed `Exchange`, so the response tab survives a request-tab switch. It resets when the pane
  goes away (group document, overlay), as in Electron. The runner's response view does not use it.
- Other switches checked: settings tabs and the overlay crossfade (`OverlayStage`, 140ms) already
  matched. The sidebar has no tab motion in Electron.

**Tests.**
- `e2e/specs/motion.e2e.ts`: `givenTwoRequestTabsOnDifferentSections_whenSwitched_thenTheSectionUnderlineSlidesAcross`
  failed before the fix. `…OnTheSameSection…StaysStill` and `givenReducedMotion_whenARequestTabIsSwitched_thenTheUnderlineSnaps`
  are guards.
- `e2e/specs/response.e2e.ts`: `givenAResponseSection_whenAnotherRequestTabIsShown_thenItStaysOnThatSection`
  failed before the fix.

**Remaining.** Electron's single editor also keeps its scroll position and CodeMirror instance
across tabs. Here each request still mounts its own editor, and only the underline and the response
tab are carried over.

## 4. Copy/duplicate menu opens at the top-left

**Symptom.** In Variables, the duplicate button's menu (`Duplicate "QC"…`,
`Duplicate as personal…`) opened over the traffic lights instead of under the button.

**Root cause.** `variables_pane.rs` measured a `display: contents` span wrapped around the button.
That span has no box, so its rect is `0,0,0,0`. The menu was placed at `(-176, 4)` and clamped to
`(8, 8)`. A second cause showed up in the same area: a fixed surface near the right edge shrinks to
the space that is left, so it measured too narrow and was placed 5.5px off. Radix's popper wrapper
is `min-width: max-content`.

**Fix.** New `ui/src/popover.rs` ports Radix/floating-ui placement (ADR-061 proposed):
- `place()`: side and align, offset, flip (best fit), shift, available height, and Radix's
  `transform-origin`.
- `Anchor::below_element(selector, align)` measures the actual trigger.
- `Anchor::pointer` places a context menu: side right, align start, offset 2.
- `place_on` subtracts the offset of a zero-size probe sibling, which corrects for a transformed
  containing block (Dioxus has no portal, so a menu inside the translated dialog would otherwise be
  shifted).
- `follow` re-places on every resize through a `ResizeObserver`, like floating-ui `autoUpdate`.
- Surfaces are `w-max`.

Users of it:
- `menu.rs` `ContextMenu` takes an `Anchor`.
- Variables duplicate menu: align end.
- Workspace picker: align start, 4px under the trigger. It had no offset before, and now has
  `aria-expanded` and gives focus back on dismiss.
- Sidebar context menu: at the pointer.
- The `Select` list.
- `TokenBox`: side bottom, align start, offset 6.

The duplicate button also lost its pressed highlight while the menu is open; Electron's dropdown
trigger has none.

Audit:

| Surface | Electron | Tauri now |
| --- | --- | --- |
| Workspace picker | DropdownMenu, align start | anchored, align start, +4 |
| Variables duplicate | DropdownMenu, align end | anchored, align end, +4 |
| Sidebar row menu | ContextMenu at pointer | pointer, flips at edges |
| Env picker and every Select | Radix Select | anchored, +4, padding 10, flips |
| Selects in dialogs | Radix Select, portalled | probe corrects the dialog's translate |
| TokenBox | Popover, side bottom, offset 6 | same, flips |
| Tab strip `+` | IconButton → dialog | unchanged (not a menu) |
| gRPC method picker | centred CommandPalette | CSS-anchored dropdown (see below) |

**Tests.**
- `e2e/specs/chrome.e2e.ts` › "menus hang from their trigger" has 3 specs: the duplicate menu's
  right edge is the button's right edge, 4px below it, and Escape refocuses the button; the
  workspace menu starts under the picker; a Select inside the centred create dialog hangs under
  its trigger.
- Cargo: 7 `popover::tests` (below/start, end align, shift inside, flip above, roomier side,
  pointer, pointer at edges).
- All 3 specs failed before the fix.

**Screenshots.** `electron-variables-duplicate-menu.png`,
`tauri-variables-duplicate-menu-before.png` (menu over the traffic lights) and
`tauri-variables-duplicate-menu.png` (after). The Tauri Variables pane says "No environment /
Reading variables…" because of the stub engine; that is not part of this bug.

**Remaining.** The gRPC method picker (`request_editor.rs` `#method-picker`) is an anchored
dropdown, while Electron opens a centred command palette. It is anchored correctly, but it is a
different control, left for its own round.

## Checks

- `rust/desktop`: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -D warnings`,
  `clippy -p preman-desktop --all-targets --features e2e -D warnings`,
  `clippy -p preman-ui --target wasm32-unknown-unknown -D warnings` and `cargo test --workspace`
  are all clean.
- Repo: `bun run typecheck`, `lint` and `format:check` are clean.
- `bun run tauri:test`: sample 12/12 spec files and live 8/8.
  - The first full run failed `motion.e2e.ts` (7 tests) and `shell.e2e.ts` (font hint). A probe
    showed why: the test windows were fully covered by another app's window (Brave, frontmost),
    so the page was `visibilityState: hidden`, with no rAF and a frozen `document.timeline`.
    Animations never finish then. `shell.e2e.ts` passed alone.
  - With a loop that brings the `preman` test processes to the front (`osascript … set frontmost`),
    sample and live were both fully green.
  - The motion specs, unlike `perf.e2e.ts`, do not skip on `pageHidden()`. See open questions.

## Proposed ADRs

- **059**: Title-bar gestures go through the page and `control_window` (drag, and double click per
  `AppleActionOnDoubleClick`), not Tauri's `data-tauri-drag-region` and window plugin. The cost is
  an IPC hop before a drag starts, plus one more shell command.
- **060**: `Select` draws its own Radix-style listbox instead of a native `<select>`. This
  supersedes ADR-019. The cost is about 470 lines of keyboard, typeahead and placement code to
  maintain, and the OS's own accessibility for the list.
- **061**: A popover placement module (`popover.rs`) ports Radix popper: flip and shift, a probe
  sibling for a transformed containing block, `ResizeObserver` follow and `w-max` surfaces. It
  stands in for the portal Dioxus lacks.
- **062**: State that Electron keeps because its editor is not remounted (underline group memory,
  response tab memory) is carried across the keyed per-request remount, not removed by un-keying
  the editor.

## Open questions

- Should motion specs (and other animation-timing specs) skip, like `perf.e2e.ts`, when the page
  is hidden (window occluded or screen locked)? Right now they fail, which is noisy when the
  machine is in use. Skipping would hide real regressions on a covered screen.
- Should the request editor stop being keyed per request, as in Electron (one editor for all
  tabs)? That would make ADR-062's memory unnecessary, but it touches editor state ownership.
- Should the gRPC method picker become the centred command palette, as in Electron?
