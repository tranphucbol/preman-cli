/**
 * FQL, the query language of a flow's Evaluate, If and Condition blocks: JSONata with Postman's
 * functions (record 110). Coloured by a small `StreamLanguage`, as `shell.ts` is: a query is a line
 * or a few, and what a reader scans for is the functions, the strings and the field names.
 *
 * Typing `$` opens the function menu: each entry inserts the call with its arguments as fields
 * to tab through. The list is the engine's own (`crates/preman-scripts/js/src/fql.ts`
 * `FUNCTIONS`); `test/fql.test.ts` fails when the two part.
 */
import {
  snippetCompletion,
  type Completion,
  type CompletionContext,
  type CompletionResult,
} from "@codemirror/autocomplete";
import { StreamLanguage, type StreamParser } from "@codemirror/language";
import type { Extension } from "@codemirror/state";

const FUNCTION_TAG = "variableName.function";
const VARIABLE_TAG = "variableName.special";
const NAME_TAG = "propertyName";
const STRING_TAG = "string";
const NUMBER_TAG = "number";
const KEYWORD_TAG = "keyword";
const ATOM_TAG = "atom";
const COMMENT_TAG = "comment";
const OPERATOR_TAG = "operator";
const PLAIN_TAG = null;

const KEYWORDS = new Set(["and", "or", "in", "function"]);
const ATOMS = new Set(["true", "false", "null"]);
const OPERATORS = new Set([..."+-*/%=<>!&?:.~^|#@"]);

/** Each function and the arguments it takes; a trailing `?` marks one it can do without. */
export const FQL_FUNCTIONS: Readonly<Record<string, string>> = {
  abs: "number",
  acos: "number",
  acosh: "number",
  afterDate: "date1, date2",
  append: "array1, array2",
  asin: "number",
  asinh: "number",
  assert: "condition, message?",
  atan: "number",
  atan2: "y, x",
  atanh: "number",
  average: "array",
  base: "number, radix?",
  base64decode: "text",
  base64encode: "text",
  beforeDate: "date1, date2",
  boolean: "value",
  cbrt: "number",
  ceil: "number",
  clone: "value",
  constant: "name",
  contains: "text, pattern",
  cos: "number",
  cosh: "number",
  count: "array",
  dateEquals: "date1, date2",
  datePlus: "date, amount, units",
  day: "date",
  dayOfTheWeek: "date",
  decodeUrl: "url",
  decodeUrlComponent: "text",
  deleteProperty: "object, path",
  diffDate: "date1, date2, units",
  distinct: "array",
  each: "object, function",
  encodeUrl: "url",
  encodeUrlComponent: "text",
  error: "message",
  eval: "expression, context?",
  exists: "value",
  exp: "number",
  filter: "array, function",
  floor: "number",
  formatBase: "number, radix?",
  formatInteger: "number, picture",
  formatNumber: "number, picture, options?",
  fromMillis: "millis, format?",
  hasSameDate: "date1, date2, units?",
  hours: "date",
  isFinite: "number",
  join: "array, separator?",
  json: "value",
  jsonParse: "text",
  keys: "object",
  length: "text",
  log: "number",
  log10: "number",
  log2: "number",
  lookup: "object, key",
  lowercase: "text",
  map: "array, function",
  match: "text, pattern, limit?",
  max: "array",
  merge: "array",
  milliSeconds: "date",
  millis: "",
  min: "array",
  minutes: "date",
  month: "date",
  not: "value",
  now: "",
  number: "value",
  pad: "text, width, char?",
  parseInteger: "text, picture",
  partition: "array, size",
  power: "base, exponent",
  random: "",
  reduce: "array, function, init?",
  replace: "text, pattern, replacement, limit?",
  reverse: "array",
  round: "number, precision?",
  seconds: "date",
  setProperty: "object, path, value",
  shuffle: "array",
  sift: "object, function",
  sin: "number",
  single: "array, function?",
  sinh: "number",
  sort: "array, function?",
  split: "text, separator, limit?",
  spread: "object",
  sqrt: "number",
  string: "value, prettify?",
  substring: "text, start, length?",
  substringAfter: "text, separator",
  substringBefore: "text, separator",
  sum: "array",
  tan: "number",
  tanh: "number",
  toMillis: "date, format?",
  trim: "text",
  type: "value",
  uppercase: "text",
  uuid: "",
  year: "date",
  zip: "array1, array2",
};

/** `$name(${a}, ${b})`: the required arguments as fields, the optional ones left out. */
function template(name: string, args: string): string {
  const required = args
    .split(",")
    .map((arg) => arg.trim())
    .filter((arg) => arg !== "" && !arg.endsWith("?"));
  return `$${name}(${required.map((arg) => `\${${arg}}`).join(", ")})`;
}

const COMPLETIONS: readonly Completion[] = Object.entries(FQL_FUNCTIONS).map(([name, args]) =>
  snippetCompletion(template(name, args), { label: `$${name}`, detail: `(${args})`, type: "function" }),
);

/** The function menu, opened by a `$` and narrowed by what follows it. */
export function fqlCompletions(context: CompletionContext): CompletionResult | null {
  const word = context.matchBefore(/\$\w*/);
  if (word === null || (word.from === word.to && !context.explicit)) return null;
  return { from: word.from, options: COMPLETIONS, validFor: /^\$\w*$/ };
}

interface FqlState {
  /** Inside a `/* ... *\/` comment that has not closed on an earlier line. */
  comment: boolean;
}

const fqlParser: StreamParser<FqlState> = {
  name: "fql",
  startState: () => ({ comment: false }),
  token(stream, state) {
    if (state.comment || stream.match("/*")) {
      state.comment = !stream.skipTo("*/");
      if (state.comment) stream.skipToEnd();
      else stream.match("*/");
      return COMMENT_TAG;
    }
    if (stream.eatSpace()) return PLAIN_TAG;
    const quote = stream.peek();
    if (quote === '"' || quote === "'" || quote === "`") {
      stream.next();
      let escaped = false;
      for (let char = stream.next(); char !== undefined; char = stream.next()) {
        if (char === quote && !escaped) break;
        escaped = !escaped && char === "\\";
      }
      return quote === "`" ? NAME_TAG : STRING_TAG;
    }
    if (stream.match(/^-?\d+(\.\d+)?([eE][+-]?\d+)?/)) return NUMBER_TAG;
    if (stream.eat("$")) {
      stream.eatWhile(/[\w$]/);
      return stream.match(/^\s*\(/, false) ? FUNCTION_TAG : VARIABLE_TAG;
    }
    if (stream.match(/^[A-Za-z_][\w]*/)) {
      const word = stream.current();
      if (KEYWORDS.has(word)) return KEYWORD_TAG;
      if (ATOMS.has(word)) return ATOM_TAG;
      return NAME_TAG;
    }
    const char = stream.next() ?? "";
    return OPERATORS.has(char) ? OPERATOR_TAG : PLAIN_TAG;
  },
};

const FQL_LANGUAGE = StreamLanguage.define(fqlParser);

/**
 * The extension `CodeEditor` installs for `language="fql"`. The menu is language data, so the one
 * list `completion.ts` builds reads it like every other editor's source.
 */
export function fql(): Extension {
  return [FQL_LANGUAGE, FQL_LANGUAGE.data.of({ autocomplete: fqlCompletions })];
}
