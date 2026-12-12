/**
 * The names after `{{`: what the list offers at a position, and what an accept writes.
 */
import {
  type Completion,
  CompletionContext,
  type CompletionResult,
  type CompletionSource,
} from "@codemirror/autocomplete";
import { EditorState } from "@codemirror/state";
import { describe, expect, it } from "bun:test";

import { NO_NAMES, tokenOpenAt, type VariableNames } from "../src/model/variableCompletion.js";
import { jsonTemplate, setVariables } from "../src/ui/template.js";

const NAMES: VariableNames = {
  names: [
    { name: "greeting", scope: "environment", layer: "LOCAL" },
    { name: "greeting", scope: "globals", layer: "Globals" },
    { name: "mode", scope: "environment", layer: "LOCAL" },
    { name: "global_only", scope: "globals", layer: "Globals" },
  ],
  dynamic: ["$guid", "$timestamp"],
};

/** `|` marks the caret; the rest is the document. */
const CARET = "|";

interface Asked {
  readonly state: EditorState;
  readonly result: CompletionResult | null;
}

/** Through the template language's data with the names delivered as the page delivers them. */
function ask(marked: string, names: VariableNames = NAMES, explicit = false): Asked {
  const pos = marked.indexOf(CARET);
  const doc = marked.replace(CARET, "");
  const empty = EditorState.create({ doc, extensions: jsonTemplate() });
  const state = empty.update({ effects: setVariables.of(names) }).state;
  const [source] = state.languageDataAt<CompletionSource>("autocomplete", pos);
  if (source === undefined) throw new Error("the template language publishes no completion source");
  return { state, result: source(new CompletionContext(state, pos, explicit)) as CompletionResult | null };
}

function labels(result: CompletionResult | null): string[] {
  return result?.options.map((option) => option.label) ?? [];
}

function accept({ state, result }: Asked, label: string): string {
  if (result === null) throw new Error("nothing was offered");
  const option: Completion | undefined = result.options.find((candidate) => candidate.label === label);
  if (option === undefined || typeof option.apply !== "string") throw new Error(`${label} was not offered`);
  const to = result.to ?? state.selection.main.head;
  return state.update({ changes: { from: result.from, to, insert: option.apply } }).state.doc.toString();
}

describe("the names after double braces", () => {
  it("givenDoubleBraces_whenTyped_thenEveryPersistedNameIsOffered", () => {
    expect(labels(ask(`{"a": "{{|}}"}`).result)).toEqual(["greeting", "mode", "global_only"]);
  });

  it("givenAPrefixAfterBraces_whenTyped_thenTheListFiltersFromThePrefix", () => {
    // The list itself narrows the options by the text from `from` to the caret.
    expect(ask(`{"a": "{{ gr|}}"}`).result?.from).toBe(`{"a": "{{ `.length);
  });

  it("givenAShadowedName_whenOffered_thenItAppearsOnceWithTheWinningScope", () => {
    const greeting = ask(`{{|`).result?.options.filter((option) => option.label === "greeting") ?? [];
    expect(greeting.map((option) => option.detail)).toEqual(["environment"]);
  });

  it("givenADollar_whenTyped_thenOnlyDynamicNamesAreOffered", () => {
    expect(labels(ask(`{{$|}}`).result)).toEqual(["$guid", "$timestamp"]);
  });

  it("givenAnExplicitOpen_whenAsked_thenGeneratorsFollowThePersistedNames", () => {
    expect(labels(ask(`{{|}}`, NAMES, true).result)).toEqual([
      "greeting",
      "mode",
      "global_only",
      "$guid",
      "$timestamp",
    ]);
  });

  it("givenClosingBracesAfterTheCaret_whenAccepted_thenTheyAreNotDoubled", () => {
    expect(accept(ask(`{"a": {{|}}}`), "mode")).toBe(`{"a": {{mode}}}`);
  });

  it("givenNoClosingBraces_whenAccepted_thenTheyAreWritten", () => {
    expect(accept(ask(`{"a": {{mo|`), "mode")).toBe(`{"a": {{mode}}`);
  });

  it("givenANameBeingRetyped_whenAccepted_thenTheOldNameIsReplacedUpToTheBraces", () => {
    expect(accept(ask(`{{gr|eting}}`), "global_only")).toBe(`{{global_only}}`);
  });

  it("givenBracesInsideAComment_whenTyped_thenNothingIsOffered", () => {
    expect(ask(`// {{|}}\n{}`).result).toBeNull();
  });

  it("givenNoBraces_whenTyped_thenNothingIsOffered", () => {
    expect(ask(`{"a": gr|}`).result).toBeNull();
  });

  it("givenNoNamesYet_whenBracesAreTyped_thenTheSourceAnswersNull", () => {
    expect(ask(`{{|}}`, NO_NAMES).result).toBeNull();
  });

  it("givenATokenInAStringBeforeClosingObjects_whenAccepted_thenTheStringKeepsItsQuote", () => {
    expect(accept(ask(`{"a":{"b":"{{mo|"}}`), "mode")).toBe(`{"a":{"b":"{{mode}}"}}`);
  });

  it("givenBracesInsideAUrl_whenTyped_thenTheNamesAreOffered", () => {
    expect(labels(ask(`{"url": "http://{{|}}/path"}`).result)).toEqual(["greeting", "mode", "global_only"]);
  });

  it("givenAnOpenPersistedList_whenADollarIsTyped_thenTheListAsksAgain", () => {
    const validFor = ask(`{{|}}`).result?.validFor;
    if (typeof validFor !== "function") throw new Error("the result keeps no validFor test");
    const state = EditorState.create();
    expect(validFor("mo", 0, 0, state)).toBe(true);
    expect(validFor("$", 0, 0, state)).toBe(false);
  });
});

describe("whether a token is open at the caret", () => {
  function openAt(marked: string): boolean {
    const pos = marked.indexOf(CARET);
    const doc = marked.replace(CARET, "");
    return tokenOpenAt(EditorState.create({ doc, selection: { anchor: pos } }));
  }

  it("givenTheCaretAfterDoubleBraces_whenRead_thenATokenIsOpen", () => {
    expect(openAt(`{"a": "{{gr|}}"}`)).toBe(true);
  });

  it("givenTheCaretAfterAClosedToken_whenRead_thenNoTokenIsOpen", () => {
    expect(openAt(`{"a": "{{greeting}}|"}`)).toBe(false);
  });

  it("givenBracesInsideAComment_whenRead_thenNoTokenIsOpen", () => {
    expect(openAt(`// {{|\n{}`)).toBe(false);
  });
});
