# Desktop bugs: Settings parity, proto method search

Branch `rust/desktop-bugs-panes`, from `46d3260`. Two bugs against the Tauri shell in
`rust/desktop`: the Settings tabs drifting from `SettingsPane.tsx`, and the gRPC method picker
having no search. Both reproduced by screenshot against the Electron app at the same size
(1200x800 content), theme and density (preman-dark, islands, default), then fixed and pinned by a
live wdio test that failed on the old build.

## Results

| Check | Result |
| --- | --- |
| `cargo fmt --all --check` in `rust/desktop` | clean |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo clippy -p preman-desktop --features e2e -- -D warnings` | clean |
| `cargo clippy -p preman-ui --target wasm32-unknown-unknown -- -D warnings` | clean |
| `cargo test --workspace` | green (ui 326, incl. 2 new palette tests) |
| `bun run typecheck`, `lint`, `format:check` | clean |
| `bun run tauri:test` (sample + live) | green: 11/11 and 8/8 spec files |

## Bug 1: Settings drifted from Electron

Appearance matched. The other tabs did not:

| Where | Before | Electron / after |
| --- | --- | --- |
| Protos | "Use the default" on its own row under the hint | beside the field, one `flex items-center gap-2` row |
| Updates | its own `w-16` terms, so its values sat 28 px left of the Diagnostics values; a `flex-1` spacer pushed the refresh button to the far edge | the shared `DiagnosticsRow` (`w-24` term), actions right after the headline; Skip and Download in one `gap-1` group; `preman …` until the version is read |
| Diagnostics rows | `gap-1.5`; with no workspace the engine row said "No workspace open" in sans and no state; the log file was blank until read | `gap-2`; root (or "No workspace open") always mono, then Running/Stopped; `…` until read |
| Log stream | caption and box straight in the section; the resize handle outside the box; no `aria-valuenow`; the drag summed deltas | caption and box in a `gap-1.5` column; the handle inside the `relative` box under the log, `aria-valuenow`/`aria-valuemin`, Electron's focus outline and colour transition; height is `clientY - log top`, as Electron computes it |
| Log search | a bare `h-control` input | the `Field` with a lead search glyph (`h-control-lg`, mono `text-xs`, `pl-8`) in a `w-48` box; hits are `span.bg-match`, no longer `mark` (whose UA style WebKit paints); Next match uses its own icon constant |

Files: `ui/src/settings.rs`, `ui/src/update.rs`, `ui/src/diagnostics_pane.rs` (`Row` is now
`pub`, new `UNKNOWN_VALUE`), `ui/src/dom.rs` (`top_of`), `ui/src/icons.rs` (`NEXT_MATCH`).

Test: `e2e/live/settings.e2e.ts` `givenTheDiagnosticsTab_whenLaidOut_thenItsRowsAreElectrons`
(Updates values line up with Diagnostics', refresh within 8 px of the status, the handle is the
log's sibling and reports its height, search marks with `.bg-match` and no `mark`, the field has
its glyph), and the Protos test now asserts the default button shares the field's row. On the old
build: x 383.8 vs 355.8 and y 221 vs 281, both failed.

Shots: `bugs-panes-settings-protos-{electron,tauri-before,tauri-after}.png`,
`bugs-panes-settings-diagnostics-find-{electron,tauri-before,tauri-after}.png`.

## Bug 2: the method picker could not be searched

Electron's caret opens the command palette's dialog ("Pick a gRPC method", "Filter methods"),
ranked by `rankPalette`, hits in accent, the spec path in mono on the right, keyboard driven. The
Tauri caret opened a plain dropdown with every method, no filter, no keyboard, truncated paths.

- `model/palette.rs`: `PaletteKind::Method`, `method_items` (label the method path, detail the
  spec label, `· streaming` when it streams), `method_choice_id` (`spec#methodPath`, Electron's id).
- `palette.rs`: the ⌘K body is now `PaletteDialog { ids, label, placeholder, items, on_dismiss,
  on_choose }`; ⌘K keeps its ids (`command-palette`, `palette-input`, `palette-rows`). Methods
  draw with the collection glyph, as `KIND_ICON` has it.
- `request_editor.rs` `MethodPicker`: the caret opens `PaletteDialog` with ids `method-picker`,
  `method-picker-input`, `method-picker-rows`; asks `list-methods` on every open and keeps the last
  answer meanwhile; warnings and failures go through `session.fail` as before; choosing writes
  `methodPath` and `schemaLocation`.

Test: `e2e/live/protos.e2e.ts` (dialog label, input focused, `ping` leaves one row with 4 accent
hits, Enter writes it and dirties the tab, `echozzz` says "Nothing matches.", Escape closes) and
two `model::palette` unit tests on the fixture's methods.

Shots: `bugs-panes-method-picker-{electron,tauri-before,tauri-after}.png`,
`bugs-panes-method-picker-empty-{electron,tauri-after}.png`.

"Manage protos" in Electron (`ProtosPane.tsx`) has no search, so nothing was ported there.

## Left alone

- WebKit draws the number spinner on Editor size at rest; Chromium only on hover. Native control.
- The Resources caveats, the Versions row and the Released update phase differ on purpose
  (ADR-050, Tauri's runtime, the .deb path).
- The after shot of Protos shows a focus ring on the tab trigger: WebKit's focus-visible heuristic
  after a scripted click, not a change here.
- The palette dialog still mounts every ranked row (at most 200) where Electron virtualizes; it
  did so for ⌘K already.

## Proposed ADRs

- **062 — The method picker is the command palette's dialog.** One `PaletteDialog` serves ⌘K and
  the method caret, as `CommandPalette.tsx` serves both in Electron, with `PaletteKind::Method`
  ranked by the ported `rankPalette`. Cost: the palette module takes ids and callbacks instead of
  reading `session.palette` itself, and a method choice is found again by its id. Alternative
  rejected: a filter input on the old dropdown, which would be a second ranking and a second
  keyboard model next to Electron's one.
