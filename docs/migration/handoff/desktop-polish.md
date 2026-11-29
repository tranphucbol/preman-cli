# Desktop polish: the Appearance cards, the overlay crossfade and the console detail

Branch `rust/desktop-polish`, from `a59675f`. It closes rows 28 and 31 of the parity audit in
`desktop-finish.md` (section "Parity audit").

| Commit | What |
| --- | --- |
| `6d25d11` | Appearance radio cards, measured missing-font check, overlay crossfade, console detail motion, specs |
| `9023fe4` | README GIFs from the Tauri app (`tauri:media`) |
| this one | this handoff |

## 1. Settings, Appearance (`ui/src/settings.rs`)

Now `SettingsPane.tsx`'s Appearance tab, section for section and string for string:

- **Layout.** The section tabs are their own row under the title row, as `Tabs.List` is there,
  not inline beside "Settings". `Section` (`diagnostics_pane.rs`) puts `gap-0.5` between its
  title and hint, as Electron's does; every tab uses it.
- **Order and copy.** Window style, Density, Type, Theme, each with Electron's title and hint.
- **Radio cards.** `Choice` is Electron's `Choice`: a `label` around a visually hidden
  `input type=radio` with one `name` per group (`preman-theme`, `preman-density`,
  `preman-window-style`). The browser supplies the arrow keys and the roving tab stop; the ring
  shows only on keyboard focus (`has-[:focus-visible]`). The checked card is
  `border-accent bg-selected`.
- **Window style.** Islands "Panes on a frame", Classic "Panes edge to edge".
- **Density.** Each card's sub-label is `Density::tokens().row`, in mono: "24px row", "28px row",
  "32px row".
