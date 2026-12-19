/**
 * Formatting a SQL query from the editor, with no view: which text is sent, and how the answer
 * goes back in as one change (record 133).
 *
 * The engine formats; the island only decides what it asked about and whether the answer still
 * fits. An answer that arrives after the text changed is dropped rather than pasted over newer
 * keystrokes, and the caret keeps its place among the query's characters, whatever spaces the
 * formatter moved around it.
 */
import { EditorSelection, type EditorState, type Text, type TransactionSpec } from "@codemirror/state";
import { isolateHistory } from "@codemirror/commands";

/** The key that formats; the toolbar's Format button asks the same. */
export const FORMAT_KEY = "Shift-Alt-f";

/** The history event a format is recorded as, so one undo takes it back whole. */
export const FORMAT_EVENT = "input.format";

/** What one format asked about: the range, and the document it was read from. */
export interface FormatAsk {
  readonly from: number;
  readonly to: number;
  readonly doc: Text;
}

/** The selection, or the whole query when nothing is selected. */
export function formatAsk(state: EditorState): FormatAsk {
  const { from, to, empty } = state.selection.main;
  return empty ? { from: 0, to: state.doc.length, doc: state.doc } : { from, to, doc: state.doc };
}

const SPACE = /\s/;

/** How many characters other than spaces stand in `text` before `at`. */
function solidBefore(text: string, at: number): number {
  let solid = 0;
  for (let index = 0; index < at && index < text.length; index += 1) {
    if (!SPACE.test(text[index] ?? "")) solid += 1;
  }
  return solid;
}

/** Where in `text` the character other than a space numbered `solid` stands, from zero. */
function atSolid(text: string, solid: number): number {
  let passed = 0;
  for (let index = 0; index < text.length; index += 1) {
    if (SPACE.test(text[index] ?? "")) continue;
    if (passed === solid) return index;
    passed += 1;
  }
  return text.length;
}

/**
 * The change that puts `formatted` in place of what `ask` read, or null when the text has moved
 * on since, or the answer changes nothing.
 */
export function formatChange(state: EditorState, ask: FormatAsk, formatted: string): TransactionSpec | null {
  if (state.doc !== ask.doc) return null;
  const before = state.doc.sliceString(ask.from, ask.to);
  if (before === formatted) return null;
  const caret = state.selection.main;
  const selection = caret.empty
    ? EditorSelection.cursor(ask.from + atSolid(formatted, solidBefore(before, caret.head - ask.from)))
    : EditorSelection.range(ask.from, ask.from + formatted.length);
  return {
    changes: { from: ask.from, to: ask.to, insert: formatted },
    selection,
    userEvent: FORMAT_EVENT,
    annotations: isolateHistory.of("full"),
    scrollIntoView: true,
  };
}
