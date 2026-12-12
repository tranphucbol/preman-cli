/**
 * What the list offers in a gRPC message: the fields of the message at the caret, and the values of
 * an enum or a bool (record 117).
 *
 * The shape is the engine's answer, handed in whole: `MessageShape` walks the request's input
 * message from the same descriptors Send encodes with, so a key offered here is a key Send reads.
 * This module only finds where the caret is in the JSON and looks that path up.
 *
 * Where the caret is comes from two reads. The character before the word being typed says what the
 * position is: after `{` or `,` a key, after `:` a value, after `[` an element. The syntax tree at
 * that character says whose: the punctuation's parent is the object, property or array it belongs
 * to, and the property names above it are the path. The word itself is never asked of the tree,
 * because a half-typed key is an error node there and an error node has no parent worth reading.
 *
 * Pure, so a test with no DOM builds a `CompletionContext` over an `EditorState` and reads the
 * answer, the way `variableCompletion.test.ts` does.
 */
import {
  type Completion,
  type CompletionContext,
  type CompletionResult,
  type CompletionSource,
  pickedCompletion,
} from "@codemirror/autocomplete";
import { syntaxTree } from "@codemirror/language";
import type { EditorState } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";
import type { SyntaxNode } from "@lezer/common";

import { insideComment, tokenOpenBefore } from "./variableCompletion.js";

/** As `crates/preman-protocol/src/engine.rs` serialises it; kept in step by hand. */
export type FieldKind = "string" | "bytes" | "bool" | "number" | "int64" | "message" | "enum";

export interface FieldShape {
  readonly key: string;
  readonly kind: FieldKind;
  readonly repeated: boolean;
  readonly map: boolean;
  /** The message's full name, for a message field that is not a map. */
  readonly message?: string;
  /** An enum's value names, in declaration order. */
  readonly values?: readonly string[];
  /** The real oneof the field belongs to; a proto3 `optional` names none. */
  readonly oneof?: string;
}

export interface MessageShape {
  readonly root: string;
  readonly messages: Readonly<Record<string, { readonly fields: readonly FieldShape[] }>>;
  readonly warnings: readonly string[];
}

/** A key or a value being typed, with the quote that opened it if there is one. */
const WORD = /"?[\w$.-]*/;
/** What the list keeps filtering by locally once open. */
const VALID_FOR = /^[\w$.-]*$/;
/** The rest of the word after the caret, its closing quote included, which an accept replaces. */
const REST_OF_WORD = /^[\w$.-]*"?/;
/** The first character after the accepted word, past spaces: a `:` means the value is there. */
const NEXT_CHARACTER = /^\s*(\S?)/;
/** How far either side of the caret the punctuation search and the lookahead read. */
const LOOK = 256;

const QUOTE = '"';
const COLON = ":";
const OPEN_OBJECT = "{";
const OPEN_ARRAY = "[";
const COMMA = ",";
const OBJECT = "Object";
const ARRAY = "Array";
const PROPERTY = "Property";
const PROPERTY_NAME = "PropertyName";
const BOOLS = ["true", "false"] as const;
const FIELD_TYPE = "property";
const VALUE_TYPE = "enum";
const REPEATED = "repeated";
const MAP = "map";

/** The defaults a key's accept writes after it, and the ones the caret lands inside. */
const DEFAULT_OBJECT = "{}";
const DEFAULT_ARRAY = "[]";
const DEFAULT_STRING = '""';
const DEFAULT_NUMBER = "0";
/** Send's JSON reads a 64-bit integer from a string, as proto3's JSON mapping writes one. */
const DEFAULT_INT64 = '"0"';
const DEFAULT_BOOL = "false";
const OPENS_INSIDE: ReadonlySet<string> = new Set([DEFAULT_OBJECT, DEFAULT_ARRAY, DEFAULT_STRING]);
/** The one closing character of those, which the caret lands before. */
const CLOSER_WIDTH = 1;

type Position =
  | { readonly kind: "key"; readonly object: SyntaxNode }
  | { readonly kind: "value"; readonly property: SyntaxNode }
  | { readonly kind: "element"; readonly array: SyntaxNode };

