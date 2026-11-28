# Desktop motion: banner presence, tab underline slide, sidebar slide

Branch `rust/desktop-motion`, from `e8b8ae7` (the desktop-polish merge). It ports the three
animations `desktop-polish.md` section 4 listed as not ported and not claimed.

| Commit | What |
| --- | --- |
| `b6dbc65` | `motion.rs` banner/underline/sidebar animations, `BannerPresence`, call sites, `e2e/specs/motion.e2e.ts` |
| this one | this handoff |

## 1. What moves now

| Electron | Rust | Timing | Reduced motion |
| --- | --- | --- | --- |
| `ui/Banner.tsx` `BANNER_MOTION` inside `AnimatePresence` | `controls.rs` `BannerPresence` + `Banner`, `motion::banner_in` / `banner_out` | 180 ms (`BANNER_MS` = `--duration-panel`), `cubic-bezier(0.23, 1, 0.32, 1)` (`--ease-out`) | opacity only, the `translateY(-4px)` is dropped |
| `ui/Tabs.tsx` underline `layoutId` | `controls.rs` `TabTrigger` underline `onmounted` → `motion::slide_underline` | 150 ms (`UNDERLINE_MS` = `--duration-menu`), `--ease-out` | snaps (no animation) |
| `App.tsx` `SIDEBAR_SLIDE_MS` + `[data-panel][data-sliding]` | `shell.rs` `use_sidebar_slide` → `motion::slide_grow` | 180 ms (`SIDEBAR_SLIDE_MS`), `cubic-bezier(0.32, 0.72, 0, 1)` (`--ease-drawer`) | snaps, as `app.css`'s reduced-motion block makes Electron's CSS transition do |

The reduced-motion column restates what `MotionConfig reducedMotion="user"` does (transforms and
layout animations go, opacity stays) and, for the sidebar, what `app.css`'s 0.01 ms block does to
Electron's transition. `motion.rs`'s module doc now lists all five script animations.

## 2. How

### `motion.rs`

- `animate` takes the easing now; the two existing callers pass `EASE_OUT`. Keyframe keys are
  camel-cased by `keyframe_key` (`flex-grow` → `flexGrow`), unit-tested.
- `banner_in(element, interrupted)` / `banner_out(element, interrupted)`: `LEAVE` ↔ `ENTER`. With
  an interrupted animation, `current` reads the computed `opacity`/`transform` first and only then
  cancels it, so a reversal starts where the banner is. `banner_out` holds its last frame
  (`fill: forwards`) until the presence unmounts it.
- `slide_underline(underline)`: the underline's trigger is its parent; the tablist
  (`closest("[role=tablist]")`) remembers the trigger it last sat under as a JS property
  (`__premanUnderlineTrigger`), because the trigger that gains the underline is a different
  component from the one that loses it and only the list outlives the swap. The new underline
  animates `transform` from `translateX(<centre delta>px) scaleX(<old width / new width>)` to
  `translateX(0px) scaleX(1)`, `fill: none`. Nothing moves on a tablist's first underline, when
  the last trigger is disconnected, or under reduced motion.
- `grow_of(element)` reads computed `flex-grow`; `slide_grow(element, from, to, forwards)` runs it
  on `--ease-drawer`. `displays_contents(element)` serves the presence.

### `BannerPresence` (`controls.rs`)

`BannerPresence<T: Clone + PartialEq>{ shown: Option<T>, render: Callback<T, Element>, initial:
bool = true }` is `AnimatePresence` for one banner. It draws `render(value)` inside a
`display: contents` wrapper (`data-banner-presence="shown" | "leaving"`). When `shown` empties it
keeps drawing the last value (kept in a hook `RefCell`, not a signal, so no write happens during
render), runs `banner_out`, and unmounts after `dom::sleep(BANNER_MS)` if no newer turn started:
the `CallRow` pattern, a turn counter guarding the timer, a `setTimeout` rather than `finished`
because a hidden page runs no animations (RULES). Shown again mid-leave, it runs `banner_in` from
the computed values. `initial: false` is `initial={false}`: a banner present on the presence's
first render appears without arriving. The animated element is the first descendant with a box,
skipping the presence wrapper and a call site's own `id` wrapper.

