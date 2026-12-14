/**
 * The engine's findings in an editor that keeps being typed in.
 *
 * An answer lands a round trip after the text it was asked about, so what is asserted here is the
 * bookkeeping between the two: which answer wins, and where its ranges end up after the edits made
 * while it was on its way.
 */
import { EditorState } from "@codemirror/state";
import { describe, expect, it } from "bun:test";

import {
  type CheckFinding,
  checkAnswered,
  checkAsked,
  checkDiagnostics,
  checked,
  checkField,
  checkIsStale,
  rowText,
} from "../src/ui/check.js";
import { unresolvedDiagnostics } from "../src/ui/template.js";

/** A missing comma: the engine flags the `"b"` that follows `1`. */
const BROKEN = '{\n  "a": 1\n  "b": 2\n}';
const FLAGGED_FROM = BROKEN.indexOf('"b"');
const FLAGGED = '"b"';
const FIRST_SERIAL = 1;
const SECOND_SERIAL = 2;

const ERROR: CheckFinding = {
  severity: "error",
  message: "This is not valid JSON: expected ',' or '}' after property value",
  remedy: "fix the JSON; the request fails before it is sent",
  from: FLAGGED_FROM,
  to: FLAGGED_FROM + FLAGGED.length,
};

function state(doc: string): EditorState {
  return EditorState.create({ doc, extensions: [checked()] });
}

function asked(start: EditorState, serial: number): EditorState {
  return start.update({ effects: checkAsked.of(serial) }).state;
}

function answered(start: EditorState, serial: number, findings: readonly CheckFinding[]): EditorState {
  return start.update({ effects: checkAnswered.of({ serial, findings }) }).state;
}

describe("the check field", () => {
  it("givenAResultForAnOlderSerial_whenApplied_thenItIsDropped", () => {
    let current = asked(state(BROKEN), FIRST_SERIAL);
    current = asked(current, SECOND_SERIAL);

    current = answered(current, FIRST_SERIAL, [ERROR]);

    expect(current.field(checkField).findings).toEqual([]);
  });

  it("givenEditsAfterTheRequest_whenTheResultLands_thenRangesAreMapped", () => {
    const prefix = "  ";
    let current = asked(state(BROKEN), FIRST_SERIAL);
    current = current.update({ changes: { from: 0, insert: prefix } }).state;

    current = answered(current, FIRST_SERIAL, [ERROR]);

    const [finding] = current.field(checkField).findings;
    expect(finding?.from).toBe(ERROR.from + prefix.length);
    expect(current.doc.sliceString(finding?.from ?? 0, finding?.to ?? 0)).toBe(FLAGGED);
  });

  it("givenAnEditThatDeletesAFlaggedRange_whenMapped_thenTheFindingIsDropped", () => {
    let current = answered(asked(state(BROKEN), FIRST_SERIAL), FIRST_SERIAL, [ERROR]);

    current = current.update({ changes: { from: ERROR.from, to: ERROR.to } }).state;

    expect(current.field(checkField).findings).toEqual([]);
  });

  it("givenAWarningAndAnUnresolvedToken_whenLinted_thenBothDiagnostics", () => {
    const doc = '{ "a": {{missing}} // note\n}';
    const warning: CheckFinding = {
      severity: "warning",
      message: "This has a comment",
      remedy: "remove it",
      from: doc.indexOf("//"),
      to: doc.indexOf("//") + "// note".length,
    };
    const current = answered(asked(state(doc), FIRST_SERIAL), FIRST_SERIAL, [warning]);

    const checks = checkDiagnostics(current);
    const unresolved = unresolvedDiagnostics(doc, { names: new Set(["missing"]), environment: "LOCAL" });

    expect(checks.map((diagnostic) => diagnostic.severity)).toEqual(["warning"]);
    expect(checks[0]?.message).toContain(warning.remedy);
    expect(unresolved).toHaveLength(1);
  });

  it("givenNoCheckKind_whenCreated_thenNoCheckRequestIsEmitted", () => {
    // `main.ts` asks only while the field says the text is stale; without `check` there is no field.
    const unchecked = EditorState.create({ doc: BROKEN });

    expect(checkIsStale(unchecked)).toBe(false);
    expect(checkIsStale(state(BROKEN))).toBe(true);
    expect(checkDiagnostics(unchecked)).toEqual([]);
  });

  it("givenAnAnsweredRequest_whenNothingIsTyped_thenNoNewRequestIsWorthAsking", () => {
    const current = answered(asked(state(BROKEN), FIRST_SERIAL), FIRST_SERIAL, [ERROR]);

    expect(checkIsStale(current)).toBe(false);
    expect(checkIsStale(current.update({ changes: { from: 0, insert: " " } }).state)).toBe(true);
  });

  it("givenTwoFindings_whenTheRowReads_thenItNamesTheFirstAndTheCount", () => {
    const later: CheckFinding = { ...ERROR, from: BROKEN.length - 1, to: BROKEN.length };
    const current = answered(asked(state(BROKEN), FIRST_SERIAL), FIRST_SERIAL, [later, ERROR]);

    expect(rowText(current)).toEqual({ where: "Line 3, column 3", message: ERROR.message, count: "1 of 2" });
  });
});
