/**
 * FQL, the query language of Postman Flows' Evaluate, If and Condition blocks (record 110):
 * JSONata, plus the functions Postman's FQL reference adds. Dates read and write Luxon format
 * tokens, as that reference says, where JSONata's own `$toMillis` and `$fromMillis` read XPath
 * pictures. Every date is UTC.
 *
 * Rust loads this bundle once into the flow script engine's library realm. `check` runs when a
 * flow compiles; `run` evaluates a query against the block's variables.
 */
import jsonata from "jsonata";

type Expression = ReturnType<typeof jsonata>;

/** What JSONata binds itself; `now` and `millis` are bound per evaluation. */
const BUILTINS = new Set([
  "sum",
  "count",
  "max",
  "min",
  "average",
  "string",
  "substring",
  "substringBefore",
  "substringAfter",
  "lowercase",
  "uppercase",
  "length",
  "trim",
  "pad",
  "match",
  "contains",
  "replace",
  "split",
  "join",
  "formatNumber",
  "formatBase",
  "formatInteger",
  "parseInteger",
  "number",
  "floor",
  "ceil",
  "round",
  "abs",
  "sqrt",
  "power",
  "random",
  "boolean",
  "not",
  "map",
  "zip",
  "filter",
  "single",
  "reduce",
  "sift",
  "keys",
  "lookup",
  "append",
  "exists",
  "spread",
  "merge",
  "reverse",
  "each",
  "error",
  "assert",
  "type",
  "sort",
  "shuffle",
  "distinct",
  "base64encode",
  "base64decode",
  "encodeUrlComponent",
  "encodeUrl",
  "decodeUrlComponent",
  "decodeUrl",
  "eval",
  "toMillis",
  "fromMillis",
  "clone",
  "now",
  "millis",
]);

const DAY_MS = 86_400_000;
const UNIT_MS: Record<string, number> = {
  weeks: 7 * DAY_MS,
  days: DAY_MS,
  hours: 3_600_000,
  minutes: 60_000,
  seconds: 1000,
  milliseconds: 1,
};
const MONTHS = [
  "January",
  "February",
  "March",
  "April",
  "May",
  "June",
  "July",
  "August",
  "September",
  "October",
  "November",
  "December",
];
const WEEKDAYS = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const ABBREVIATED = 3;
const CONSTANTS: Record<string, number> = {
  e: Math.E,
  pi: Math.PI,
  ln2: Math.LN2,
  ln10: Math.LN10,
  log2e: Math.LOG2E,
  log10e: Math.LOG10E,
  sqrt2: Math.SQRT2,
  sqrt1_2: Math.SQRT1_2,
};
/** Compiled queries kept for the next pass of a loop; a flow has a handful. */
const CACHED = 256;
const UUID_HEX = 16;

function fail(message: string): never {
  throw new Error(message);
}

/** A timestamp as FQL takes one: milliseconds, or an ISO 8601 date. */
function millisOf(value: unknown, name: string): number {
  if (typeof value === "number") return value;
  if (typeof value === "string") {
    const ms = Date.parse(value);
    if (!Number.isNaN(ms)) return ms;
  }
  return fail(`$${name}: ${JSON.stringify(value)} is not a date`);
}

function unitOf(units: unknown, name: string): string {
  const unit = String(units).toLowerCase();
  const plural = unit.endsWith("s") ? unit : `${unit}s`;
  if (plural === "years" || plural === "months" || plural in UNIT_MS) return plural;
  return fail(
    `$${name}: "${String(units)}" is not one of years, months, weeks, days, hours, minutes, seconds, milliseconds`,
  );
}

function datePlus(timestamp: unknown, duration: number, units: unknown): number {
  const at = new Date(millisOf(timestamp, "datePlus"));
  const unit = unitOf(units, "datePlus");
  if (unit === "years") at.setUTCFullYear(at.getUTCFullYear() + duration);
  else if (unit === "months") at.setUTCMonth(at.getUTCMonth() + duration);
  else return at.getTime() + duration * (UNIT_MS[unit] ?? 1);
  return at.getTime();
}