- **Type.** Fields `settings-font-mono` ("Monospace"), `settings-font-sans` ("Interface") and
  `settings-editor-size` ("Editor size", hint "The document only; the find bar follows the
  density."), in an `auto-fit` grid of 15rem columns. A font field keeps a draft while you type
  and commits `sanitise_family(draft)` (or none) on blur, so "J", "Je", "Jet" do not each repaint
  the app. The missing-font check runs on the draft as you type: the border turns `border-warn`
  and the hint reads "Not installed on this machine — the shipped stack is being used instead."
  Placeholder "The shipped stack". The editor size applies per keystroke and ignores a value that
  does not parse, as `valueAsNumber` with the NaN guard does.
- **Missing-font check (`style.rs` `is_font_available`).** This one is a fix, not only a port.
  `isFontAvailable` asks `document.fonts.check`, and the Rust port asked the same. WebKit answers
  true for any family that no `@font-face` declares, so in this webview the hint never showed,
  before this branch either. The e2e spec caught it. The check now draws a probe string on a
  canvas, once with the family in front of each of `monospace`, `serif` and `sans-serif` and once
  with the generic alone. If any width differs, the family resolved. `appearance::fonts` builds
  the probes (`font_probe`, `PROBE_GENERICS`, `PROBE_TEXT`), and `font_check_query` is gone.
  The web-sys features changed from `FontFaceSet` to `CanvasRenderingContext2d`,
  `HtmlCanvasElement` and `TextMetrics`. Electron is unchanged: Chromium's `check` does report a
  fallback as a miss.
- **Theme.** 43 cards in `themes()` order, which is `THEMES` order (no Dark and Light groups, as
  in Electron). Each card shows the name, "Dark" or "Light", and nine swatches: canvas, panel,
  accent and the six method colours.

The select and the segment buttons are gone. Ids the specs use: `#theme-<id>`, `#density-<name>`
and `#window-style-<name>` are now the cards (the `label`s); the checked one is
`[id^=density-]:has(input:checked)`.

## 2. Motion (`ui/src/motion.rs`)

Electron runs two animations from script, through Motion, that were not ported. Both now run on
the Web Animations API (`element.animate`), through `js_sys::Reflect` so no more web-sys features
are needed than `MediaQueryList`.

`app.css`'s reduced-motion block only reaches CSS animations and transitions, so `motion.rs`
restates what `MotionConfig reducedMotion="user"` does: under `prefers-reduced-motion: reduce` a
height animation is dropped and the opacity still fades. The crossfade is opacity only, so it runs
either way, as in Electron.

### Overlay crossfade (`shell.rs`, `OverlayStage`)

`AnimatePresence mode="wait" initial={false}` keyed on the overlay kind, at 140 ms on `--ease-out`:

- The first overlay appears with no fade and the last one goes with no fade: `OverlayStage`
  mounts and unmounts with the overlay, and only a swap inside it moves.
- A swap (Settings to Variables, say) fades the current pane out, then mounts the next one and
  fades it in. The two are never in the page at once.
- Swaps that arrive during a fade-out queue, and the newest wins.
- A runner for another node is the same kind: no fade, and the inner key still remounts it.
- The wait is a 140 ms `setTimeout`, not the animation's `finished` promise. A hidden page
  advances no animations, so a wait on `finished` would never end.

### Console call detail (`console_drawer.rs`, `CallRow`)

`DETAIL_SHUT`, `DETAIL_OPEN` and `DETAIL_TIMING`: the detail opens from height 0 to its measured
`scrollHeight` and fades in. It shuts the same way back and stays mounted until the shut has run.
Both take 150 ms on `--ease-out`.

- `present` lags `expanded` by the shut animation. A `turn` counter stops a stale timer from
  unmounting a detail that was opened again.
- Opening again mid-shut cancels the shut and opens from where it got to.
- A row that mounts already expanded animates open too, as `AnimatePresence` without
  `initial={false}` does.
- The caret now carries `transition-transform duration-(--duration-glyph) ease-out`, as
  Electron's does.

## 3. Tests

- `e2e/specs/shell.e2e.ts`, three new specs. (1) 43 theme cards, each with nine swatches; the
  picked theme's radio is selected; the compact card says "24px row". (2) A missing family shows
  the hint while you type, is not saved until blur, is then saved, and an emptied field goes
  back to null. (3) A Settings to Variables swap fades Settings out, the two never overlap, and
  Variables fades in.
- `e2e/specs/editor.e2e.ts`: expanding a call starts an animation on the detail wrapper.
  Collapsing it removes the wrapper only after the shut.
- Existing specs moved from the select and the `aria-pressed` buttons to the cards:
  `shell.e2e.ts`, `sidebar.e2e.ts`, `specs/screenshots.e2e.ts`, `live/screenshots.e2e.ts`.

## 4. Motion the audit did not list (not ported, not claimed)

Found while taking the inventory of Electron's Motion and CSS motion. None of these is in the
parity table:

| Electron | What | Rust |
| --- | --- | --- |
| `ui/Banner.tsx` `BANNER_MOTION` | every banner enters and leaves with opacity and `translateY(-4px)`, 180 ms, inside `AnimatePresence` at each call site | `controls.rs` `Banner` appears and goes at once |
| `ui/Tabs.tsx` `layoutId` underline | the active-tab underline slides between triggers, 150 ms; it snaps under reduced motion | `TabTrigger` draws the underline in the active trigger only |
| `App.tsx` `SIDEBAR_SLIDE_MS` + `[data-panel][data-sliding]` | toggling the sidebar slides its width, 180 ms on `--ease-drawer` | `shell.rs` toggles at once; there is no `data-sliding` |

Each would be a few lines on `motion.rs`, except the banner exit, which needs a presence wrapper
like `CallRow`'s at each call site.

## 5. README GIFs (ADR-021), `bun run tauri:media`

The three README scenes, recorded from the Tauri app into `rust/desktop/media/`:

| Scene | Tauri | Electron (`docs/media/`) |
| --- | --- | --- |
| `send.gif` | 88,316 B, 5.5 s | 109,359 B, 5.3 s |
| `palette.gif` | 429,984 B, 7.9 s | 428,833 B, 6.9 s |
| `import.gif` | 280,730 B, 15.6 s | 364,951 B, 10.3 s |

1100×733, 12 fps, the same palette filter. Every frame checked by eye: Login sent and its tests
passed, Login then Profile from the palette (Profile's bearer comes from Login's script), a cURL
import of `/echo` sent with `hello=world`.

- **How.** `e2e/wdio.media.conf.ts`, gated on `PREMAN_README_MEDIA` as Electron's suite is. It
  serves `/login`, `/profile` and `/echo` in process, as `test/helpers.ts` does (that file imports
  `@preman/core` and cannot load under wdio), and gives each spec a copy of
  `test/fixtures/http-ws` named `admin-api` whose QC `http_url` is that server. One spec file per
  scene (`e2e/media/{send,palette,import}.e2e.ts`), so each gets its own app and profile.
- **Shared with Electron.** The pointer and key badge (`OVERLAY_SCRIPT`), the typing pace and the
  frame timeline (`concatList`) come from `test/app/media/`; `pace.ts` now exports what was
  private. The caps (2 MiB a GIF, 25 s, 2.5 s a frame) are restated in `e2e/media/record.ts`.
- **Frames.** A loop of WebDriver screenshots (the embedded driver snapshots the WKWebView), each
  stamped at the middle of its request. Chromium's screencast does not exist here.
- **Recorded on the macOS host**, not the Xvfb box ADR-021 names: there is no Linux Tauri box
  (webkitgtk, the e2e driver) yet. The frame is the webview only, so the host's window chrome
  and fonts outside the page do not show; the page's own fonts are the macOS ones.
- `import.gif` runs five seconds longer than Electron's, because each typed key is a WebDriver
  round trip. It is well under the cap.
- `build.sh media` (root `bun run tauri:media`) builds the e2e app and records.

## 6. Checks

- `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`, clippy on
  `preman-ui` for `wasm32-unknown-unknown`: clean. `cargo test --workspace`: all green
  (`preman-ui` 323, `preman-appearance` 25 with the new probe test).
- `bun run typecheck`, `lint`, `format:check`: clean. `bun run test`: 99 files passed and 4
  skipped, 2418 tests passed and 30 skipped.
- `bun run tauri:test` twice in a row after the font-check fix: sample suite 10/10 spec files,
  live suite 8/8, both runs. No flakes seen. `tauri:media` 3/3.

## 7. Parity audit, re-run

`desktop-finish.md`'s table with this branch applied. Unchanged rows are grouped.

| Rows | Feature | Status now |
| --- | --- | --- |
| 1–22, 24, 26 | everything ported or at parity in desktop-finish | unchanged, specs still green |
| 23 | Edit menu Paste and Match Style, Delete, Speech; Bring All to Front | not portable (Tauri 2 has no such items), unchanged |
| 25 | Check for Updates… | done in desktop-update (MAP row 9) |
| 27 | Tooltips | native `title`, deliberate, unchanged |
| 28 | Overlay crossfade 0.14 s, console expand animation | **ported** (section 2) |
| 29, 30 | Sidebar "Enter" beside Send; forget a workspace | same in both |
| 31 | Theme swatch cards, density px sub-label, font hint wording | **ported** (section 1), plus the missing-font check fixed |
| 32 | Window minimum 900×560 | at parity |
| 33 | Rust-only keyboard extras | kept |
| new | Banner enter/leave, tab underline slide, sidebar width slide | not ported, not claimed (section 4) |
| new | README GIFs | recorded on the macOS host (section 5) |

## 8. Open questions

1. The three motions in section 4: port them in a later round, or record them as deliberate
   differences? They are all under 200 ms and cosmetic.
2. The README GIFs come from the macOS host. Is that acceptable for ADR-021, or should a Linux
   Tauri box (webkitgtk, Xvfb) be built so both apps record in the same place?
3. Which GIFs does `README.md` show once `PREMAN_DESKTOP` is `tauri`? This branch writes
   `rust/desktop/media/` and leaves `docs/media/` and the README alone.

## 9. Proposed ADRs

- **ADR-053, script motion on the Web Animations API.** Electron's Motion surfaces run on
  `element.animate` from `motion.rs`, which restates `reducedMotion="user"` (height dropped,
  opacity kept) because `app.css`'s reduced-motion block reaches only CSS. Alternative: CSS
  classes toggled per frame, which the reduced-motion block would flatten differently from
  Electron. Cost: waits are timers, not `finished`, since a hidden page advances no animation.
- **ADR-054, the missing-font check measures.** `document.fonts.check` is wrong in WebKit for
  undeclared families, so the Tauri app measures a probe on a canvas. Electron keeps `check`.
  Cost: one canvas context and six text measurements per check.
- **ADR-055, Tauri README GIFs from WebDriver snapshots on the host.** Amends ADR-021 for the
  Tauri app until a Linux Tauri box exists. Cost: frame timing is as coarse as a screenshot
  round trip, and typing is slower than in Electron's recordings.
