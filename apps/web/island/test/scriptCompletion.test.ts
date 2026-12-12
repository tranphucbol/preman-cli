/** What the script editor offers, read the way CodeMirror asks: a state, a caret, a source. */
import { CompletionContext, type CompletionResult, type CompletionSource } from "@codemirror/autocomplete";
import { ensureSyntaxTree } from "@codemirror/language";
import { EditorState } from "@codemirror/state";
import { describe, expect, it } from "bun:test";

import type { ScriptContext } from "../src/model/pmSurface.js";
import { scriptJavascript, scriptSource, setScriptContext } from "../src/ui/script.js";

const CARET = "|";
const PARSE_TIMEOUT_MS = 1000;

const HTTP_BEFORE: ScriptContext = { protocol: "http", phase: "before" };
const HTTP_AFTER: ScriptContext = { protocol: "http", phase: "after" };
const GRPC_BEFORE: ScriptContext = { protocol: "grpc", phase: "before" };

function stateOf(marked: string, context: ScriptContext | null): { state: EditorState; pos: number } {
  const pos = marked.indexOf(CARET);
  const base = EditorState.create({ doc: marked.replace(CARET, ""), extensions: scriptJavascript() });
  const state = context === null ? base : base.update({ effects: setScriptContext.of(context) }).state;
  ensureSyntaxTree(state, state.doc.length, PARSE_TIMEOUT_MS);
  return { state, pos };
}

/** The pm source alone, found in the language data so the test proves the language carries it. */
function pmSource(state: EditorState, pos: number): CompletionSource {
  if (!state.languageDataAt<CompletionSource>("autocomplete", pos).includes(scriptSource)) {
    throw new Error("the script language carries no pm completion source");
  }
  return scriptSource;
}

function ask(marked: string, context: ScriptContext | null, explicit = false): CompletionResult | null {
  const { state, pos } = stateOf(marked, context);
  return pmSource(state, pos)(new CompletionContext(state, pos, explicit)) as CompletionResult | null;
}

function expectAll(offered: readonly string[], wanted: readonly string[]): void {
  for (const label of wanted) expect(offered).toContain(label);
}

const labels = (result: CompletionResult | null): string[] => result?.options.map((option) => option.label) ?? [];

