/**
 * What the script editor offers after a name or a dot: pm's API, the two global libraries,
 * JavaScript's built-ins, and the packages `require('…')` loads. Pure: the context and the tree
 * come in, a CodeMirror source goes out.
 *
 * The walk only follows a dotted path that starts at a known global, so it never guesses what a
 * user's own expression holds (record 117): `x.` and `a().` offer nothing, and lang-javascript's
 * own keyword and local-name completion carries on beside it.
 */
import type { Completion, CompletionContext, CompletionResult, CompletionSource } from "@codemirror/autocomplete";
import { syntaxTree } from "@codemirror/language";
import type { EditorState } from "@codemirror/state";
import type { SyntaxNode } from "@lezer/common";

import { REQUIRABLE, ROOTS, visibleIn, type Member, type ScriptContext } from "./pmSurface.js";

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

const TYPE_OF = { method: "function", namespace: "namespace", property: "property" } as const;
const PACKAGE_TYPE = "module";
const PACKAGE_DETAIL = "package";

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
  return string.name === STRING ? Math.max(from, contentEnd(state, string)) : state.selection.main.head;
}

/**
 * Inside a quoted first argument: the span from after the opening quote to the caret, and a
 * replace that runs to the closing quote, so accepting over `'lod|ash'` leaves one name. A caret
 * on or past the closing quote is outside the argument, and gets nothing.
 */
export function quotedArgument(
  context: CompletionContext,
  string: SyntaxNode,
  labels: readonly string[],
  type: string,
  detail: string,
): CompletionResult | null {
  const from = string.from + QUOTE_WIDTH;
  if (context.pos < from || context.pos > contentEnd(context.state, string)) return null;
  return {
    from,
    to: context.pos,
    options: labels.map((label) => ({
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
    validFor: PACKAGE_VALID_FOR,
  };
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

export function scriptCompletions(context: ScriptContext | null): CompletionSource {
  return (completion: CompletionContext): CompletionResult | null => {
    if (context === null) return null;
    const node = syntaxTree(completion.state).resolveInner(completion.pos, -1);
    if (node.name === STRING) {
      const callee = calleeOfArgument(completion.state, node);
      return callee !== null && REQUIRE_CALLEES.has(callee)
        ? quotedArgument(completion, node, REQUIRABLE, PACKAGE_TYPE, PACKAGE_DETAIL)
        : null;
    }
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

function offer(members: readonly Member[], from: number, context: ScriptContext): CompletionResult | null {
  const options = members.filter((member) => visibleIn(member, context)).map(option);
  return options.length === 0 ? null : { from, options, validFor: VALID_FOR };
}
