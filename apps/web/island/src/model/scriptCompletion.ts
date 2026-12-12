/**
 * What the script editor offers after a name or a dot: pm's API, the two global libraries,
 * JavaScript's built-ins, the packages `require('…')` loads, and the variable names
 * `pm.environment.get('…')` and its siblings read. Pure: the context, the names and the tree come
 * in, a CodeMirror source goes out.
 *
 * The walk only follows a dotted path that starts at a known global, so it never guesses what a
 * user's own expression holds (record 121): `x.` and `a().` offer nothing, and lang-javascript's
 * own keyword and local-name completion carries on beside it.
 */
import type { Completion, CompletionContext, CompletionResult, CompletionSource } from "@codemirror/autocomplete";
import { syntaxTree } from "@codemirror/language";
import type { EditorState } from "@codemirror/state";
import type { SyntaxNode } from "@lezer/common";

import type { Scope } from "../types.js";

import { REQUIRABLE, ROOTS, visibleIn, type Member, type ScriptContext } from "./pmSurface.js";
import { NO_NAMES, type VariableNames } from "./variableCompletion.js";

// An identifier never starts with a digit, so `5|` and `0x1f|` are not a name to complete.
const PATH = /[A-Za-z_$][\w$]*(?:\.[\w$]*)*$/;
const VALID_FOR = /^[\w$]*$/;
const WORD_CHARACTER = /^[\w$]$/;
const PACKAGE_VALID_FOR = /^[\w\-./@]*$/;
const PATH_SEPARATOR = ".";
const QUOTE_WIDTH = 1;
const ESCAPE = "\\";
const WHITESPACE = /\s+/g;

const STRING = "String";
const ARGUMENTS = "ArgList";
const CALL = "CallExpression";
const OPEN_ARGUMENTS = "(";
// Text that is not an expression, and names being declared rather than read. `PropertyName` is
// not here: it is also the member after a dot, which is the point of the list.
const SKIPPED_NODES: ReadonlySet<string> = new Set([
  "LineComment",
  "BlockComment",
  "TemplateString",
  "RegExp",
  "VariableDefinition",
  "PropertyDefinition",
  "Label",
]);
const REQUIRE_CALLEES: ReadonlySet<string> = new Set(["require", "pm.require"]);

/**
 * `pm.variables` reads every layer, so its list is every persisted binding, by the scope that
 * wins. Names a run sets (`pm.variables.set`, data rows) exist only while it runs.
 */
const ANY_LAYER = "any";
type NameLayer = Scope | typeof ANY_LAYER;
const SCOPE_APIS: readonly (readonly [string, NameLayer])[] = [
  ["environment", "environment"],
  ["collectionVariables", "collection"],
  ["globals", "globals"],
  ["variables", ANY_LAYER],
];
const NAME_METHODS = ["get", "set", "has", "unset"] as const;
/**
 * The calls whose first argument is a variable's name, and the layer each reads (record 121).
 * `pm.iterationData` is not here: its names come from a data file the editor never sees.
 */