function diffDate(first: unknown, second: unknown, units: unknown): number {
  const a = new Date(millisOf(first, "diffDate"));
  const b = new Date(millisOf(second, "diffDate"));
  const unit = unitOf(units, "diffDate");
  if (unit === "years" || unit === "months") {
    let months = (a.getUTCFullYear() - b.getUTCFullYear()) * 12 + (a.getUTCMonth() - b.getUTCMonth());
    // A month counts once its day has come round.
    const rest = (d: Date) => d.getTime() - Date.UTC(d.getUTCFullYear(), d.getUTCMonth());
    if (months > 0 && rest(a) < rest(b)) months -= 1;
    if (months < 0 && rest(a) > rest(b)) months += 1;
    return unit === "years" ? Math.trunc(months / 12) : months;
  }
  return Math.trunc((a.getTime() - b.getTime()) / (UNIT_MS[unit] ?? 1));
}

const PARTS: Record<string, (d: Date) => number> = {
  year: (d) => d.getUTCFullYear(),
  month: (d) => d.getUTCMonth(),
  day: (d) => d.getUTCDate(),
  hour: (d) => d.getUTCHours(),
  minute: (d) => d.getUTCMinutes(),
  second: (d) => d.getUTCSeconds(),
  millisecond: (d) => d.getUTCMilliseconds(),
};
const SAME_DATE = ["year", "month", "day"];

function hasSameDate(first: unknown, second: unknown, units?: unknown): boolean {
  const a = new Date(millisOf(first, "hasSameDate"));
  const b = new Date(millisOf(second, "hasSameDate"));
  const list = units === undefined ? SAME_DATE : Array.isArray(units) ? units : [units];
  return list.every((unit) => {
    const name = String(unit).toLowerCase().replace(/s$/, "");
    const part = PARTS[name] ?? fail(`$hasSameDate: "${String(unit)}" is not one of ${Object.keys(PARTS).join(", ")}`);
    return part(a) === part(b);
  });
}

function pathOf(path: unknown, name: string): string[] {
  const keys = String(path).split(".");
  return keys.every((key) => key.length > 0) ? keys : fail(`$${name}: "${String(path)}" is not a path`);
}

function copy<T>(value: T): T {
  return value === undefined ? value : (JSON.parse(JSON.stringify(value)) as T);
}

function setProperty(object: unknown, path: unknown, value: unknown): unknown {
  const keys = pathOf(path, "setProperty");
  const root = (copy(object) ?? {}) as Record<string, unknown>;
  let at = root;
  for (const key of keys.slice(0, -1)) {
    const next = at[key];
    at = (at[key] = typeof next === "object" && next !== null ? next : {}) as Record<string, unknown>;
  }
  at[keys[keys.length - 1] as string] = value;
  return root;
}

function deleteProperty(object: unknown, path: unknown): unknown {
  const keys = pathOf(path, "deleteProperty");
  const root = copy(object) as Record<string, unknown> | undefined;
  let at: unknown = root;
  for (const key of keys.slice(0, -1))
    at = typeof at === "object" && at !== null ? (at as Record<string, unknown>)[key] : undefined;
  if (typeof at === "object" && at !== null) delete (at as Record<string, unknown>)[keys[keys.length - 1] as string];
  return root;
}

function partition(array: unknown, size: number): unknown[][] {
  const items = Array.isArray(array) ? array : array === undefined ? [] : [array];
  if (!(size >= 1)) return fail(`$partition: the size must be 1 or more, not ${size}`);
  const parts: unknown[][] = [];
  for (let at = 0; at < items.length; at += size) parts.push(items.slice(at, at + size));
  return parts;
}

// JSONata reaches for the browser's btoa or Node's Buffer; the flow script engine has neither.
const BASE64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

function utf8(text: string): number[] {
  return encodeURIComponent(text)
    .split(/(%[0-9A-F]{2})/i)
    .flatMap((part) => (part.startsWith("%") ? [parseInt(part.slice(1), 16)] : [...part].map((c) => c.charCodeAt(0))));
}

function base64encode(text: string | undefined): string | undefined {
  if (text === undefined) return undefined;
  const bytes = utf8(text);
  let out = "";
  for (let at = 0; at < bytes.length; at += 3) {
    const [a, b, c] = [bytes[at] ?? 0, bytes[at + 1], bytes[at + 2]];
    const n = (a << 16) | ((b ?? 0) << 8) | (c ?? 0);
    out += BASE64[(n >> 18) & 63];
    out += BASE64[(n >> 12) & 63];
    out += b === undefined ? "=" : BASE64[(n >> 6) & 63];
    out += c === undefined ? "=" : BASE64[n & 63];
  }
  return out;
}

