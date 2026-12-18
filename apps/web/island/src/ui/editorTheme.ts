/**
 * What the editor is painted with: the chrome spec, the two themes over it, and the one extension
 * a rule in that spec needs to exist.
 *
 * Kept apart from the editor's mount because two of these rules are correct only in relation to
 * CodeMirror's own base theme — a selector depth and a paint order — and a fact like that wants an
 * assertion rather than a comment. This module reaches nothing, so `test/editor.test.ts` can read
 * the spec directly.
 *
 * The syntax colours are next door in `highlight.ts` for the same reason they always were: this
 * file is the editor's chrome, that one is its text.
 */

import { EditorView } from "@codemirror/view";
import type { Extension } from "@codemirror/state";
import type { Variant } from "../types.js";

/**
 * The document's size is a reading preference the settings pane writes; the find bar's is not.
 * A find bar that grew to 20px because someone wanted a bigger document would be a control
 * sized by the wrong question, so its panel stays on the density scale like every other control.
 */
const FONT_SIZE = "var(--editor-font-size)";
const PANEL_FONT_SIZE = "var(--text-xs)";
const PANEL_LABEL_SIZE = "var(--text-2xs)";
const GUTTER_MIN_WIDTH = "2.25rem";

/** `menu.rs`'s `p-1`, `min-w-44` and `px-2`, so the list is the page's menu drawn by CodeMirror. */
const COMPLETION_PADDING = "4px";
/** The check row's insets match the completion rows', so text in both starts at the same x. */
const CHECK_ROW_PADDING = "0 8px";
const CHECK_ROW_GAP = "12px";
const COMPLETION_MIN_WIDTH = "11rem";
const COMPLETION_ROW_PADDING = "0 8px";
const COMPLETION_DETAIL_GAP = "12px";
/** Ten rows, then the list scrolls. */
const COMPLETION_MAX_HEIGHT = "calc(var(--spacing-control) * 10)";

/**
 * The line box, as a number rather than a string, because two callers need it.
 *
 * The theme below sets it on `.cm-scroller`, and `editorBoxHeight` multiplies by it. A caller that
 * has to give the editor a definite height - one inside a virtualized row, where `flex-1` has
 * nothing to fill - is doing the same arithmetic the theme does, so it reads the same two numbers
 * instead of restating them and drifting.
 */
export const EDITOR_LINE_HEIGHT = 1.55;

/** `.cm-content`'s vertical padding, one end of it. Counted twice by `editorBoxHeight`. */
export const EDITOR_CONTENT_PADDING_PX = 6;

const LINE_HEIGHT = String(EDITOR_LINE_HEIGHT);
const CONTENT_PADDING = `${String(EDITOR_CONTENT_PADDING_PX)}px 0`;
const BOTH_ENDS = 2;

/**
 * The height an editor showing exactly `lines` lines needs.
 *
 * A `calc` over the font-size variable rather than a measured pixel count, so a box sized this way
 * still follows the reader's editor font size the moment they change it - the same property the
 * theme sizes the text with. Measuring instead would need a layout pass the caller does not have:
 * a virtualized row must report its height when it mounts, not one frame later.
 */
export function editorBoxHeight(lines: number): string {
  const padding = EDITOR_CONTENT_PADDING_PX * BOTH_ENDS;
  return `calc(${FONT_SIZE} * ${LINE_HEIGHT} * ${String(lines)} + ${String(padding)}px)`;
}

/**
 * The selection band, and why it is not `--color-selected`.
 *
 * `--color-selected` is a row tint, argued down to hover luminance in `app.css` on purpose so that
 * a 5,000-row tree does not shimmer. That is the right call for a full-width row carrying text of
 * its own and the wrong one here: it reads at 1.2:1 against the panel, and behind four characters
 * a band is the only indicator there is. WCAG 1.4.11 asks 3:1 of exactly that.
 *
 * The accent mixed down is the answer that holds for all forty-three themes rather than for one.
 * It is the single colour every palette is already audited readable against both canvas and panel
 * (`scripts/audit.ts`), so deriving the band from it costs no new token, no regenerated themes and
 * no new row in the audit. Thirty percent is where it clears the surface it sits on — 1.8:1 on
 * `preman-dark`, about what every other editor spends — while still letting the syntax through.
 */
const SELECTION_FILL = "color-mix(in oklab, var(--color-accent) 30%, transparent)";

