# Desktop follow-ups

Branch `rust/desktop-followups`, from `rust-migration` at 243399b. Electron (`packages/desktop`) is
the reference for behaviour throughout.

## 1. The e2e app window comes to the front when a spec starts

**Symptom.** The motion specs failed or timed out whenever the test window sat behind another app:
a hidden page advances no animation (ADR-053), so a spec waiting for a frame waited on a clock that
had stopped. The chrome round brought the windows forward with an `osascript` loop run by hand.

**Fix.**

- `e2e/launch.ts`: `bringToFront(pid)` runs
  `tell application "System Events" to set frontmost of (first process whose unix id is <pid>) to true`
  on macOS and does nothing elsewhere. It returns the error text instead of throwing, so a terminal
  without Automation access gets a warning, not a dead run. `screenLocked()` reads
  `CGSSessionScreenIsLocked` from `ioreg -n Root -d1` (macOS only, `false` elsewhere).
- `e2e/front.ts`: `toFront(session, pid)` brings the app forward and waits up to 3 s for
  `visibilityState === "visible"`. `requireVisible(session, pid)` fails with
  _"the test window is covered by another app (document.hidden is true), so no animation runs:
  keep the preman e2e window uncovered while the motion specs run"_ - or, when the screen is
  locked, with a message that says so instead.
- `wdio.conf.ts`: `onWorkerStart` exports the app's pid as `PREMAN_E2E_APP_PID`; `prepare()` calls
  `toFront` for every spec file. Specs that launch their own app (`update`, `live/lifecycle`,
  `live/migrate`) pass that app's pid.
- `motion.e2e.ts` calls `requireVisible` in `before` and `beforeEach`.
- `PREMAN_E2E_HIDDEN_OK=1` turns the fail into a warning (see open question 1). Off by default, so
  ADR-006's rule holds unless someone asks otherwise.

## 2. Motion specs no longer depend on machine load

**Root cause.** Every motion assertion clicked, then polled `getAnimations()` every 5 ms for a
window of 300 ms: a loaded machine (or a throttled hidden page) moved the animation past the frame
the spec wanted, or never started it inside the window. `openOnSection` also waited for the
underline animation to end on its own.

**Fix.** `e2e/held.ts` - one `browser.execute` that wraps `Element.prototype.animate` (the app calls
`animate` through `Reflect`, so the wrapper sees every app animation), clicks, and pauses each
animation as it is made. A `capture` step then sets `currentTime` to the times asked for, samples
box/opacity/transform/flex-grow, and every held animation is `finish()`ed at the end. No sleeps, no
wall-clock windows; the only bound is a 5 s "no animation was made" timeout.

- Animations made in the same task form one batch and are moved together: the sidebar and the
  editor trade `flex-grow` in one slide, and sampling one alone drew a frame the app never draws
  (a 47 px mismatch on the first try).
- Samples stop at `duration - 1`: at `currentTime == duration` an animation without fill no longer
  applies.
- `motion.e2e.ts`: every test rewritten on `held` (sidebar shut/open, slide-back from 60 ms, the
  sub-tab and request-tab underline slides checked by geometry - first frame centred on the old
  trigger, last on the new, width ratio old/new - banner leave/arrive at 0 and 180 ms with the
  `leaving` presence present, and every reduced-motion case asserting that no animation was made).
  `openOnSection` finishes running underline animations instead of waiting them out.
- `editor.e2e.ts` (console call detail opening) and `shell.e2e.ts` (settings/variables crossfade)
  were the other two polling specs; both now use `held`.

## 3. Select: the remaining Radix differences

Checked against `@radix-ui/react-select` 2.3.7 and measured in the built Electron app with a
throwaway Playwright probe (deleted).

| Behaviour                         | Radix / Electron                                                                     | Rust before            | Rust now                    |
| --------------------------------- | ------------------------------------------------------------------------------------ | ---------------------- | --------------------------- |
| window `blur`                     | closes (`SelectContentImpl`)                                                         | stayed open            | closes                      |
| window `resize`                   | closes                                                                               | re-placed, stayed open | closes                      |
| ancestor scrolls                  | list follows (`autoUpdate` ancestorScroll)                                           | stayed where it was    | follows                     |
| trigger focus after dismissal     | refocused after **every** close: pick, Escape, click outside, blur, resize (measured) | keyboard and click     | every close                 |

**Root cause.** `SelectList` listened for nothing on the window, and `popover::follow` only watched
the surface's own size with the anchor fixed at open.

**Fix.**

- `popover.rs`: `Anchor::moved_to(rect)` (pure); `follow_trigger(surface, trigger, ...)` re-measures
  the trigger on every place, observes the trigger's size too, and re-places on any window scroll
  (capture) whose target is not inside the list - the list scrolling its own rows moves nothing.
  `follow` keeps its old behaviour for menus and the token box.
- `select.rs`: `Dismissal { Escape, Outside, WindowBlur, WindowResize }`, `use_window_dismiss`
  (blur/resize listeners, removed on drop), `refocuses_trigger(Dismissal)` - `true` for all four, so
  flipping to the amendment's wording is one line.

**Tests.**