/** The source for one shape. */
export function messageCompletions(shape: MessageShape | null): CompletionSource {
  return (context: CompletionContext): CompletionResult | null => {
    if (shape === null) return null;
    const { state, pos } = context;
    const word = context.matchBefore(WORD);
    const wordFrom = word === null ? pos : word.from;
    const quoted = word !== null && word.text.startsWith(QUOTE);
    if (!context.explicit && wordFrom === pos) return null;
    // Last of the refusals: the comment scan reads the whole document.
    if (tokenOpenBefore(state, pos) || insideComment(state.doc.toString(), pos)) return null;

    const position = positionBefore(state, wordFrom);
    if (position === null) return null;
    const options =
      position.kind === "key" ? keyOptions(state, shape, position.object, pos) : valueOptions(state, shape, position);
    if (options === null || options.length === 0) return null;
    return { from: quoted ? wordFrom + QUOTE.length : wordFrom, to: pos, options, validFor: VALID_FOR };
  };
}

function positionBefore(state: EditorState, from: number): Position | null {
  const at = punctuationBefore(state, from);
  if (at === null) return null;
  const character = state.sliceDoc(at, at + 1);
  const parent = syntaxTree(state).resolveInner(at, 1).parent;
  if (parent === null) return null;
  if (character === OPEN_OBJECT && parent.name === OBJECT) return { kind: "key", object: parent };
  if (character === COLON && parent.name === PROPERTY) return { kind: "value", property: parent };
  if (character === OPEN_ARRAY && parent.name === ARRAY) return { kind: "element", array: parent };
  if (character === COMMA && parent.name === OBJECT) return { kind: "key", object: parent };
  if (character === COMMA && parent.name === ARRAY) return { kind: "element", array: parent };
  return null;
}

/** The last character before `from` that is not white space, across lines. */
function punctuationBefore(state: EditorState, from: number): number | null {
  let end = from;
  while (end > 0) {
    const start = Math.max(0, end - LOOK);
    const text = state.sliceDoc(start, end);
    const trimmed = text.trimEnd();
    if (trimmed.length > 0) return start + trimmed.length - 1;
    end = start;
  }
  return null;
}

function pathOf(state: EditorState, node: SyntaxNode): string[] | null {
  const keys: string[] = [];
  for (let current: SyntaxNode | null = node; current !== null; current = current.parent) {
    if (current.parent === null) return keys;
    if (current.name === OBJECT || current.name === ARRAY) continue;
    if (current.name !== PROPERTY) return null;
    const name = current.getChild(PROPERTY_NAME);
    if (name === null) return null;
    keys.unshift(unquote(state.sliceDoc(name.from, name.to)));
  }
  return null;
}

function unquote(text: string): string {
  const open = text.startsWith(QUOTE) ? QUOTE.length : 0;
  const close = text.length > open && text.endsWith(QUOTE) ? QUOTE.length : 0;
  return text.slice(open, text.length - close);
}

/** The message a path of keys leads to, stepping only through message fields that are not maps. */
function messageAt(shape: MessageShape, path: readonly string[]): string | null {
  let message = shape.root;
  for (const key of path) {
    const field = fieldOf(shape, message, key);
    if (field === undefined || field.kind !== "message" || field.map || field.message === undefined) return null;
    message = field.message;
  }
  return message;
}

function fieldOf(shape: MessageShape, message: string, key: string): FieldShape | undefined {
  return shape.messages[message]?.fields.find((field) => field.key === key);
}

function keyOptions(state: EditorState, shape: MessageShape, object: SyntaxNode, pos: number): Completion[] | null {
  const path = pathOf(state, object);
  if (path === null) return null;
  const message = messageAt(shape, path);
  if (message === null) return null;
  const fields = shape.messages[message]?.fields ?? [];

  const present = new Set<string>();
  for (const property of object.getChildren(PROPERTY)) {
    if (property.from <= pos && pos <= property.to) continue;
    const name = property.getChild(PROPERTY_NAME);
    if (name !== null) present.add(unquote(state.sliceDoc(name.from, name.to)));
  }
  const chosen = new Set(
    fields.filter((field) => present.has(field.key) && field.oneof !== undefined).map((field) => field.oneof),
  );
  return fields
    .filter((field) => !present.has(field.key) && (field.oneof === undefined || !chosen.has(field.oneof)))
    .map((field) => ({ label: field.key, detail: detailOf(field), type: FIELD_TYPE, apply: applyKey(field) }));
}