/**
 * The same colour at the weight "this text, elsewhere" deserves. `--color-control` was 1.1:1
 * against the panel, which made `highlightSelectionMatches` an extension that rendered nothing.
 */
const SELECTION_MATCH_FILL = "color-mix(in oklab, var(--color-accent) 14%, transparent)";

/**
 * A find hit's edge. The fill alone is the selection-match weight, and a find hit has to stand out
 * from the occurrences of whatever word the caret happens to sit on.
 */
const SEARCH_MATCH_OUTLINE = "color-mix(in oklab, var(--color-accent) 55%, transparent)";

/** Set on `.cm-editor` while any range is non-empty; read by the `.cm-activeLine` rule below. */
export const SELECTING_CLASS = "pm-selecting";

/** Adding no class at all. Hoisted and widened because CodeMirror's `Attrs` is not exported. */
const NO_ATTRIBUTES: Record<string, string> = {};

/**
 * The band's selector, spelled the long way on purpose.
 *
 * CodeMirror's base theme paints the focused band through
 * `&dark.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground` — five classes.
 * The obvious `&.cm-focused .cm-selectionBackground` is three, so the base theme's `#233` won on
 * specificity no matter what this file said, and no matter that the base theme is `Prec.lowest`:
 * precedence orders the stylesheet, it does not order the cascade. Matching the shape exactly puts
 * the two at five apiece, and a tie goes to the module mounted later, which is this one.
 *
 * A read-only editor carries `.cm-focused` only while its content holds focus, which it can since
 * `CodeEditor.tsx` gave it a `tabindex`; the rest of the time the bare first selector is what a
 * response body paints with, so both have to name the same fill.
 */
const SELECTION_SELECTOR =
  ".cm-selectionBackground, &.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground";

/**
 * Kept as one object so the whole editor's chrome is legible in one place. Colours are
 * `var(--color-*)` because the palette was contrast-audited once and must not be forked.
 *
 * Exported for `test/editor.test.ts`, which asserts the two rules whose correctness is a
 * fact about CodeMirror's cascade rather than about anything visible in this file.
 */