function base64decode(text: string | undefined): string | undefined {
  if (text === undefined) return undefined;
  const digits = [...text.replace(/[\s=]/g, "")].map((c) =>
    BASE64.indexOf(c) >= 0 ? BASE64.indexOf(c) : fail(`$base64decode: "${c}" is not base64`),
  );
  const bytes: number[] = [];
  for (let at = 0; at < digits.length; at += 4) {
    const n = digits.slice(at, at + 4).reduce((sum, d, i) => sum | (d << (18 - 6 * i)), 0);
    const count = Math.min(3, digits.length - at - 1);
    for (let i = 0; i < count; i++) bytes.push((n >> (16 - 8 * i)) & 255);
  }
  return decodeURIComponent(bytes.map((b) => `%${b.toString(16).padStart(2, "0")}`).join(""));
}

function uuid(): string {
  const hex = Array.from({ length: 32 }, () => Math.floor(Math.random() * UUID_HEX).toString(UUID_HEX));
  hex[12] = "4";
  hex[16] = ((parseInt(hex[16] as string, UUID_HEX) & 0x3) | 0x8).toString(UUID_HEX);
  const s = hex.join("");
  return `${s.slice(0, 8)}-${s.slice(8, 12)}-${s.slice(12, 16)}-${s.slice(16, 20)}-${s.slice(20)}`;
}

// --- Luxon format tokens -------------------------------------------------------------------------

type Piece = { token: string } | { literal: string };

/** A picture as Luxon reads it: runs of one letter are tokens, quoted text is literal. */
function pieces(picture: string): Piece[] {
  const out: Piece[] = [];
  let at = 0;
  while (at < picture.length) {
    const c = picture[at] as string;
    if (c === "'") {
      const end = picture.indexOf("'", at + 1);
      const stop = end < 0 ? picture.length : end;
      out.push({ literal: stop === at + 1 ? "'" : picture.slice(at + 1, stop) });
      at = stop + 1;
    } else if (/[a-zA-Z]/.test(c)) {
      let end = at;
      while (picture[end] === c) end += 1;
      out.push({ token: picture.slice(at, end) });
      at = end;
    } else {
      out.push({ literal: c });
      at += 1;
    }
  }
  return out;
}

const pad = (n: number, width: number) => String(Math.abs(n)).padStart(width, "0");
const isoWeekday = (d: Date) => ((d.getUTCDay() + 6) % 7) + 1;

function isoWeek(d: Date): number {
  const thursday = new Date(Date.UTC(d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate() + 4 - isoWeekday(d)));
  const start = Date.UTC(thursday.getUTCFullYear(), 0, 1);
  return Math.ceil(((thursday.getTime() - start) / DAY_MS + 1) / 7);
}

function formatToken(token: string, d: Date): string {
  const hour12 = d.getUTCHours() % 12 === 0 ? 12 : d.getUTCHours() % 12;
  switch (token) {
    case "yyyy":
      return pad(d.getUTCFullYear(), 4);
    case "yy":
      return pad(d.getUTCFullYear() % 100, 2);
    case "y":
      return String(d.getUTCFullYear());
    case "M":
      return String(d.getUTCMonth() + 1);
    case "MM":
      return pad(d.getUTCMonth() + 1, 2);
    case "MMM":
      return (MONTHS[d.getUTCMonth()] as string).slice(0, ABBREVIATED);
    case "MMMM":
      return MONTHS[d.getUTCMonth()] as string;
    case "d":
      return String(d.getUTCDate());
    case "dd":
      return pad(d.getUTCDate(), 2);
    case "o":
      return String(
        (Date.UTC(d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate()) - Date.UTC(d.getUTCFullYear(), 0, 1)) / DAY_MS +
          1,
      );
    case "E":
      return String(isoWeekday(d));
    case "EEE":
      return (WEEKDAYS[isoWeekday(d) - 1] as string).slice(0, ABBREVIATED);
    case "EEEE":
      return WEEKDAYS[isoWeekday(d) - 1] as string;
    case "W":
      return String(isoWeek(d));
    case "H":
      return String(d.getUTCHours());
    case "HH":
      return pad(d.getUTCHours(), 2);
    case "h":
      return String(hour12);
    case "hh":
      return pad(hour12, 2);
    case "a":
      return d.getUTCHours() < 12 ? "AM" : "PM";
    case "m":
      return String(d.getUTCMinutes());
    case "mm":
      return pad(d.getUTCMinutes(), 2);
    case "s":
      return String(d.getUTCSeconds());
    case "ss":
      return pad(d.getUTCSeconds(), 2);
    case "S":
      return String(d.getUTCMilliseconds());
    case "SSS":
      return pad(d.getUTCMilliseconds(), 3);
    case "Z":
      return "+0";
    case "ZZ":
      return "+00:00";
    case "ZZZ":
      return "+0000";
    case "z":
      return "UTC";
    default:
      return fail(`"${token}" is not a date format token FQL knows`);
  }
}

