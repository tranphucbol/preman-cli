# 082: Where the Tauri app departs from the Electron one

Status: Accepted

Condenses ADR-031, ADR-042, ADR-054, ADR-058, ADR-059, ADR-062, ADR-063 and ADR-065 of the
migration, and its settled deviations ([docs/migration/DECISIONS.md](../migration/DECISIONS.md)).

## Decision

The desktop app was rebuilt to match the Electron app screen for screen. These differences are kept
on purpose; a parity bug report against one of them is answered here.

- **Kept extras.** The request tree takes arrow keys (ArrowDown from the filter box moves into it),
  and the tab strip reorders by drag, Alt+Left/Right and Ctrl+Tab. Electron had neither.
- **The title bar drags through the page.** Pointer-down and double-click in the title bar ask the
  shell (`control_window`) to start a drag or to zoom, minimise or do nothing per macOS's
  double-click setting. Tauri's drag region needs the window plugin and always maximises. Controls in
  the bar stay `.no-drag`.
- **The gRPC method picker is the command palette's dialog** (`apps/web/src/palette.rs`), ranked by
  the ported `rankPalette`; a choice is found again by `spec#methodPath`. It mounts every ranked row
  (at most 200) where Electron virtualised.
- **Select dismissal follows Radix**, focus included: it closes on window blur and resize, follows a
  scrolling ancestor, and refocuses its trigger after every dismissal. Left out: Radix's
  `RemoveScroll`, closing when a press on the trigger is released more than 10 px away, and menus and
  the token box following a scrolling ancestor.
- **The editor remounts per request** (a Dioxus key). The section underline remembers its last box
  for 250 ms across the remount and slides from it; a shared memory keeps the chosen response tab.
- **The shut sidebar unmounts** after its 180 ms slide, so its scroll and filter focus rebuild on
  open. Fast tab clicks restart the underline from the tab's left; the title-bar update chip appears
  without motion.
- **Check for Updates…** opens Settings on the Updates tab. **Force Reload** acts as Reload: WebKit
  has no cache-bypassing reload.
- **The missing-font hint measures a probe** on a canvas, because WebKit's `document.fonts.check`
  answers true for undeclared families.
- **Native dialogs** say "Open" where Electron said "Search here" or "Link to this" (072).

## Rationale

Each was either a WebKit or Tauri constraint with no faithful port (the drag region, the font check,
the dialog labels, the reload), a structural difference whose removal would reopen settled specs
(the editor remount), or a behaviour users already had in the Rust app and would miss (the tree's
keys, tab reordering). The cosmetic ones are under 200 ms and reversible, and writing them down cost
less than another round.

## Consequences

The kept extras have no Electron behaviour to compare with, so their end-to-end specs are their only
proof. Colour checks between the apps need a tolerance for mixed tokens (WebKit paints the selected
row RGB 27,39,65 where Chromium painted 30,39,63). The underline's memory and the response-tab memory
exist only because of the remount. A drag is one IPC hop later than Electron's.