export const THEME_SPEC = {
  "&": {
    backgroundColor: "transparent",
    color: "var(--color-ink)",
    fontSize: FONT_SIZE,
  },
  // Not on `&`: CodeMirror gives the theme classes to the tooltip wrapper it mounts on
  // `document.body` too, and at 100% each one added a window's height below the app, which a
  // `scrollIntoView` or a WebDriver click then scrolled the whole page into.
  // `isolate`, so CodeMirror's own layers stay inside the editor: its base theme puts the panels
  // (the check row, the find bar) at `z-index: 300` and the gutters at 200, and without a stacking
  // context of its own those numbers compete with the page's ladder and the check row painted over
  // the token box, a `z-menu` surface the page opens below a clicked `{{token}}`.
  "&.cm-editor": { height: "100%", isolation: "isolate" },
  ".cm-scroller": {
    fontFamily: "var(--font-mono)",
    lineHeight: LINE_HEIGHT,
    overflow: "auto",
  },
  ".cm-content": { padding: CONTENT_PADDING, caretColor: "var(--color-accent)" },
  ".cm-line": { padding: "0 10px" },
  "&.cm-focused": { outline: "none" },
  ".cm-gutters": {
    backgroundColor: "transparent",
    color: "var(--color-ink-faint)",
    border: "none",
    minWidth: GUTTER_MIN_WIDTH,
  },
  ".cm-gutterElement": { padding: "0 6px 0 8px" },
  ".cm-activeLine": { backgroundColor: "var(--color-hover)" },
  /**
   * The active line steps aside for the band rather than blending with it.
   *
   * A line decoration is a background on `.cm-line`, inside `.cm-content`, which paints above the
   * `z-index: -1` selection layer — and `highlightActiveLine` decorates the head line of every
   * range, empty or not. CodeMirror survives that because its own active line is `#99eeff33`;
   * ours is an opaque surface token, so the stock extension hid the band on the one line a
   * single-line selection is on, which is every selection anyone makes.
   *
   * Thinning `--color-hover` instead would have left both cues at about 1.2:1. Dropping this one
   * has the better answer to what the active line is for: it says where the caret is, and while
   * there is a selection the band says that better.
   */
  [`&.${SELECTING_CLASS} .cm-activeLine`]: { backgroundColor: "transparent" },
  ".cm-activeLineGutter": { backgroundColor: "transparent", color: "var(--color-ink-dim)" },
  ".cm-foldPlaceholder": {
    backgroundColor: "var(--color-control)",
    border: "1px solid var(--color-line-strong)",
    color: "var(--color-ink-dim)",
    padding: "0 4px",
    borderRadius: "var(--radius-xs)",
  },
  [SELECTION_SELECTOR]: { backgroundColor: SELECTION_FILL },
  // The find bar's fields, and nothing else: `drawSelection` hides the native highlight inside
  // `.cm-line` with `!important`, so on the document itself this rule is dead and the band above
  // is the whole of what anyone sees.
  "::selection": { backgroundColor: SELECTION_FILL },
  ".cm-cursor": { borderLeftColor: "var(--color-accent)" },
  ".cm-matchingBracket, &.cm-focused .cm-matchingBracket": {
    backgroundColor: "var(--color-control)",
    outline: "1px solid var(--color-line-strong)",
  },
  ".cm-selectionMatch": { backgroundColor: SELECTION_MATCH_FILL },
  ".cm-placeholder": { color: "var(--color-ink-faint)" },
  // The panels hold `FindBar`, which is built from `Controls.tsx` and draws its own border. They
  // only need to stop inheriting the document's font, and to stop CodeMirror's grey and hairline.
  ".cm-panels": {
    backgroundColor: "var(--color-panel)",
    color: "var(--color-ink)",
    fontFamily: "var(--font-sans)",
    fontSize: PANEL_FONT_SIZE,
  },
  ".cm-panels.cm-panels-top": { borderBottom: "none" },
  // Every hit is the selection-match weight; the current one is the band itself, so stepping reads
  // as the selection moving. The search package paints both through `&light`/`&dark`, two classes
  // like these, so these win the tie by being mounted later - and the current hit names both of
  // its classes so it beats the plain hit without relying on order.
  ".cm-searchMatch": {
    backgroundColor: SELECTION_MATCH_FILL,
    outline: `1px solid ${SEARCH_MATCH_OUTLINE}`,
  },
  ".cm-searchMatch.cm-searchMatch-selected": { backgroundColor: SELECTION_FILL },
  // The unresolved-variable tooltip is text and nothing else, so it is `Controls.tsx`'s `Tooltip`
  // rung of the floating ladder rather than CodeMirror's grey box: same surface, radius, hairline,
  // shadow and layer. `CodeEditor.tsx` mounts it on `document.body`, which is what lets
  // `--color-panel` here mean the panel and not the canvas an island re-points it to.
  ".cm-tooltip": {
    backgroundColor: "var(--color-panel)",
    border: "1px solid var(--color-line-strong)",
    borderRadius: "var(--radius-tooltip)",
    boxShadow: "var(--shadow-popover)",
    color: "var(--color-ink)",
    fontFamily: "var(--font-sans)",
    fontSize: PANEL_LABEL_SIZE,
    overflow: "hidden",
    zIndex: "var(--z-index-tooltip)",
  },
  // The completion list is a menu, so it is the popover rung `menu.rs` draws, not the tooltip rung
  // above: the popover radius, its layer, and rows the height of a control. The page's own list for
  // the native inputs copies the same classes, so the two read as one list.
  ".cm-tooltip.cm-tooltip-autocomplete": {
    borderRadius: "var(--radius-popover)",
    padding: COMPLETION_PADDING,
    zIndex: "var(--z-index-menu)",
  },
  ".cm-tooltip.cm-tooltip-autocomplete > ul": {
    fontFamily: "var(--font-mono)",
    fontSize: PANEL_FONT_SIZE,
    maxHeight: COMPLETION_MAX_HEIGHT,
    minWidth: COMPLETION_MIN_WIDTH,
  },
  ".cm-tooltip.cm-tooltip-autocomplete > ul > li": {
    alignItems: "center",
    borderRadius: "var(--radius-sm)",
    color: "var(--color-ink)",
    cursor: "default",
    display: "flex",
    height: "var(--spacing-control)",
    padding: COMPLETION_ROW_PADDING,
  },
  // One class deeper than the base theme's `&dark .cm-tooltip-autocomplete ul li[aria-selected]`,
  // which is three: anything as shallow as that loses to `#347` whatever it says.
  ".cm-tooltip.cm-tooltip-autocomplete > ul > li[aria-selected]": {
    background: "var(--color-hover)",
    color: "var(--color-ink)",
  },
  ".cm-completionLabel": { color: "var(--color-ink)" },
  ".cm-completionDetail": {
    color: "var(--color-ink-faint)",
    fontFamily: "var(--font-sans)",
    fontSize: PANEL_LABEL_SIZE,
    fontStyle: "normal",
    marginLeft: "auto",
    paddingLeft: COMPLETION_DETAIL_GAP,
  },
  ".cm-completionMatchedText": { color: "var(--color-accent)", textDecoration: "none" },
  // The info beside the list is text, so it keeps the tooltip rung `.cm-tooltip` already gives it.
  ".cm-tooltip.cm-completionInfo": { padding: "4px 8px" },
  ".cm-diagnostic": { padding: "4px 8px" },
  ".cm-diagnostic-warning": { borderLeft: "2px solid var(--color-warn)" },
  ".cm-diagnostic-error": { borderLeft: "2px solid var(--color-danger)" },
  // Lint draws its underline as an SVG with its own red and amber. A text decoration takes the
  // severity tokens instead, so a finding is the colour every other error in the app is (D12).
  ".cm-lintRange": { backgroundImage: "none", textDecorationLine: "underline", textDecorationStyle: "wavy" },
  ".cm-lintRange-error": { textDecorationColor: "var(--color-danger)" },
  ".cm-lintRange-warning": { textDecorationColor: "var(--color-warn)" },
  ".cm-lintRange-info, .cm-lintRange-hint": { textDecorationColor: "var(--color-ink-faint)" },
  ".cm-lintPoint-error:after": { borderBottomColor: "var(--color-danger)" },
  ".cm-lintPoint-warning:after": { borderBottomColor: "var(--color-warn)" },
  ".cm-checkRemedy": { color: "var(--color-ink-dim)" },
  // The line number is the cue that survives the underline's column scrolling out of view (D15).
  ".cm-gutterElement.cm-checkLine-error": { color: "var(--color-danger)" },
  ".cm-gutterElement.cm-checkLine-warning": { color: "var(--color-warn)" },
  ".cm-panels.cm-panels-bottom": { borderTop: "1px solid var(--color-line)" },
  // The row is reserved while the editor is checked, empty or not, so the text never shifts (D17).
  ".cm-checkRow": {
    alignItems: "center",
    background: "none",
    border: "none",
    color: "var(--color-ink-dim)",
    cursor: "pointer",
    display: "flex",
    font: "inherit",
    gap: CHECK_ROW_GAP,
    height: "var(--spacing-row)",
    padding: CHECK_ROW_PADDING,
    textAlign: "start",
    width: "100%",
  },
  ".cm-checkRow:disabled": { cursor: "default" },
  ".cm-checkRow:hover:not(:disabled)": { backgroundColor: "var(--color-hover)" },
  ".cm-checkRow:focus-visible": { outline: "2px solid var(--color-accent)", outlineOffset: "-2px" },
  ".cm-checkRow[data-severity=error] .cm-checkRow-where": { color: "var(--color-danger)" },
  ".cm-checkRow[data-severity=warning] .cm-checkRow-where": { color: "var(--color-warn)" },
  ".cm-checkRow-where": { flex: "none", fontFamily: "var(--font-mono)" },
  ".cm-checkRow-message": {
    flex: "1 1 auto",
    minWidth: "0",
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
  },
  ".cm-checkRow-count": { color: "var(--color-ink-faint)", flex: "none" },
};

/**
 * Two themes over one spec, differing only in the flag.
 *
 * Nothing in the rules above depends on the variant — they are all `var(--color-*)`, and those are
 * rewritten by `apply.ts` — but `dark` is not a colour. It decides which of CodeMirror's own
 * built-in styles apply and it puts `cm-dark` on the element, which is what a future extension
 * shipping its own light and dark rules will look at. It is the one thing about the editor a
 * custom property cannot express, and therefore the one thing that needs a compartment.
 */
export const THEMES: Readonly<Record<Variant, Extension>> = {
  dark: EditorView.theme(THEME_SPEC, { dark: true }),
  light: EditorView.theme(THEME_SPEC, { dark: false }),
};

/**
 * What the `.cm-activeLine` override reads. Computed from the selection rather than watched in a
 * view plugin, so "anything is selected" is a function of the state and cannot drift out of one.
 * Stateless, and therefore shared across mounts like the themes above.
 */
export const SELECTING_ATTRIBUTE = EditorView.editorAttributes.compute(["selection"], (state) =>
  state.selection.ranges.some((range) => !range.empty) ? { class: SELECTING_CLASS } : NO_ATTRIBUTES,
);
