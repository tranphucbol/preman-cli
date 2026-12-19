/**
 * Format's side of the island: what it asks the engine about and how the answer lands.
 *
 * The engine's formatter is tested in Rust; what is asserted here is that the answer replaces
 * exactly what was asked about, in one undo step, and never over text typed while it was away.
 */
import { history, undo } from "@codemirror/commands";
import { EditorSelection, EditorState } from "@codemirror/state";
import { describe, expect, it } from "bun:test";

import { formatAsk, formatChange } from "../src/model/format.js";

const ONE_LINE = "select id from orders";
const LAID_OUT = "SELECT\n  id\nFROM\n  orders";

function state(doc: string, anchor: number, head = anchor): EditorState {
  return EditorState.create({ doc, selection: EditorSelection.single(anchor, head), extensions: [history()] });
}

describe("format in the editor", () => {
  it("givenNoSelection_whenAsked_thenTheWholeQueryIsSent", () => {
    const ask = formatAsk(state(ONE_LINE, 3));
    expect([ask.from, ask.to]).toEqual([0, ONE_LINE.length]);
  });

  it("givenASelection_whenAsked_thenOnlyItIsSentAndItsAnswerIsSelected", () => {
    const doc = `${ONE_LINE};\nselect 2`;
    const before = state(doc, 0, ONE_LINE.length);
    const ask = formatAsk(before);
    expect(ask.doc.sliceString(ask.from, ask.to)).toBe(ONE_LINE);
    const spec = formatChange(before, ask, LAID_OUT);
    const after = before.update(spec ?? {}).state;
    expect(after.doc.toString()).toBe(`${LAID_OUT};\nselect 2`);
    expect(after.selection.main.from).toBe(0);
    expect(after.selection.main.to).toBe(LAID_OUT.length);
  });

  it("givenACaret_whenFormatted_thenItStaysBeforeTheSameCharacter", () => {
    const at = ONE_LINE.indexOf("orders");
    const before = state(ONE_LINE, at);
    const after = before.update(formatChange(before, formatAsk(before), LAID_OUT) ?? {}).state;
    expect(after.doc.sliceString(after.selection.main.head)).toBe("orders");
  });

  it("givenAFormat_whenUndone_thenOneStepRestoresTheText", () => {
    const before = state(ONE_LINE, 0);
    const after = before.update(formatChange(before, formatAsk(before), LAID_OUT) ?? {}).state;
    let undone = after;
    undo({ state: after, dispatch: (transaction) => (undone = transaction.state) });
    expect(undone.doc.toString()).toBe(ONE_LINE);
  });

  it("givenTextTypedWhileTheEngineFormatted_whenTheAnswerArrives_thenItIsDropped", () => {
    const before = state(ONE_LINE, 0);
    const ask = formatAsk(before);
    const typed = before.update({ changes: { from: 0, insert: "-- x\n" } }).state;
    expect(formatChange(typed, ask, LAID_OUT)).toBeNull();
    expect(formatChange(before, ask, ONE_LINE)).toBeNull();
  });
});