function format(ms: number, picture: string): string {
  const d = new Date(ms);
  return pieces(picture)
    .map((piece) => ("literal" in piece ? piece.literal : formatToken(piece.token, d)))
    .join("");
}

type Field =
  | "year"
  | "yy"
  | "month"
  | "day"
  | "ordinal"
  | "hour"
  | "hour12"
  | "meridiem"
  | "minute"
  | "second"
  | "milli"
  | "offset"
  | "skip";

const NAME_PATTERN = (names: string[], length?: number) =>
  `(${names.map((n) => (length === undefined ? n : n.slice(0, length))).join("|")})`;

const PARSERS: Record<string, [string, Field]> = {
  yyyy: ["(\\d{4})", "year"],
  y: ["(\\d{1,6})", "year"],
  yy: ["(\\d{2})", "yy"],
  M: ["(\\d{1,2})", "month"],
  MM: ["(\\d{2})", "month"],
  MMM: [NAME_PATTERN(MONTHS, ABBREVIATED), "month"],
  MMMM: [NAME_PATTERN(MONTHS), "month"],
  d: ["(\\d{1,2})", "day"],
  dd: ["(\\d{2})", "day"],
  o: ["(\\d{1,3})", "ordinal"],
  E: ["(\\d)", "skip"],
  EEE: [NAME_PATTERN(WEEKDAYS, ABBREVIATED), "skip"],
  EEEE: [NAME_PATTERN(WEEKDAYS), "skip"],
  H: ["(\\d{1,2})", "hour"],
  HH: ["(\\d{2})", "hour"],
  h: ["(\\d{1,2})", "hour12"],
  hh: ["(\\d{2})", "hour12"],
  a: ["(AM|PM|am|pm)", "meridiem"],
  m: ["(\\d{1,2})", "minute"],
  mm: ["(\\d{2})", "minute"],
  s: ["(\\d{1,2})", "second"],
  ss: ["(\\d{2})", "second"],
  S: ["(\\d{1,3})", "milli"],
  SSS: ["(\\d{3})", "milli"],
  Z: ["(Z|[+-]\\d{1,2}(?::?\\d{2})?)", "offset"],
  ZZ: ["(Z|[+-]\\d{2}:\\d{2})", "offset"],
  ZZZ: ["(Z|[+-]\\d{4})", "offset"],
  z: ["(UTC|GMT|Z)", "skip"],
};

const escape = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
const MINUTES_PER_HOUR = 60;

function parse(text: string, picture: string): number | undefined {
  const fields: Field[] = [];
  const pattern = pieces(picture)
    .map((piece) => {
      if ("literal" in piece) return escape(piece.literal);
      const parser = PARSERS[piece.token] ?? fail(`"${piece.token}" is not a date format token FQL knows`);
      fields.push(parser[1]);
      return parser[0];
    })
    .join("");
  const match = new RegExp(`^${pattern}$`, "i").exec(text.trim());
  if (match === null) return undefined;
  let [year, month, day, hour, minute, second, milli, offset] = [1970, 0, 1, 0, 0, 0, 0, 0];
  let ordinal: number | undefined;
  let meridiem: string | undefined;
  fields.forEach((field, i) => {
    const raw = match[i + 1] as string;
    const n = Number(raw);
    const name = (list: string[]) => list.findIndex((m) => m.toLowerCase().startsWith(raw.toLowerCase()));
    if (field === "year") year = n;
    else if (field === "yy") year = 2000 + n;
    else if (field === "month") month = Number.isNaN(n) ? name(MONTHS) : n - 1;
    else if (field === "day") day = n;
    else if (field === "ordinal") ordinal = n;
    else if (field === "hour" || field === "hour12") hour = n;
    else if (field === "meridiem") meridiem = raw.toUpperCase();
    else if (field === "minute") minute = n;
    else if (field === "second") second = n;
    else if (field === "milli") milli = Number(raw.padEnd(3, "0"));
    else if (field === "offset" && raw.toUpperCase() !== "Z") {
      const sign = raw.startsWith("-") ? -1 : 1;
      const digits = raw.slice(1).replace(":", "");
      const hours = Number(digits.length <= 2 ? digits : digits.slice(0, -2));
      const minutes = digits.length <= 2 ? 0 : Number(digits.slice(-2));
      offset = sign * (hours * MINUTES_PER_HOUR + minutes);
    }
  });
  if (meridiem === "PM" && hour < 12) hour += 12;
  if (meridiem === "AM" && hour === 12) hour = 0;
  const date = ordinal === undefined ? Date.UTC(year, month, day) : Date.UTC(year, 0, ordinal);
  return date + ((hour * MINUTES_PER_HOUR + minute - offset) * 60 + second) * 1000 + milli;
}