function valueOptions(state: EditorState, shape: MessageShape, position: Position): Completion[] | null {
  const property =
    position.kind === "value" ? position.property : position.kind === "element" ? position.array.parent : null;
  if (property === null || property.name !== PROPERTY) return null;
  const path = pathOf(state, property);
  const key = path?.at(-1);
  if (path === null || key === undefined) return null;
  const message = messageAt(shape, path.slice(0, -1));
  if (message === null) return null;
  const field = fieldOf(shape, message, key);
  // A repeated field's value is an array: its names belong to the elements, not to the key.
  if (field === undefined || field.map || field.repeated !== (position.kind === "element")) return null;
  return wordsOf(field).map((text) => ({ label: unquote(text), type: VALUE_TYPE, apply: applyValue(text) }));
}

/** What a value of the field may be written as, when that is a short list. */
function wordsOf(field: FieldShape): readonly string[] {
  if (field.kind === "enum") return (field.values ?? []).map((name) => QUOTE + name + QUOTE);
  if (field.kind === "bool") return BOOLS;
  return [];
}

function detailOf(field: FieldShape): string {
  if (field.map) return MAP;
  const kind = field.kind === "message" && field.message !== undefined ? shortName(field.message) : field.kind;
  return field.repeated ? `${REPEATED} ${kind}` : kind;
}

function shortName(fullName: string): string {
  return fullName.slice(fullName.lastIndexOf(".") + 1);
}

function defaultOf(field: FieldShape): string {
  if (field.map || (field.kind === "message" && !field.repeated)) return DEFAULT_OBJECT;
  if (field.repeated) return DEFAULT_ARRAY;
  switch (field.kind) {
    case "string":
    case "bytes":
      return DEFAULT_STRING;
    case "number":
      return DEFAULT_NUMBER;
    case "int64":
      return DEFAULT_INT64;
    case "bool":
      return DEFAULT_BOOL;
    case "enum":
      return field.values !== undefined && field.values.length > 0 ? QUOTE + field.values[0] + QUOTE : DEFAULT_STRING;
    case "message":
      return DEFAULT_OBJECT;
  }
}

/**
 * The span an accept replaces: back over the word's opening quote, forward over the rest of the
 * word and the closing quote `closeBrackets` put there when the opening one was typed.
 */
function replaced(view: EditorView, from: number, to: number): { start: number; end: number } {
  const start = view.state.sliceDoc(from - QUOTE.length, from) === QUOTE ? from - QUOTE.length : from;
  const rest = REST_OF_WORD.exec(view.state.sliceDoc(to, to + LOOK));
  return { start, end: to + (rest === null ? 0 : rest[0].length) };
}

/** A key, and its default value unless the key already has one. */
function applyKey(field: FieldShape): Completion["apply"] {
  return (view, completion, from, to) => {
    const { start, end } = replaced(view, from, to);
    const next = NEXT_CHARACTER.exec(view.state.sliceDoc(end, end + LOOK));
    const key = QUOTE + field.key + QUOTE;
    const value = defaultOf(field);
    const insert = next !== null && next[1] === COLON ? key : `${key}: ${value}`;
    const inside = insert !== key && OPENS_INSIDE.has(value) ? CLOSER_WIDTH : 0;
    dispatch(view, completion, start, end, insert, start + insert.length - inside);
  };
}

function applyValue(text: string): Completion["apply"] {
  return (view, completion, from, to) => {
    const { start, end } = replaced(view, from, to);
    dispatch(view, completion, start, end, text, start + text.length);
  };
}

function dispatch(view: EditorView, completion: Completion, from: number, to: number, insert: string, caret: number) {
  view.dispatch({
    changes: { from, to, insert },
    selection: { anchor: caret },
    scrollIntoView: true,
    userEvent: "input.complete",
    annotations: pickedCompletion.of(completion),
  });
}
