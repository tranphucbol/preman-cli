/**
 * What the list offers after `{{` in an editor that holds a template (record 121).
 *
 * The names are the engine's answer, handed in whole: the page asked `Variables` for the active
 * request and environment and `DynamicVariables` for the generators, and this module only filters
 * by position. Names and scopes, never values: a list that opened on a secret would show it to
 * whoever is looking at the screen.
 *
 * Pure, so a test with no DOM builds a `CompletionContext` over an `EditorState` and reads the
 * answer, the way `fql.test.ts` does.
 */
import type { Completion, CompletionContext, CompletionResult, CompletionSource } from "@codemirror/autocomplete";
import type { EditorState } from "@codemirror/state";

import type { Scope } from "../types.js";

import { commentRanges } from "./comments.js";

export interface VariableName {
  readonly name: string;
  /** The layer whose value a `{{name}}` resolves to. */
  readonly scope: Scope;
  /** That layer's label: the environment's or collection's name, or the globals label. */
  readonly layer: string;
  /** The scopes that also hold the name under the winner; absent when none does. */
  readonly shadowed?: readonly Scope[];
}

export interface VariableNames {
  /** One entry per name, the winning layer's. */
  readonly names: readonly VariableName[];
  /** Every generator the engine runs, `$` included. */
  readonly dynamic: readonly string[];
}

export const NO_NAMES: VariableNames = { names: [], dynamic: [] };

/**
 * An open token before the caret on its line: the braces, any spaces, and what was typed since.
 * Line-bound for the reason `tokenClicks` is: a token across a line break is not one anybody meant.
 */
const OPEN_TOKEN = /\{\{\s*[^{}]*$/;
/** The typed part of `OPEN_TOKEN`: what the list filters by and what an accept replaces. */
const TYPED = /[^{}\s][^{}]*$|$/;
/**
 * What may still follow the caret inside a token the user is editing, up to its closing braces. A
 * quote ends the search: in `{"a":{"b":"{{mo"}}` the braces after the quote close objects, and
 * taking them for the token's would swallow the string's closing quote.
 */
const REST_OF_TOKEN = /^[^{}"]*?\s*\}\}/;
/** The list stays open, and keeps filtering locally, while the typed part holds no brace. */
const VALID_FOR = /^[^{}]*$/;

const CLOSE = "}}";
const CLOSE_LENGTH = CLOSE.length;
/** `vars/dynamic` decides what a dynamic name is by this prefix, and so does this. */
const DYNAMIC_PREFIX = "$";

/** The persisted names sort above the generators when an explicit open shows both. */
const PERSISTED_BOOST = 1;
const DYNAMIC_BOOST = 0;
const DYNAMIC_DETAIL = "dynamic";
const VARIABLE_TYPE = "variable";

/**
 * Whether the caret sits in an open token: the names can arrive after the `{{` that wanted them,
 * and the list only asks on input, so the arrival opens it itself.
 */
export function tokenOpenAt(state: EditorState): boolean {
  return tokenOpenBefore(state, state.selection.main.head);
}

/** Whether `pos` sits in an open token, outside a comment: where only a variable name belongs. */
export function tokenOpenBefore(state: EditorState, pos: number): boolean {
  const line = state.doc.lineAt(pos);
  return OPEN_TOKEN.test(line.text.slice(0, pos - line.from)) && !insideComment(state.doc.toString(), pos);
}

export function insideComment(text: string, pos: number): boolean {
  return commentRanges(text).some((range) => range.from < pos && pos <= range.to);
}

function persisted(names: readonly VariableName[]): Completion[] {
  const seen = new Set<string>();
  const options: Completion[] = [];
  for (const entry of names) {
    if (seen.has(entry.name)) continue;
    seen.add(entry.name);
    options.push({ label: entry.name, detail: entry.scope, type: VARIABLE_TYPE, boost: PERSISTED_BOOST });
  }
  return options;
}

function generators(dynamic: readonly string[]): Completion[] {
  return dynamic.map((name) => ({ label: name, detail: DYNAMIC_DETAIL, type: VARIABLE_TYPE, boost: DYNAMIC_BOOST }));
}

/**
 * The source for one set of names.
 *
 * Accepting writes the name and its closing braces, or only the name when the braces are already
 * there: `closeBrackets` turns `{{` into `{{}}` as it is typed, so the common accept lands between
 * them, and a name being retyped inside a closed token replaces the old name up to its braces.
 */
export function variableCompletions(names: VariableNames): CompletionSource {
  return (context: CompletionContext): CompletionResult | null => {
    if (names.names.length === 0 && names.dynamic.length === 0) return null;
    const open = context.matchBefore(OPEN_TOKEN);
    if (open === null) return null;
    const typed = TYPED.exec(open.text);
    const from = typed === null ? context.pos : open.from + typed.index;
    const fragment = context.state.sliceDoc(from, context.pos);
    if (insideComment(context.state.doc.toString(), context.pos)) return null;

    const line = context.state.doc.lineAt(context.pos);
    const rest = REST_OF_TOKEN.exec(line.text.slice(context.pos - line.from));
    const to = rest === null ? context.pos : context.pos + rest[0].length - CLOSE_LENGTH;
    const closing = rest === null ? CLOSE : "";

    const dynamicOnly = fragment.startsWith(DYNAMIC_PREFIX);
    const offered = dynamicOnly
      ? generators(names.dynamic)
      : context.explicit
        ? [...persisted(names.names), ...generators(names.dynamic)]
        : persisted(names.names);
    if (offered.length === 0) return null;

    return {
      from,
      to,
      options: offered.map((option) => ({ ...option, apply: option.label + closing })),
      // A `$` typed into an open list changes which names apply, so it asks again rather than
      // filtering the persisted names down to nothing.
      validFor: (text) => VALID_FOR.test(text) && text.startsWith(DYNAMIC_PREFIX) === dynamicOnly,
    };
  };
}
