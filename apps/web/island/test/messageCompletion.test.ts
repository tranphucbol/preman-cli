/**
 * The fields and values in a gRPC message: what the list offers at a position, and what an accept
 * writes. The shape is built by hand in the engine's wire form.
 */
import {
  type Completion,
  CompletionContext,
  type CompletionResult,
  type CompletionSource,
} from "@codemirror/autocomplete";
import { ensureSyntaxTree } from "@codemirror/language";
import { EditorState, type TransactionSpec } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";
import { describe, expect, it } from "bun:test";

import type { MessageShape } from "../src/model/messageCompletion.js";
import { jsonTemplate, setMessageShape } from "../src/ui/template.js";

const SHAPE: MessageShape = {
  root: "test.echo.EchoRequest",
  messages: {
    "test.echo.EchoRequest": {
      fields: [
        { key: "text", kind: "string", repeated: false, map: false },
        { key: "amount", kind: "int64", repeated: false, map: false },
        {
          key: "mode",
          kind: "enum",
          repeated: false,
          map: false,
          values: ["MODE_UNSPECIFIED", "SUCCEED", "BUSINESS_FAIL"],
        },
        { key: "meta", kind: "message", repeated: false, map: false, message: "test.echo.Meta" },
        { key: "items", kind: "message", repeated: true, map: false, message: "test.echo.Item" },
        { key: "labels", kind: "message", repeated: false, map: true },
        { key: "leaf", kind: "string", repeated: false, map: false, oneof: "pick" },
        { key: "branch", kind: "int64", repeated: false, map: false, oneof: "pick" },
        { key: "verbose", kind: "bool", repeated: false, map: false },
      ],
    },
    "test.echo.Meta": {
      fields: [
        { key: "source", kind: "string", repeated: false, map: false },
        { key: "tags", kind: "string", repeated: true, map: false },
        { key: "flags", kind: "enum", repeated: true, map: false, values: ["FAST", "SLOW"] },
      ],
    },
    "test.echo.Item": {
      fields: [
        { key: "sku", kind: "string", repeated: false, map: false },
        { key: "quantity", kind: "number", repeated: false, map: false },
      ],
    },
  },
  warnings: [],
};

const ROOT_KEYS = ["amount", "branch", "items", "labels", "leaf", "meta", "mode", "text", "verbose"];

/** `|` marks the caret; the rest is the document. */
const CARET = "|";
/** Long enough for any document here to be parsed to the end. */
const PARSE_TIMEOUT_MS = 5000;

interface Asked {
  readonly state: EditorState;
  readonly result: CompletionResult | null;
}

function stateOf(marked: string, shape: MessageShape | null): { state: EditorState; pos: number } {
  const pos = marked.indexOf(CARET);
  const doc = marked.replace(CARET, "");
  const empty = EditorState.create({ doc, selection: { anchor: pos }, extensions: jsonTemplate() });
  const state = empty.update({ effects: setMessageShape.of(shape) }).state;
  ensureSyntaxTree(state, state.doc.length, PARSE_TIMEOUT_MS);
  return { state, pos };
}

/** Every source the template language publishes, the way the list asks them. */
function ask(marked: string, explicit = false, shape: MessageShape | null = SHAPE): Asked {
  const { state, pos } = stateOf(marked, shape);
  const sources = state.languageDataAt<CompletionSource>("autocomplete", pos);
  const context = new CompletionContext(state, pos, explicit);
  for (const source of sources) {
    const result = source(context) as CompletionResult | null;
    if (result !== null) return { state, result };
  }
  return { state, result: null };
}

function labels(result: CompletionResult | null): string[] {
  return (result?.options.map((option) => option.label) ?? []).sort();
}

/** What accepting `label` leaves, `|` marking where the caret lands. */
function accept({ state, result }: Asked, label: string): string {
  if (result === null) throw new Error("nothing was offered");
  const option: Completion | undefined = result.options.find((candidate) => candidate.label === label);
  if (option === undefined || typeof option.apply !== "function") throw new Error(`${label} was not offered`);
  let after = state;
  // Accepting reads the view's state and dispatches to it, and nothing else of a view.
  const view = { state, dispatch: (spec: TransactionSpec) => (after = state.update(spec).state) };
  option.apply(view as unknown as EditorView, option, result.from, result.to ?? state.selection.main.head);
  const doc = after.doc.toString();
  const head = after.selection.main.head;
  return doc.slice(0, head) + CARET + doc.slice(head);
}