- wdio (`chrome.e2e.ts`, the environment picker): window blur closes and refocuses; window resize
  closes and refocuses; a click outside closes and refocuses; the list follows a scrolling pane
  (Side Login's auth type, the pane given 2000 px of padding and scrolled 40 px). Before the fix:
  13 passing, 3 failing (blur, resize, scroll). After: 16/16.
- cargo: `given_a_trigger_that_scrolled_when_the_anchor_moves_then_the_surface_hangs_under_its_new_place`,
  `given_any_dismissal_when_the_list_closes_then_the_trigger_takes_the_focus_back_as_radix_does`.

**Remaining.**

- Radix's `RemoveScroll`: a wheel over the backdrop still scrolls the pane under an open list (the
  list now follows it, so nothing detaches).
- Radix closes when a press on the trigger is released more than 10 px away outside the list
  (press-drag-release picking). Not ported.
- Menus (`menu.rs`) and the token box (`token_box.rs`) still use `follow`, so they do not follow a
  scrolling ancestor. Radix's DropdownMenu would; switching is one call each.

## Checks

| Check                                                              | Result                                    |
| ------------------------------------------------------------------ | ----------------------------------------- |
| `cargo fmt --all --check`                                          | clean                                     |
| `cargo clippy --workspace --all-targets -- -D warnings`            | clean                                     |
| `cargo clippy -p preman-desktop --features e2e`                    | clean                                     |
| `cargo clippy -p preman-ui --target wasm32-unknown-unknown`        | clean                                     |
| `cargo test --workspace`                                           | 474 passed (preman-ui 338), 0 failed      |
| `bun run typecheck` / `lint` / `format:check`                      | clean                                     |
| `tsc -p rust/desktop/e2e/tsconfig.json`                            | clean                                     |
| `bun run tauri:test` run 1                                         | sample 13/13 files; live 7/8 (271 s)      |
| `bun run tauri:test` run 2                                         | sample 13/13 files; live 7/8 (270 s)      |
| `tauri:test` with `cargo build --release` of `rust/app` in parallel | sample 13/13; live 7/8; load avg 6.4-7.8 |
| motion + editor + shell inside a 1m25s release build               | 10/10, 8/8, 6/6; load avg 8.3-9.2         |

**Not green, and why.** The screen was locked for the whole session
(`CGSSessionScreenIsLocked = Yes`), so every page was hidden and every run used
`PREMAN_E2E_HIDDEN_OK=1`. Without it the motion specs fail at once with the locked-screen message -
which is item 1 working, but it means "green twice" is not proven on a visible window.

The one live failure in every run is
`lifecycle.e2e.ts › givenAnElectronProfile_whenLaunched_thenItsWorkspacesSessionAndWindowAreRead`:
expected bounds `{x:153, y:110, w:1447, h:900}`, got `{x:65, y:82, ...}`. The only display is the
built-in 1512x982-point panel, and the window manager pulls a 1447x900 window at (153,110) back
onto it (1512-1447 = 65, 982-900 = 82). Not caused by this branch: it fails the same with
bring-to-front disabled. It needs a display of at least 1600x1010 points, or a recorded profile that
fits the smallest screen.

**Load.** The motion specs held under load in every run (10/10, 43 s either way). Most of those 43 s
is `requireVisible` waiting 3 s for a page that the locked screen never shows; on an unlocked
machine they take a few seconds.

## Proposed ADRs

- **ADR-064 - Motion specs hold the animation and set its time.** Every e2e motion assertion goes
  through `held.ts`: wrap `animate`, pause at creation, set `currentTime`, sample, finish. Animations
  made in one task are moved together. Rejected: polling `getAnimations()` on the wall clock (fails
  under load and on a hidden page). Cost: the spec relies on the app calling `Element.animate`
  (true of `motion.rs`); a CSS transition would escape it.
- **ADR-065 - Select dismissal follows Radix, focus included.** The list closes on window blur and
  resize, follows its trigger through ancestor scroll, and gives the trigger the focus back after
  every dismissal, because Radix's FocusScope does and the Electron app was measured to. This
  amends the 2026-11-29 ADR-006 note "refocus the trigger only after keyboard dismissal", which
  Electron contradicts. Cost: a click outside onto another control leaves the focus on the trigger,
  not on that control - as in Electron.

## Open questions

1. **Keep failing motion specs on a hidden page?** ADR-006 says a motion spec that finds
   `document.hidden` fails. With `held.ts` the specs read the same frames on a hidden page (10/10
   with the screen locked), so the rule could be relaxed to a warning. I kept the fail and added
   `PREMAN_E2E_HIDDEN_OK=1` as an opt-out; making it the default is a one-line change in `front.ts`.
2. **Refocus after every dismissal, or only after keyboard?** The ADR-006 amendment says keyboard
   only; Radix and the measured Electron app refocus after every dismissal. I matched Electron
   (`refocuses_trigger` in `select.rs`); the amendment's wording is one `matches!` away.
3. **The lifecycle bounds spec on small displays** - make the recorded profile fit 1512x982, or
   accept that this spec needs a larger display?
4. Port Radix's `RemoveScroll` and the press-drag-release close, and move menus/token box to
   `follow_trigger`? Left out to keep this round to the listed items.