function toMillis(text: string | undefined, picture?: string): number | undefined {
  if (text === undefined) return undefined;
  if (picture === undefined) {
    const ms = Date.parse(text);
    return Number.isNaN(ms) ? fail(`$toMillis: "${text}" is not an ISO 8601 date`) : ms;
  }
  return parse(text, picture);
}

function fromMillis(ms: unknown, picture?: string): string | undefined {
  if (ms === undefined) return undefined;
  const value = Number(ms);
  return picture === undefined ? new Date(value).toISOString() : format(value, picture);
}

// --- the functions ---------------------------------------------------------------------------------

const unary = (f: (n: number) => number) => [(n: number) => f(n), "<n:n>"] as const;
const date = (name: string, part: (d: Date) => number) =>
  [(t: unknown) => (t === undefined ? undefined : part(new Date(millisOf(t, name)))), "<(sn):n>"] as const;
const compare = (name: string, test: (a: number, b: number) => boolean) =>
  [(a: unknown, b: unknown) => test(millisOf(a, name), millisOf(b, name)), "<(sn)(sn):b>"] as const;

/** Postman's additions, with JSONata signatures so a wrong argument says which. */
const EXTRAS: Record<string, readonly [(...args: never[]) => unknown, string]> = {
  uuid: [uuid, "<:s>"],
  base64encode: [base64encode, "<s-:s>"],
  base64decode: [base64decode, "<s-:s>"],
  json: [(value: unknown) => JSON.stringify(value), "<x-:s>"],
  jsonParse: [(text: string) => JSON.parse(text) as unknown, "<s-:x>"],
  setProperty: [setProperty, "<o-sx:o>"],
  deleteProperty: [deleteProperty, "<o-s:o>"],
  partition: [partition, "<x-n:a>"],
  base: [(n: number, radix?: number) => n.toString(radix ?? 10), "<n-n?:s>"],
  constant: [
    (name: string) =>
      CONSTANTS[name] ?? fail(`$constant: "${name}" is not one of ${Object.keys(CONSTANTS).join(", ")}`),
    "<s:n>",
  ],
  isFinite: [(n: number) => Number.isFinite(n), "<n:b>"],
  acos: unary(Math.acos),
  acosh: unary(Math.acosh),
  asin: unary(Math.asin),
  asinh: unary(Math.asinh),
  atan: unary(Math.atan),
  atanh: unary(Math.atanh),
  atan2: [(y: number, x: number) => Math.atan2(y, x), "<nn:n>"],
  cbrt: unary(Math.cbrt),
  cos: unary(Math.cos),
  cosh: unary(Math.cosh),
  exp: unary(Math.exp),
  log: unary(Math.log),
  log10: unary(Math.log10),
  log2: unary(Math.log2),
  sin: unary(Math.sin),
  sinh: unary(Math.sinh),
  tan: unary(Math.tan),
  tanh: unary(Math.tanh),
  afterDate: compare("afterDate", (a, b) => a > b),
  beforeDate: compare("beforeDate", (a, b) => a < b),
  dateEquals: compare("dateEquals", (a, b) => a === b),
  datePlus: [datePlus, "<(sn)ns:n>"],
  diffDate: [diffDate, "<(sn)(sn)s:n>"],
  hasSameDate: [hasSameDate, "<(sn)(sn)(as)?:b>"],
  year: date("year", (d) => d.getUTCFullYear()),
  month: date("month", (d) => d.getUTCMonth() + 1),
  day: date("day", (d) => d.getUTCDate()),
  dayOfTheWeek: date("dayOfTheWeek", (d) => d.getUTCDay()),
  hours: date("hours", (d) => d.getUTCHours()),
  minutes: date("minutes", (d) => d.getUTCMinutes()),
  seconds: date("seconds", (d) => d.getUTCSeconds()),
  milliSeconds: date("milliSeconds", (d) => d.getUTCMilliseconds()),
  toMillis: [toMillis, "<s-s?:n>"],
  fromMillis: [fromMillis, "<n-s?:s>"],
};