describe("pm's API in a script", () => {
  it("givenPmDot_whenCompleted_thenTheNamespacesAreOffered", () => {
    const offered = labels(ask("pm.|", HTTP_AFTER));
    expectAll(offered, ["environment", "variables", "request", "response", "test", "expect"]);
  });

  it("givenABeforeScript_whenPmDotIsCompleted_thenResponseIsNotOffered", () => {
    const offered = labels(ask("pm.|", HTTP_BEFORE));
    expect(offered).toContain("request");
    expect(offered).not.toContain("response");
  });

  it("givenAGrpcScript_whenPmRequestDotIsCompleted_thenMetadataAndMethodPathAreOffered", () => {
    const offered = labels(ask("pm.request.|", GRPC_BEFORE));
    expectAll(offered, ["metadata", "methodPath"]);
    expect(offered).not.toContain("headers");
  });

  it("givenAPartialMember_whenCompleted_thenTheListStartsAtTheMember", () => {
    const result = ask("pm.environment.ge|", HTTP_BEFORE);
    expect(result?.from).toBe("pm.environment.".length);
    expect(labels(result)).toContain("get");
  });

  it("givenNoContextYet_whenPmDotIsCompleted_thenNothingIsOffered", () => {
    expect(ask("pm.|", null)).toBeNull();
  });

  it("givenRequireQuote_whenCompleted_thenTheSandboxPackagesAreOffered", () => {
    const result = ask("const _l = require('lo|');", HTTP_BEFORE);
    expectAll(labels(result), ["lodash", "moment", "uuid", "csv-parse/lib/sync"]);
    expect(result?.from).toBe("const _l = require('".length);
  });

  it("givenAPackageBeingRetyped_whenAccepted_thenTheClosingQuoteIsKept", () => {
    const { state, pos } = stateOf("require('lo|dash')", HTTP_BEFORE);
    const result = pmSource(state, pos)(new CompletionContext(state, pos, false)) as CompletionResult;
    const moment = result.options.find((option) => option.label === "moment");
    let next = state;
    const view = { state, dispatch: (spec: { changes: unknown }) => (next = state.update(spec as never).state) };
    (moment?.apply as (view: unknown, completion: unknown, from: number, to: number) => void)(
      view,
      moment,
      result.from,
      pos,
    );
    expect(next.doc.toString()).toBe("require('moment')");
  });

  it("givenMoreTypedAfterTheListOpened_whenAccepted_thenTheClosingQuoteIsStillKept", () => {
    const { state, pos } = stateOf("require('lo|dash')", HTTP_BEFORE);
    const result = pmSource(state, pos)(new CompletionContext(state, pos, false)) as CompletionResult;
    const moment = result.options.find((option) => option.label === "moment");
    const typed = state.update({ changes: { from: pos, insert: "m" } }).state;
    ensureSyntaxTree(typed, typed.doc.length, PARSE_TIMEOUT_MS);
    let next = typed;
    const view = { state: typed, dispatch: (spec: { changes: unknown }) => (next = typed.update(spec as never).state) };
    (moment?.apply as (view: unknown, completion: unknown, from: number, to: number) => void)(
      view,
      moment,
      result.from,
      pos + 1,
    );
    expect(next.doc.toString()).toBe("require('moment')");
  });

  it("givenACaretAfterTheClosingQuote_whenCompleted_thenNoPackagesAreOffered", () => {
    expect(ask("require('lodash'|)", HTTP_BEFORE)).toBeNull();
    expect(ask("require('lodash'|)", HTTP_BEFORE, true)).toBeNull();
  });

  it("givenAString_whenCompleted_thenPmMembersAreNotOffered", () => {
    expect(ask("const s = 'pm.|';", HTTP_AFTER)).toBeNull();
    expect(ask("pm.test('pm.|', () => {});", HTTP_AFTER)).toBeNull();
  });

  it("givenAComment_whenCompleted_thenPmMembersAreNotOffered", () => {
    expect(ask("// pm.|", HTTP_AFTER)).toBeNull();
  });

  it("givenJsonDot_whenCompleted_thenParseAndStringifyAreOffered", () => {
    expectAll(labels(ask("JSON.|", HTTP_AFTER)), ["parse", "stringify"]);
  });

  it("givenAnUnknownReceiver_whenDotIsCompleted_thenNoBuiltinMembersAreOffered", () => {
    expect(ask("const body = {}; body.|", HTTP_AFTER)).toBeNull();
    expect(ask("pm.response.json().|", HTTP_AFTER)).toBeNull();
  });

  it("givenAnUnknownReceiver_whenTheListIsAskedFor_thenNoGlobalsAreOffered", () => {
    expect(ask("a().|", HTTP_AFTER, true)).toBeNull();
    expect(ask("const x = 5|", HTTP_AFTER, true)).toBeNull();
  });

  it("givenANumberLiteral_whenTyped_thenNothingIsOffered", () => {
    expect(ask("const x = 5|", HTTP_AFTER)).toBeNull();
    expect(ask("const x = 0x1f|", HTTP_AFTER)).toBeNull();
  });

  it("givenARegexOrADeclaredName_whenTyped_thenNothingIsOffered", () => {
    expect(ask("const r = /pm.|/;", HTTP_AFTER)).toBeNull();
    expect(ask("const o = { Ma|: 1 };", HTTP_AFTER)).toBeNull();
    expect(ask("const Ob|", HTTP_AFTER)).toBeNull();
  });

  it("givenANewContext_whenPmDotIsCompleted_thenTheNewPhaseIsOffered", () => {
    const { state, pos } = stateOf("pm.|", HTTP_BEFORE);
    const after = state.update({ effects: setScriptContext.of(HTTP_AFTER) }).state;
    const result = pmSource(after, pos)(new CompletionContext(after, pos, false)) as CompletionResult | null;
    expect(labels(result)).toContain("response");
  });

  it("givenALibraryGlobal_whenDotIsCompleted_thenItsMembersAreOffered", () => {
    expectAll(labels(ask("CryptoJS.enc.|", HTTP_BEFORE)), ["Base64", "Hex", "Utf8"]);
  });

  it("givenABareWord_whenTyped_thenTheGlobalsThatStartWithItAreOffered", () => {
    const result = ask("p|", HTTP_BEFORE);
    expect(result?.from).toBe(0);
    expectAll(labels(result), ["pm", "postman"]);
  });
});
