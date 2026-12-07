/**
 * The FQL editor: its function menu offers what the engine runs, no more and no fewer.
 */
import { CompletionContext } from "@codemirror/autocomplete";
import { EditorState } from "@codemirror/state";
import { describe, expect, it } from "bun:test";

import { FUNCTIONS } from "../../../../crates/preman-scripts/js/src/fql.js";
import { FQL_FUNCTIONS, fqlCompletions } from "../src/ui/fql.js";

function complete(doc: string, explicit = false) {
  const state = EditorState.create({ doc });
  return fqlCompletions(new CompletionContext(state, doc.length, explicit));
}

describe("the FQL function menu", () => {
  it("given the engine's functions, when the menu lists its own, then they are the same", () => {
    expect(Object.keys(FQL_FUNCTIONS).sort()).toEqual([...FUNCTIONS].sort());
  });

  it("given a dollar typed, when the menu opens, then each entry inserts a call", () => {
    const result = complete("$su");
    expect(result?.from).toBe(0);
    const sum = result?.options.find((option) => option.label === "$sum");
    expect(sum?.detail).toBe("(array)");
  });

  it("given a plain word, when typed, then the menu stays shut", () => {
    expect(complete("amount")).toBeNull();
  });
});