/** Every function an FQL query may call, for the editor's completions. */
export const FUNCTIONS = [...new Set([...BUILTINS, ...Object.keys(EXTRAS)])].sort();

const compiled = new Map<string, Expression>();

function compile(query: string): Expression {
  const cached = compiled.get(query);
  if (cached !== undefined) return cached;
  const expression = jsonata(query);
  for (const [name, [implementation, signature]] of Object.entries(EXTRAS)) {
    expression.registerFunction(name, implementation as (...args: unknown[]) => unknown, signature);
  }
  if (compiled.size >= CACHED) compiled.clear();
  compiled.set(query, expression);
  return expression;
}

interface Node {
  type?: string;
  value?: unknown;
  position?: number;
  procedure?: Node;
  lhs?: unknown;
  arguments?: Node[];
}

/** The `$name(...)` calls in a query and the names it binds itself, with `:=` or as parameters. */
function names(node: unknown, calls: Map<string, number>, bound: Set<string>, seen: Set<unknown>): void {
  if (typeof node !== "object" || node === null || seen.has(node)) return;
  seen.add(node);
  if (Array.isArray(node)) {
    for (const item of node) names(item, calls, bound, seen);
    return;
  }
  const n = node as Node;
  if ((n.type === "function" || n.type === "partial") && n.procedure?.type === "variable") {
    const name = String(n.procedure.value);
    if (!calls.has(name)) calls.set(name, n.procedure.position ?? 0);
  }
  if (n.type === "bind" && typeof n.lhs === "object" && (n.lhs as Node).type === "variable")
    bound.add(String((n.lhs as Node).value));
  if (n.type === "lambda") for (const argument of n.arguments ?? []) bound.add(String(argument.value));
  for (const value of Object.values(n)) names(value, calls, bound, seen);
}

/** Where a 0-based offset falls, 1-based, as an editor counts. */
function lineColumn(query: string, offset: number): { line: number; column: number } {
  const before = query.slice(0, Math.max(0, offset));
  const lines = before.split("\n");
  return { line: lines.length, column: (lines[lines.length - 1] as string).length + 1 };
}

export interface Problem {
  line: number;
  column: number;
  message: string;
  /** Set when the query calls a function FQL does not have. */
  unknown?: string;
}

/** Why `query` cannot run, or null: a syntax error, or a call to a function FQL does not have. */
export function check(query: string): Problem | null {
  if (query.trim() === "") return null;
  let expression: Expression;
  try {
    expression = compile(query);
  } catch (cause) {
    const error = cause as { message?: string; position?: number; token?: string };
    const end = error.position ?? 1;
    const start = end - String(error.token ?? "").length;
    return { ...lineColumn(query, Math.max(0, start)), message: String(error.message ?? cause) };
  }
  const calls = new Map<string, number>();
  const bound = new Set<string>();
  names(expression.ast(), calls, bound, new Set());
  for (const [name, position] of calls) {
    if (name === "" || bound.has(name) || BUILTINS.has(name) || name in EXTRAS) continue;
    // A variable's position is where its name ends.
    return {
      ...lineColumn(query, position - name.length - 1),
      message: `$${name} is not an FQL function`,
      unknown: name,
    };
  }
  return null;
}

export interface Box {
  done: boolean;
  json?: string;
  message?: string;
}

/** Evaluates `query` against the variables in `input` (JSON); `box` fills in when it settles. */
export function run(query: string, input: string): Box {
  // An empty query gives nothing, as an empty script does.
  if (query.trim() === "") return { done: true, json: "null" };
  const box: Box = { done: false };
  let expression: Expression;
  try {
    expression = compile(query);
  } catch (cause) {
    return { done: true, message: String((cause as Error).message ?? cause) };
  }
  expression.evaluate(JSON.parse(input) as unknown).then(
    (value) => {
      box.done = true;
      try {
        const json = JSON.stringify(value);
        box.json = json === undefined ? "null" : json;
      } catch (cause) {
        box.message = `the query's value is not JSON: ${String((cause as Error).message ?? cause)}`;
      }
    },
    (cause: unknown) => {
      box.done = true;
      box.message = String((cause as Error).message ?? cause);
    },
  );
  return box;
}