describe("the fields of a gRPC message", () => {
  it("givenAnEmptyObject_whenCompleted_thenEveryRootFieldIsOffered", () => {
    expect(labels(ask(`{"|"}`).result)).toEqual(ROOT_KEYS);
    expect(labels(ask(`{\n  |\n}`, true).result)).toEqual(ROOT_KEYS);
  });

  it("givenAFieldAlreadyPresent_whenCompleted_thenItIsLeftOut", () => {
    const offered = labels(ask(`{\n  "text": "hi",\n  "mode": "SUCCEED",\n  "|"\n}`).result);
    expect(offered).not.toContain("text");
    expect(offered).not.toContain("mode");
    expect(offered).toContain("amount");
  });

  it("givenANestedObject_whenCompleted_thenTheNestedMessagesFieldsAreOffered", () => {
    expect(labels(ask(`{\n  "meta": {\n    "|"\n  }\n}`).result)).toEqual(["flags", "source", "tags"]);
  });

  it("givenAnElementOfARepeatedMessage_whenCompleted_thenTheElementsFieldsAreOffered", () => {
    expect(labels(ask(`{\n  "items": [\n    {\n      "sku": "a",\n      "|"\n    }\n  ]\n}`).result)).toEqual([
      "quantity",
    ]);
  });

  it("givenAMapField_whenCompletedInside_thenNothingIsOffered", () => {
    expect(ask(`{\n  "labels": {\n    "|"\n  }\n}`).result).toBeNull();
  });

  it("givenAnEnumValue_whenCompleted_thenTheValueNamesAreOffered", () => {
    expect(labels(ask(`{\n  "mode": "|"\n}`).result)).toEqual(["BUSINESS_FAIL", "MODE_UNSPECIFIED", "SUCCEED"]);
  });

  it("givenAnElementOfARepeatedEnum_whenCompleted_thenTheValueNamesAreOffered", () => {
    expect(labels(ask(`{"meta": {"flags": ["|"]}}`).result)).toEqual(["FAST", "SLOW"]);
    expect(ask(`{"meta": {"flags": "|"}}`).result).toBeNull();
  });

  it("givenABoolValue_whenCompleted_thenTrueAndFalseAreOffered", () => {
    expect(labels(ask(`{"verbose": t|}`).result)).toEqual(["false", "true"]);
  });

  it("givenATokenInTheBody_whenCompleted_thenTheTreeStillFindsThePath", () => {
    const offered = labels(
      ask(`{\n  "text": {{greeting}},\n  "meta": {\n    "source": "{{trans_id}}",\n    "|"\n  }\n}`).result,
    );
    expect(offered).toEqual(["flags", "tags"]);
  });

  it("givenAOneofMemberPresent_whenCompleted_thenItsSiblingsAreLeftOut", () => {
    const offered = labels(ask(`{\n  "leaf": "x",\n  "|"\n}`).result);
    expect(offered).not.toContain("leaf");
    expect(offered).not.toContain("branch");
    expect(offered).toContain("text");
  });

  it("givenAnOpenToken_whenTyped_thenNoFieldIsOffered", () => {
    expect(ask(`{"text": "{{gr|"}`).result).toBeNull();
  });

  it("givenAComment_whenTypedIn_thenNothingIsOffered", () => {
    expect(ask(`{\n  // "|"\n}`).result).toBeNull();
  });

  it("givenNoShape_whenCompleted_thenTheSourceAnswersNull", () => {
    expect(ask(`{"|"}`, false, null).result).toBeNull();
  });

  it("givenAFreshLine_whenNothingIsTyped_thenTheListWaitsForAKeystroke", () => {
    expect(ask(`{\n  "text": "hi",\n  |\n}`).result).toBeNull();
  });
});

describe("what accepting a field writes", () => {
  it("givenAQuotedPrefix_whenAStringFieldIsAccepted_thenTheCaretLandsInItsValue", () => {
    expect(accept(ask(`{"te|"}`), "text")).toBe(`{"text": "|"}`);
  });

  it("givenABarePrefix_whenAMessageFieldIsAccepted_thenItIsQuotedAndOpened", () => {
    expect(accept(ask(`{me|}`), "meta")).toBe(`{"meta": {|}}`);
  });

  it("givenAKeyThatHasAValue_whenRenamed_thenOnlyTheKeyIsWritten", () => {
    expect(accept(ask(`{"am|": 5}`), "amount")).toBe(`{"amount"|: 5}`);
  });

  it("givenAnEnumField_whenAccepted_thenItsFirstValueIsWritten", () => {
    expect(accept(ask(`{"mo|"}`), "mode")).toBe(`{"mode": "MODE_UNSPECIFIED"|}`);
  });

  it("givenAnInt64AndARepeatedField_whenAccepted_thenTheirDefaultsAreWhatSendReads", () => {
    expect(accept(ask(`{"amo|"}`), "amount")).toBe(`{"amount": "0"|}`);
    expect(accept(ask(`{"ite|"}`), "items")).toBe(`{"items": [|]}`);
  });

  it("givenABoolAndANumberField_whenAccepted_thenTheirZeroValuesAreWritten", () => {
    expect(accept(ask(`{"verb|"}`), "verbose")).toBe(`{"verbose": false|}`);
    expect(accept(ask(`{"items": [{"qua|"}]}`), "quantity")).toBe(`{"items": [{"quantity": 0|}]}`);
  });

  it("givenAMapField_whenAccepted_thenAnObjectIsOpenedForItsEntries", () => {
    expect(accept(ask(`{"lab|"}`), "labels")).toBe(`{"labels": {|}}`);
  });

  it("givenAColonOnTheNextLine_whenAKeyIsAccepted_thenOnlyTheKeyIsWritten", () => {
    expect(accept(ask(`{"am|"\n  : 5}`), "amount")).toBe(`{"amount"|\n  : 5}`);
  });

  it("givenAnEnumValue_whenAccepted_thenItIsQuotedOnce", () => {
    expect(accept(ask(`{"mode": "SU|"}`), "SUCCEED")).toBe(`{"mode": "SUCCEED"|}`);
    expect(accept(ask(`{"mode": BU|}`), "BUSINESS_FAIL")).toBe(`{"mode": "BUSINESS_FAIL"|}`);
  });
});