const NAME_CALLEES: ReadonlyMap<string, NameLayer> = new Map([
  ...SCOPE_APIS.flatMap(([api, layer]) => NAME_METHODS.map((method) => [`pm.${api}.${method}`, layer] as const)),
  ["postman.getEnvironmentVariable", "environment"],
  ["postman.setEnvironmentVariable", "environment"],
  ["postman.setGlobalVariable", "globals"],
]);
/** A name may hold anything a quote, a backslash or a line break would not end. */
const NAME_VALID_FOR = /^[^'"`\\\n]*$/;

const TYPE_OF = { method: "function", namespace: "namespace", property: "property" } as const;
const PACKAGE_TYPE = "module";
const PACKAGE_DETAIL = "package";
const PACKAGES: readonly QuotedEntry[] = REQUIRABLE.map((label) => ({ label, detail: PACKAGE_DETAIL }));
const VARIABLE_TYPE = "variable";

/** One row of a quoted argument's list. */
export interface QuotedEntry {
  readonly label: string;
  readonly detail: string;
}

/** The call a string is the first argument of, as its callee's text, or null. */
export function calleeOfArgument(state: EditorState, string: SyntaxNode): string | null {
  const args = string.parent;
  if (args?.name !== ARGUMENTS) return null;
  const opening = args.firstChild;
  if (opening?.name !== OPEN_ARGUMENTS || opening.nextSibling?.from !== string.from) return null;
  const call = args.parent;
  if (call?.name !== CALL) return null;
  const callee = call.firstChild;
  return callee === null ? null : state.sliceDoc(callee.from, callee.to).replace(WHITESPACE, "");
}

/** Whether a string's last quote closes it: an odd run of backslashes before it escapes it. */
function closes(text: string): boolean {
  if (text.length <= QUOTE_WIDTH || !text.endsWith(text.charAt(0))) return false;
  let escapes = 0;
  for (let at = text.length - QUOTE_WIDTH - 1; at > 0 && text.charAt(at) === ESCAPE; at -= 1) escapes += 1;
  return escapes % 2 === 0;
}

/** Where a string's text ends: before its closing quote, or at its end while it is open. */
function contentEnd(state: EditorState, string: SyntaxNode): number {
  return closes(state.sliceDoc(string.from, string.to)) ? string.to - QUOTE_WIDTH : string.to;
}

/** The end of the string whose text starts at `from`, read from the state at accept time. */
function endAt(state: EditorState, from: number): number {
  const string = syntaxTree(state).resolveInner(from, -1);
  return string.name === STRING ? Math.max(from, contentEnd(state, string)) : from;
}

/**
 * Inside a quoted first argument: the span from after the opening quote to the caret, and a
 * replace that runs to the closing quote, so accepting over `'lod|ash'` leaves one name. A caret
 * on or past the closing quote is outside the argument, and gets nothing.
 */
export function quotedArgument(
  context: CompletionContext,
  string: SyntaxNode,
  entries: readonly QuotedEntry[],
  type: string,
  validFor: RegExp,
): CompletionResult | null {
  const from = string.from + QUOTE_WIDTH;
  if (entries.length === 0 || context.pos < from || context.pos > contentEnd(context.state, string)) return null;
  // Text no row could be, an escape say, gets no list rather than one that cannot match.
  if (!validFor.test(context.state.sliceDoc(from, context.pos))) return null;
  return {
    from,
    to: context.pos,
    options: entries.map(({ label, detail }) => ({
      label,
      type,
      detail,
      // The list stays open while more is typed, so the closing quote is found again on accept.
      apply: (view, completion, applyFrom) =>
        view.dispatch(
          view.state.update({
            changes: { from: applyFrom, to: endAt(view.state, applyFrom), insert: completion.label },
            selection: { anchor: applyFrom + completion.label.length },
            userEvent: "input.complete",
          }),
        ),
    })),
    validFor,
  };
}

/**
 * The names a quoted first argument may take, by the layer its callee reads. Each row reads the
 * scope it comes from, as the template list does: a shadowed name has only its scope to show,
 * the engine sending no label for the layers under the winner.
 */
function namesIn(names: VariableNames, layer: NameLayer): QuotedEntry[] {
  if (layer === ANY_LAYER) return names.names.map(({ name, scope }) => ({ label: name, detail: scope }));
  return names.names
    .filter(({ scope, shadowed }) => scope === layer || (shadowed?.includes(layer) ?? false))
    .map(({ name }) => ({ label: name, detail: layer }));
}

function option(member: Member): Completion {
  return { label: member.label, type: TYPE_OF[member.kind], detail: member.detail, info: member.info };
}

/** The members a dotted path leads to, or null when it leaves the tree. */
function membersAt(path: readonly string[], context: ScriptContext): readonly Member[] | null {
  let members: readonly Member[] = ROOTS;
  for (const step of path) {
    const next = members.find((member) => member.label === step && visibleIn(member, context));
    if (next === undefined) return null;
    members = next.members ?? [];
  }
  return members;
}

export function scriptCompletions(context: ScriptContext | null, names: VariableNames = NO_NAMES): CompletionSource {
  return (completion: CompletionContext): CompletionResult | null => {
    if (context === null) return null;
    const node = syntaxTree(completion.state).resolveInner(completion.pos, -1);
    if (node.name === STRING) return inString(completion, node, names);
    if (SKIPPED_NODES.has(node.name)) return null;

    const match = completion.matchBefore(PATH);
    const start = match?.from ?? completion.pos;
    // `a().b`, `x[0].b` and `a?.b` start at an expression the tree cannot follow.
    const before = completion.state.sliceDoc(start - 1, start);
    if (before === PATH_SEPARATOR) return null;
    // Inside `5|` or `0x1f|` a name would be part of the literal.
    if (WORD_CHARACTER.test(before)) return null;
    if (match === null) return completion.explicit ? offer(ROOTS, completion.pos, context) : null;
    const parts = match.text.split(PATH_SEPARATOR);
    const typed = parts.pop() ?? "";
    const members = membersAt(parts, context);
    if (members === null) return null;
    return offer(members, completion.pos - typed.length, context);
  };
}

/** A string offers only as a known call's first argument: a package, or a variable's name. */
function inString(completion: CompletionContext, string: SyntaxNode, names: VariableNames): CompletionResult | null {
  const callee = calleeOfArgument(completion.state, string);
  if (callee === null) return null;
  if (REQUIRE_CALLEES.has(callee)) return quotedArgument(completion, string, PACKAGES, PACKAGE_TYPE, PACKAGE_VALID_FOR);
  const layer = NAME_CALLEES.get(callee);
  if (layer === undefined) return null;
  return quotedArgument(completion, string, namesIn(names, layer), VARIABLE_TYPE, NAME_VALID_FOR);
}

function offer(members: readonly Member[], from: number, context: ScriptContext): CompletionResult | null {
  const options = members.filter((member) => visibleIn(member, context)).map(option);
  return options.length === 0 ? null : { from, options, validFor: VALID_FOR };
}