`Banner` itself arrives on mount (`BANNER_MOTION.initial`) unless a `BannerPresence` is above it
(context marker `InPresence`), so the two banners Electron renders outside any `AnimatePresence`
(the Import pane's error, the unsupported-auth notice) arrive and leave at once, as there.

Call sites, matching Electron's `AnimatePresence` placement:

| Rust | Electron | `initial` |
| --- | --- | --- |
| `shell.rs` host failure, degraded, failure | `App.tsx` `HostBanner`, `DegradedBanner`, `FailureBanner` | true |
| `request_editor.rs` `DocumentBanners` (conflict, orphan; request and group editors) | `DocumentChrome` | true |
| `request_editor.rs` `HeadersPane` auth override, now `#auth-override-banner` | `HeadersPane` | **false** |
| `variables_pane.rs`, `runner_pane.rs`, `protos_pane.rs` failure | same panes | true |
| `body_preview.rs` failure, unresolved names (two presences) | `BodyPreview` | true |
| `import_pane.rs`, `AuthPane` unsupported | no presence | arrive only |

### Sidebar slide (`shell.rs`)

`use_sidebar_slide(sidebar_open, sidebar_share)` returns `SidebarSlide { present, sliding, … }`.
One effect watches `sidebar_open`, however it was toggled (status bar, shortcut, Search/Filter,
palette). `present` lags `sidebar_open` on the way shut, and the aside, its resize handle and the
editor's style follow `present`.

- Shutting: aside `flex-grow` current → 0 and editor current → 1, both `fill: forwards`, aside
  `overflow-hidden` and `data-sliding` on both panes. After 180 ms (same turn) the aside unmounts;
  one `next_frame_within` later the editor's held animation is cancelled, its own style now
  `flex: 1 1 0%`.
- Opening: `present` goes true and the aside's `onmounted` (`SidebarSlide::arrive`) starts aside
  0 → share and editor 1 → 1 − share, `fill: none`, so the inline styles take over at the end.
- Reversed mid-slide: both panes restart from their computed `flex-grow`.
- Both panes run one curve and one duration, so their shares sum to one on every frame and the
  editor always fills the row. Under reduced motion it snaps.

## 3. Tests

`e2e/specs/motion.e2e.ts` (sample suite, its own app, `http-ws` sample), seven specs. Each clicks
from inside the page and polls `getAnimations()` every 5 ms, so the WebDriver round trip does not
eat a 150 ms animation, and asserts the keyframes, duration and easing as WebKit reports them.

1. `givenTheSidebar_whenToggled_thenItSlidesShutAndOpenOnTheDrawerCurve`: shut runs `flexGrow`
   share → 0, 180 ms, drawer easing; `#sidebar` then leaves the DOM, the editor reads
   `flex: 1 1 0%` with no animation left; open runs 0 → `data-share`; it settles with no
   `data-sliding`, nothing running, computed `flex-grow` = share.
2. `givenASidebarSlidingShut_whenToggledAgain_thenItSlidesBackFromWhereItGot`: toggled twice
   60 ms apart, the reopening slide starts below the share and ends at it.
3. `givenReducedMotion_whenTheSidebarIsToggled_thenItSnaps`: no `flexGrow` animation either way.
4. `givenRequestSubTabs_whenAnotherIsPicked_thenTheUnderlineSlidesToIt`: Params → Headers runs
   `translateX(…px) scaleX(…)` → `translateX(0px) scaleX(1)`, 150 ms, `--ease-out`; the old
   underline is gone and the new one comes to rest.
5. `givenReducedMotion_whenAnotherSubTabIsPicked_thenTheUnderlineSnaps`.
6. `givenAnAuthOverrideBanner_whenItsCauseGoesAndComesBack_thenItLeavesAndArrives`: Side Login,
   bearer auth, Headers tab. Unticking `authorization` runs
   `{opacity 1, translateY(0px)}` → `{opacity 0, translateY(-4px)}`, 180 ms, while
   `[data-banner-presence=leaving]` is still drawn; then it is gone. Ticking it again arrives the
   other way and settles displayed.
7. `givenReducedMotion_whenABannerLeaves_thenItOnlyFades`: keyframes carry `opacity` only, both
   ways.

Reduced motion is a page-side stub: `window.matchMedia` answers
`(prefers-reduced-motion: reduce)` with `matchMedia("all")`. `motion::reduced_motion` asks
`matchMedia` on every call, so the stub reaches it; `afterEach` restores the real one. WebKit's
WebDriver has no media-feature emulation.

`motion.rs` gained one unit test (`keyframe_key`).

## 4. Deviations

- **The sidebar unmounts once shut.** Electron keeps the panel mounted at size zero. Here the aside
  stays mounted only while it slides, so a shut sidebar still renders no tree and
  `#sidebar` not existing still means shut, which `sidebar.e2e.ts` and `shell.e2e.ts` rely on.
- **WAAPI on `flex-grow`, not a CSS transition.** A transition would need the attribute armed before
  the style changes and a mounted element to transition from; the slide also starts from the
  computed value on a reversal, which is what a transition does on its own but a remount loses.
- **An interrupted underline slide restarts from the tab it left,** not from where the underline had
  got to: by the time the new underline mounts the old one is gone and cannot be measured. Motion
  measures the in-flight position. Visible only on clicks less than 150 ms apart.
- **Banners at the window level stay in the DOM for 180 ms after they are dismissed.** The live
  specs' `#host-failure-banner` / `#conflict-banner` waits already wait; nothing changed there.
- **`#auth-override-banner`** is a new id (a `display: contents` wrapper) for the spec to find.
- **`UpdateChip` does not animate.** Electron wraps it in `AnimatePresence` with `BANNER_MOTION`,
  but it is a title-bar chip, not a banner, and the task named banners. Open question 1.

## 5. Checks

- In `rust/desktop`: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D
  warnings`, `cargo clippy -p preman-ui --target wasm32-unknown-unknown -- -D warnings`: clean.
  `cargo test --workspace`: all green (`preman-ui` 324, one more than desktop-polish;
  `preman-appearance` 25 + parity 4; `preman-desktop` 56; `preman-protocol` 25; `preman-update` 25).
- Repo: `bun install`, `bun run typecheck`, `lint`, `format:check`: clean. `bun run test` was not
  re-run: no TypeScript outside `rust/desktop/e2e` changed.
- `bun run tauri:test`, full, once: sample suite 11/11 spec files (52 tests, the 4 screenshot
  scenes skipped as before), live suite 8/8 (48 tests). No flakes. `motion.e2e.ts` alone also ran
  green twice on its own while it was written.

## 6. Parity audit

`desktop-polish.md` section 7's "new" row "Banner enter/leave, tab underline slide, sidebar width
slide": **ported** (this branch), with the deviations in section 4. Every other row unchanged.

## 7. Open questions

Decided with the recommended, non-door-closing option per the ADR-006 amendment; each can be
reversed without undoing the rest.

1. **`UpdateChip` presence.** Port it too? Recommended yes, as a follow-up: generalise
   `BannerPresence` (it already animates any first boxed descendant) and give `UpdateChip`'s
   chip model `PartialEq`. Left unported here.
2. **Keep the sidebar mounted when shut, as Electron does?** Chose unmount-after-slide (section 4).
   Mounting it at zero would cost a hidden virtualised tree and every spec that reads `#sidebar`.
3. **Underline mid-slide interruption.** Could record the underline's last rect on the tablist on
   every slide to start from the in-flight position. Not done; the gap is under 150 ms.
4. **First frame of an opening sidebar.** The arrival starts in the aside's `onmounted`. Dioxus web
   fires it in the same task as the DOM insert, so no frame should paint the aside at full share
   first; the spec sees the animation start at 0 but cannot see paint. Not observed by eye either.

## 8. Proposed ADRs

- **056 — A banner's leave is a generic presence component holding the last value.**
  `BannerPresence<T>` takes `Option<T>` and a render callback, instead of a `present` signal per
  call site like `CallRow`'s. Cost: one generic component and a callback per site; the call site
  reads as `AnimatePresence` does. Alternative rejected: per-site signals (eleven copies of the
  turn/timer logic).
- **057 — Reduced motion in e2e is a `matchMedia` stub.** WebKit's WebDriver cannot emulate
  `prefers-reduced-motion`, and the OS setting is machine-wide. The stub works because
  `motion::reduced_motion` asks on every call; a future cached answer would have to keep that
  property or the specs stop proving anything. It does not reach `app.css`'s reduced-motion block,
  which stays untested here as before.
- **058 — The sidebar slides on WAAPI and unmounts once shut.** Deviates from Electron's
  always-mounted panel with a CSS transition (section 4): it keeps "no `#sidebar`" meaning shut,
  keeps a shut tree out of the DOM, and lets a reversal start from the computed share.
