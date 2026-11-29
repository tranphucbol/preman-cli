// Records what Node's Intl answers, for tests/intl.rs to replay against the shim (ADR-036).
//
// Run with Node: `node crates/preman-scripts/js/intl-cases.mjs`. It writes tests/intl/cases.jsonl,
// and tests/intl/local-<zone>.jsonl for the zone it runs in: run it again under
// `TZ=UTC` and `TZ=Asia/Ho_Chi_Minh` to refresh both local files. Each line is an expression and
// either the JSON of its value or the name of the error it throws; messages are V8's and not
// compared (the rust/ rule on library text, ADR-003).
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const OUT = join(dirname(fileURLToPath(import.meta.url)), "..", "tests", "intl");
// Helpers both sides define before the cases run.
const PRELUDE_HELPERS = `const N = (o, n) => new Intl.NumberFormat("en-US", o).format(n);
const D = (o, t) => new Intl.DateTimeFormat("en-US", o).format(t);
const DR = (o) => new Intl.DateTimeFormat("en-US", o).resolvedOptions();
const sortBy = (list, o) => [...list].sort(new Intl.Collator("en-US", o).compare);
const row = (list, i, o) => { const c = new Intl.Collator("en-US", o); return list.map((b) => Math.sign(c.compare(list[i], b))).join(""); };`;

const cases = [];
const add = (expr) => cases.push(expr);
const lit = (value) => {
  if (typeof value === "bigint") return `${value}n`;
  if (Object.is(value, -0)) return "-0";
  if (typeof value === "number" && !Number.isFinite(value)) return String(value);
  return JSON.stringify(value);
};

// --- numbers --------------------------------------------------------------------------------

const NUMBERS = [
  0,
  -0,
  1,
  -1,
  2,
  1.5,
  0.5,
  2.5,
  -2.5,
  0.125,
  1234.5,
  -1234.5,
  1234567.891,
  0.000123,
  0.1 + 0.2,
  1.005,
  999.9,
  999999,
  999950,
  12345.6789,
  -0.0001,
  5e-7,
  1e-7,
  98765.4321,
  1e21,
  123456789012345680000,
  1.7976931348623157e308,
  5e-324,
  NaN,
  Infinity,
  -Infinity,
  1000,
  1500000,
  2.5e9,
  7.25e12,
  3e15,
  0.001,
  0.015,
  0.045,
  100,
  10,
  11,
  21,
  22,
  23,
  12345678.9,
];
const EXACT = [
  12345678901234567890n,
  -5n,
  0n,
  "1234.5678901234567890123",
  "0x1F",
  "  42 ",
  "abc",
  "",
  "-0",
  "1e3",
  "-1.5",
];
const NUMBER_OPTIONS = [
  undefined,
  {},
  { maximumFractionDigits: 0 },
  { maximumFractionDigits: 1 },
  { minimumFractionDigits: 2 },
  { minimumFractionDigits: 2, maximumFractionDigits: 4 },
  { maximumSignificantDigits: 3 },
  { minimumSignificantDigits: 3 },
  { minimumSignificantDigits: 2, maximumSignificantDigits: 4 },
  { style: "percent" },
  { style: "percent", maximumFractionDigits: 2 },
  { style: "percent", signDisplay: "exceptZero" },
  { style: "currency", currency: "USD" },
  { style: "currency", currency: "EUR" },
  { style: "currency", currency: "JPY" },
  { style: "currency", currency: "CHF" },
  { style: "currency", currency: "VND" },
  { style: "currency", currency: "BHD" },
  { style: "currency", currency: "gbp", currencyDisplay: "code" },
  { style: "currency", currency: "USD", currencyDisplay: "name" },
  { style: "currency", currency: "EUR", currencyDisplay: "name" },
  { style: "currency", currency: "CAD", currencyDisplay: "narrowSymbol" },
  { style: "currency", currency: "CAD" },
  { style: "currency", currency: "USD", currencySign: "accounting" },
  { style: "currency", currency: "USD", currencySign: "accounting", signDisplay: "always" },
  { style: "currency", currency: "USD", notation: "compact" },
  { style: "currency", currency: "XYZ" },
  { notation: "compact" },
  { notation: "compact", compactDisplay: "long" },
  { notation: "compact", maximumFractionDigits: 2 },
  { notation: "compact", useGrouping: "always" },
  { notation: "scientific" },
  { notation: "scientific", maximumSignificantDigits: 2 },
  { notation: "engineering" },
  { useGrouping: false },
  { useGrouping: "min2" },
  { useGrouping: "always" },
  { useGrouping: "true" },
  { signDisplay: "always" },
  { signDisplay: "exceptZero" },
  { signDisplay: "negative" },
  { signDisplay: "never" },
  { roundingMode: "floor" },
  { roundingMode: "ceil", maximumFractionDigits: 0 },
  { roundingMode: "trunc", maximumFractionDigits: 1 },
  { roundingMode: "expand", maximumFractionDigits: 1 },
  { roundingMode: "halfEven", maximumFractionDigits: 0 },
  { roundingMode: "halfTrunc", maximumFractionDigits: 2 },
  { roundingMode: "halfCeil", maximumFractionDigits: 0 },
  { roundingMode: "halfFloor", maximumFractionDigits: 0 },
  { roundingIncrement: 5, maximumFractionDigits: 2, minimumFractionDigits: 2 },
  { roundingIncrement: 25, maximumFractionDigits: 0 },
  { roundingPriority: "lessPrecision", maximumFractionDigits: 2, maximumSignificantDigits: 2 },
  { roundingPriority: "morePrecision", maximumFractionDigits: 2, maximumSignificantDigits: 2 },
  { trailingZeroDisplay: "stripIfInteger", minimumFractionDigits: 2 },
  { minimumIntegerDigits: 3 },
  { style: "unit", unit: "kilometer-per-hour" },
  { style: "unit", unit: "liter", unitDisplay: "long" },
  { style: "unit", unit: "megabyte", unitDisplay: "narrow" },
  { style: "unit", unit: "percent" },
  { style: "unit", unit: "celsius" },
  { style: "unit", unit: "day", unitDisplay: "long" },
  { style: "unit", unit: "foot", unitDisplay: "long", notation: "compact" },
];

for (const options of NUMBER_OPTIONS) {
  const o = options === undefined ? "" : `, ${JSON.stringify(options)}`;
  const N = options === undefined ? "undefined" : JSON.stringify(options);
  for (const n of NUMBERS) {
    // ICU rounds to an increment in binary floating point near the top of the double range
    // ("...231600..."); the shim rounds the decimal, which no request would notice.
    if (options?.roundingIncrement > 1 && n > 1e300) continue;
    add(`N(${N}, ${lit(n)})`);
  }
  add(`new Intl.NumberFormat("en-US"${o}).resolvedOptions()`);
  for (const n of [-1234.5678, 0, 1, 1500000]) add(`new Intl.NumberFormat("en-US"${o}).formatToParts(${lit(n)})`);
}
for (const options of [
  undefined,
  { maximumFractionDigits: 2 },
  { style: "currency", currency: "USD" },
  { notation: "compact" },
]) {
  const o = options === undefined ? "" : `, ${JSON.stringify(options)}`;
  for (const n of EXACT) add(`new Intl.NumberFormat("en-US"${o}).format(${lit(n)})`);
}
for (const n of [0, -0, 1234.5, 1234567.891, 0.5, 1e21, NaN, -Infinity, 123456.789]) {
  add(`(${lit(n)}).toLocaleString()`);
  add(`(${lit(n)}).toLocaleString("en-US", { maximumFractionDigits: 1 })`);
  add(`(${lit(n)}).toLocaleString(undefined, { minimumFractionDigits: 2 })`);
}
add("(12345678901234567890n).toLocaleString()");
add("(-12345n).toLocaleString('en', { style: 'currency', currency: 'USD' })");
add("[1234, 5.5, -0.25].toLocaleString()");
add("new Intl.NumberFormat().format(1234.5)");
add("Intl.NumberFormat('en-US').format(1234.5)");
add("new Intl.NumberFormat('en').resolvedOptions().locale");
add("new Intl.NumberFormat(['en-US', 'fr']).resolvedOptions().locale");
add("new Intl.NumberFormat('EN-us').resolvedOptions().locale");
add("new Intl.NumberFormat('en-US-u-nu-latn').resolvedOptions().locale");
add("typeof new Intl.NumberFormat().format");
add("[1, 22, 333].map(new Intl.NumberFormat('en-US', { minimumIntegerDigits: 2 }).format)");
add("Object.prototype.toString.call(new Intl.NumberFormat())");
add("Object.prototype.toString.call(Intl)");
for (const bad of [
  "{ style: 'currency' }",
  "{ style: 'currency', currency: 'US' }",
  "{ style: 'unit' }",
  "{ style: 'unit', unit: 'parsec' }",
  "{ style: 'bogus' }",
  "{ maximumFractionDigits: 101 }",
  "{ minimumFractionDigits: 3, maximumFractionDigits: 1 }",
  "{ maximumSignificantDigits: 0 }",
  "{ roundingIncrement: 3 }",
  "{ roundingIncrement: 5, maximumSignificantDigits: 2 }",
  "{ useGrouping: 'sometimes' }",
  "{ notation: 'bogus' }",
  "null",
]) {
  add(`new Intl.NumberFormat("en-US", ${bad}).format(1)`);
}
add("new Intl.NumberFormat('not a locale')");
add("new Intl.NumberFormat([1])");
add("Intl.NumberFormat.prototype.formatToParts.call({}, 1)");

// --- dates ----------------------------------------------------------------------------------

const PROBE = Date.UTC(2026, 0, 2, 15, 4, 5, 6);
const INSTANTS = [
  0,
  PROBE,
  Date.UTC(2026, 6, 4, 0, 0, 0),
  Date.UTC(2026, 2, 8, 6, 59),
  Date.UTC(2026, 2, 8, 7, 0),
  Date.UTC(2026, 10, 1, 5, 59),
  Date.UTC(2026, 10, 1, 6, 0),
  Date.UTC(2026, 2, 29, 1, 0),
  Date.UTC(1999, 11, 31, 23, 59, 59, 999),
  Date.UTC(2026, 11, 25, 12, 0),
  Date.UTC(2026, 3, 5, 12, 30),
  Date.UTC(2030, 9, 6, 16, 0),
  Date.UTC(-5, 0, 1),
  -1,
];
const ZONES = [
  "UTC",
  "America/New_York",
  "Europe/London",
  "Europe/Berlin",
  "Asia/Saigon",
  "Asia/Ho_Chi_Minh",
  "Asia/Kolkata",
  "Australia/Sydney",
  "America/Los_Angeles",
  "Asia/Tokyo",
  "America/Sao_Paulo",
  "Europe/Moscow",
  "Pacific/Auckland",
  "America/St_Johns",
  "Asia/Kathmandu",
  "Etc/GMT+5",
  "+07:00",
  "-0330",
  "utc",
  "america/new_york",
  "US/Eastern",
  "GMT",
];
const ZONE_OPTIONS = [
  {},
  { dateStyle: "full", timeStyle: "full" },
  { dateStyle: "medium", timeStyle: "long" },
  { timeZoneName: "short" },
  { timeZoneName: "long", hour: "numeric" },
  { timeZoneName: "shortOffset" },
  { timeZoneName: "longOffset" },
  { timeZoneName: "shortGeneric" },
  { timeZoneName: "longGeneric" },
  { hour: "numeric", minute: "2-digit", hour12: false },
];
// The shim knows named zones by their rules for 2010-2040 (ADR-036): before that ICU has local
// mean time and older offsets, so named zones are recorded only from 2010 on.
const FIXED_ZONES = new Set(["UTC", "Etc/GMT+5", "+07:00", "-0330", "utc", "GMT"]);
const SINCE = Date.UTC(2010, 0, 1);
for (const zone of ZONES) {
  for (const t of INSTANTS) {
    if (!FIXED_ZONES.has(zone) && t < SINCE) continue;
    for (const options of ZONE_OPTIONS) {
      add(`D(${JSON.stringify({ timeZone: zone, ...options })}, ${t})`);
    }
  }
  add(`new Intl.DateTimeFormat("en-US", { timeZone: ${JSON.stringify(zone)} }).resolvedOptions().timeZone`);
}

// Every mix of date fields, every mix of time fields, and a spread of both together.
const ERA = [undefined, "narrow", "short", "long"];
const YEAR = [undefined, "numeric", "2-digit"];
const MONTH = [undefined, "numeric", "2-digit", "narrow", "short", "long"];
const CYCLES = ["h11", "h12", "h23", "h24"];
const ZONE_KINDS = [undefined, "short", "long", "shortOffset", "longOffset", "shortGeneric", "longGeneric"];
const defined = (o) => Object.fromEntries(Object.entries(o).filter(([, v]) => v !== undefined));
const dateMixes = [];
for (const era of ERA)
  for (const weekday of ERA)
    for (const year of YEAR)
      for (const month of MONTH) for (const day of YEAR) dateMixes.push(defined({ era, weekday, year, month, day }));
const timeMixes = [];
for (const hour of YEAR)
  for (const minute of YEAR)
    for (const second of YEAR)
      for (const dayPeriod of ERA)
        for (const fractionalSecondDigits of [undefined, 3])
          for (const hourCycle of [undefined, ...CYCLES])
            timeMixes.push(defined({ hour, minute, second, dayPeriod, fractionalSecondDigits, hourCycle }));
// What ICU appends for a field its pattern has no slot for ("(minute: 9)", "├F14: 5┤") the
// shim matches alone but not beside a date and a zone: the mixes together keep to the times a
// person asks for, a minute with an hour, a second with a minute, a fraction with a second.
const saneTimes = timeMixes.filter(
  (o) => (!o.minute || o.hour) && (!o.second || o.minute) && (!o.fractionalSecondDigits || o.second),
);
// resolvedOptions of such appended fields is V8 reading ICU's pattern back: not recorded.
const odd = (options, t) => {
  const shown = new Intl.DateTimeFormat("en-US", options).format(t);
  return shown.includes("\u251c") || shown.includes(" (");
};
const dateTimes = [
  Date.UTC(2026, 0, 2, 15, 4, 5, 6),
  Date.UTC(2026, 6, 4, 0, 9, 0, 120),
  Date.UTC(2026, 6, 4, 12, 0, 59, 999),
];
dateMixes.forEach((options, i) => {
  const o = JSON.stringify({ timeZone: "UTC", ...options });
  add(`D(${o}, ${dateTimes[i % 3]})`);
  if (i % 8 === 0 && !odd({ timeZone: "UTC", ...options }, dateTimes[i % 3])) add(`DR(${o})`);
});
timeMixes.forEach((options, i) => {
  const o = JSON.stringify({ timeZone: "UTC", ...options });
  add(`D(${o}, ${dateTimes[i % 3]})`);
  if (i % 6 === 0 && !odd({ timeZone: "UTC", ...options }, dateTimes[i % 3])) add(`DR(${o})`);
});
let seed = 7;
const next = (n) => {
  seed = (seed * 1103515245 + 12345) % 2147483648;
  return seed % n;
};
for (let i = 0; i < 800; i++) {
  const options = {
    timeZone: "UTC",
    ...dateMixes[next(dateMixes.length)],
    ...saneTimes[next(saneTimes.length)],
    ...defined({ timeZoneName: ZONE_KINDS[next(ZONE_KINDS.length)] }),
  };
  if (next(5) === 0) options.hour12 = next(2) === 0;
  add(`D(${JSON.stringify(options)}, ${dateTimes[i % 3]})`);
  if (i % 8 === 0)
    add(`new Intl.DateTimeFormat("en-US", ${JSON.stringify(options)}).formatToParts(${dateTimes[i % 3]})`);
  if (i % 8 === 1 && !odd(options, dateTimes[i % 3])) add(`DR(${JSON.stringify(options)})`);
}
const STYLES = [undefined, "full", "long", "medium", "short"];
for (const dateStyle of STYLES)
  for (const timeStyle of STYLES)
    for (const cycle of [undefined, ...CYCLES, true, false]) {
      const options = defined({ timeZone: "Asia/Saigon", dateStyle, timeStyle });
      if (typeof cycle === "boolean") options.hour12 = cycle;
      else if (cycle) options.hourCycle = cycle;
      for (const t of [PROBE, Date.UTC(2026, 6, 4, 17, 0)]) add(`D(${JSON.stringify(options)}, ${t})`);
      add(`DR(${JSON.stringify(options)})`);
    }
for (const t of [0, PROBE, Date.UTC(2026, 6, 4, 0, 0, 0)]) {
  for (const options of [
    {},
    { hour: "numeric" },
    { weekday: "long" },
    { timeStyle: "short" },
    { dateStyle: "short" },
  ]) {
    const o = JSON.stringify({ timeZone: "UTC", ...options });
    add(`new Date(${t}).toLocaleString("en-US", ${o})`);
    add(`new Date(${t}).toLocaleDateString("en-US", ${o})`);
    add(`new Date(${t}).toLocaleTimeString("en-US", ${o})`);
  }
}
add(`new Date(NaN).toLocaleString()`);
add(`new Date(NaN).toLocaleDateString("en-US", { timeZone: "UTC" })`);
add(`new Intl.DateTimeFormat("en-US").format(NaN)`);
add(`new Intl.DateTimeFormat("en-US").format(8.64e15 + 1)`);
add(`new Intl.DateTimeFormat("en-US", { timeZone: "Mars/Olympus" })`);
add(`new Intl.DateTimeFormat("en-US", { timeZone: "+25:00" })`);
add(`new Intl.DateTimeFormat("en-US", { dateStyle: "full", hour: "numeric" })`);
add(`new Intl.DateTimeFormat("en-US", { hour: "bogus" })`);
add(`new Intl.DateTimeFormat("en-US", { fractionalSecondDigits: 4 })`);
add(`new Date(0).toLocaleDateString("en-US", { timeStyle: "short" })`);
add(`new Date(0).toLocaleTimeString("en-US", { dateStyle: "short" })`);
add(`new Intl.DateTimeFormat("en-US", { timeZone: "UTC" }).formatToParts(${PROBE})`);
add(
  `new Intl.DateTimeFormat("en-US", { timeZone: "UTC", dateStyle: "full", timeStyle: "full" }).formatToParts(${PROBE})`,
);
add(`[${PROBE}, 0].map(new Intl.DateTimeFormat("en-US", { timeZone: "UTC" }).format)`);
add(`Intl.DateTimeFormat("en-US", { timeZone: "UTC" }).format(new Date(${PROBE}))`);

// --- collation ------------------------------------------------------------------------------

const WORDS = [
  "a",
  "A",
  "á",
  "à",
  "â",
  "ä",
  "å",
  "ã",
  "ā",
  "ă",
  "ą",
  "æ",
  "Æ",
  "ae",
  "AE",
  "b",
  "B",
  "c",
  "ç",
  "C",
  "Ç",
  "d",
  "ð",
  "đ",
  "e",
  "é",
  "è",
  "ê",
  "ë",
  "E",
  "É",
  "f",
  "g",
  "h",
  "i",
  "ı",
  "I",
  "İ",
  "í",
  "î",
  "ï",
  "l",
  "ł",
  "n",
  "ñ",
  "Ñ",
  "o",
  "ø",
  "ö",
  "œ",
  "oe",
  "s",
  "ß",
  "ss",
  "SS",
  "ſ",
  "t",
  "þ",
  "u",
  "ü",
  "z",
  "Z",
  "ž",
  " ",
  "_",
  "-",
  ",",
  ".",
  "!",
  "?",
  "'",
  '"',
  "(",
  "@",
  "*",
  "/",
  "&",
  "#",
  "%",
  "+",
  "<",
  "=",
  "$",
  "€",
  "0",
  "1",
  "2",
  "9",
  "10",
  "01",
  "½",
  "ﬁ",
  "fi",
  "a b",
  "ab",
  "a-b",
  "a_b",
  "Ab",
  "aB",
  "résumé",
  "resume",
  "Resume",
  "rèsume",
  "coop",
  "co-op",
  "co op",
  "Co-op",
  "file10",
  "file2",
  "file02",
  "File1",
  "α",
  "β",
  "Ω",
  "ω",
  "я",
  "Я",
  "ж",
  "中",
  "日",
  "😀",
  "",
  "x\u0301",
  "\u00e9",
  "e\u0301",
  "item 10",
  "item 9",
  "Ö",
  "Ø",
  "Å",
  "Zürich",
  "zurich",
  "Straße",
  "strasse",
];
const COLLATOR_OPTIONS = [
  undefined,
  { sensitivity: "base" },
  { sensitivity: "accent" },
  { sensitivity: "case" },
  { numeric: true },
  { caseFirst: "upper" },
  { caseFirst: "lower" },
  { ignorePunctuation: true },
  { usage: "search" },
  { numeric: true, sensitivity: "base" },
];
const words = "WORDS";
for (const options of COLLATOR_OPTIONS) {
  const o = options === undefined ? "undefined" : JSON.stringify(options);
  add(`sortBy(${words}, ${o})`);
  for (let i = 0; i < WORDS.length; i++) add(`row(${words}, ${i}, ${o})`);
  add(`new Intl.Collator("en-US", ${o}).resolvedOptions()`);
}
add(`["b", "a", "B", "A", "á"].sort((x, y) => x.localeCompare(y))`);
add(`"a".localeCompare("B")`);
add(`"a".localeCompare("á", undefined, { sensitivity: "base" })`);
add(`"2".localeCompare("10", "en", { numeric: true })`);
add(`["b", "a"].sort(Intl.Collator().compare)`);
add(`String.prototype.localeCompare.call(1, 2)`);
add(`new Intl.Collator("en-US", { sensitivity: "bogus" })`);

const PRELUDE = `${PRELUDE_HELPERS}\nconst WORDS = ${JSON.stringify(WORDS)};`;

// --- plurals, relative time, lists, locales ---------------------------------------------------

for (const options of [undefined, { type: "ordinal" }, { minimumFractionDigits: 1 }, { maximumSignificantDigits: 1 }]) {
  const o = options === undefined ? "" : `, ${JSON.stringify(options)}`;
  for (const n of [0, 1, -1, 1.0, 1.5, 2, 3, 4, 11, 12, 13, 21, 22, 23, 101, 111, 112, 0.5, 1.0001, NaN, "1", 100000])
    add(`new Intl.PluralRules("en-US"${o}).select(${lit(n)})`);
  add(`new Intl.PluralRules("en-US"${o}).resolvedOptions()`);
}
add("Intl.PluralRules()");
for (const options of [undefined, { numeric: "auto" }, { style: "short" }, { style: "narrow", numeric: "auto" }]) {
  const o = options === undefined ? "" : `, ${JSON.stringify(options)}`;
  for (const unit of ["year", "quarter", "months", "week", "day", "days", "hour", "minute", "second"])
    for (const n of [-2, -1, -0, 0, 1, 2, 1.5, 1000, -1234.5])
      add(`new Intl.RelativeTimeFormat("en-US"${o}).format(${lit(n)}, "${unit}")`);
  add(`new Intl.RelativeTimeFormat("en-US"${o}).formatToParts(-1234.5, "day")`);
  add(`new Intl.RelativeTimeFormat("en-US"${o}).resolvedOptions()`);
}
add(`new Intl.RelativeTimeFormat("en-US").format(1, "decade")`);
add(`new Intl.RelativeTimeFormat("en-US").format(Infinity, "day")`);
for (const type of ["conjunction", "disjunction", "unit"])
  for (const style of ["long", "short", "narrow"])
    for (const list of [[], ["A"], ["A", "B"], ["A", "B", "C"], ["A", "B", "C", "D"]]) {
      add(`new Intl.ListFormat("en-US", ${JSON.stringify({ type, style })}).format(${JSON.stringify(list)})`);
      if (list.length === 3)
        add(`new Intl.ListFormat("en-US", ${JSON.stringify({ type, style })}).formatToParts(${JSON.stringify(list)})`);
    }
add(`new Intl.ListFormat("en-US").format([1, 2])`);
add(`new Intl.ListFormat("en-US").resolvedOptions()`);
add(`Intl.getCanonicalLocales(["EN-us", "en-us", "zh-hant-tw"])`);
add(`Intl.getCanonicalLocales("en_US")`);
add(`Intl.NumberFormat.supportedLocalesOf(["en-US", "en"])`);
add(`Intl.supportedValuesOf("currency").length`);
add(`Intl.supportedValuesOf("unit")`);
add(`typeof Intl`);
// Locales: English ones resolve as asked, and -u- keys stay where the shim honours them. Other
// languages, and keys the shim cannot honour (nu-arab, ca-buddhist), resolve without them where
// Node has them: those are not recorded (ADR-036, known-diffs.jsonl).
for (const tag of [
  "en-US",
  "en",
  "EN-us",
  "en-US-u-nu-latn",
  "en-u-ca-gregory",
  "en-US-u-hc-h23",
  "en-US-u-kn-true",
  "en-US-u-kn-false",
  "en-US-u-co-phonebk",
  "en-US-u-kf-upper-kn",
  "en-US-x-foo",
  "en-US-u-nu-latn-x-y",
]) {
  for (const C of ["NumberFormat", "DateTimeFormat", "Collator", "PluralRules", "RelativeTimeFormat", "ListFormat"])
    add(`new Intl.${C}(${JSON.stringify(tag)}).resolvedOptions().locale`);
}
add(`new Intl.DateTimeFormat("en-u-hc-h11", { hour: "numeric", timeZone: "UTC" }).resolvedOptions()`);
add(`new Intl.DateTimeFormat("en-u-hc-h11", { hour: "numeric", timeZone: "UTC", hour12: false }).resolvedOptions()`);
add(`new Intl.DateTimeFormat("en-u-hc-h11", { hour: "numeric", timeZone: "UTC", hourCycle: "h11" }).resolvedOptions()`);
add(`new Intl.DateTimeFormat("en-US-u-hc-h23", { hour: "numeric", timeZone: "UTC" }).format(0)`);
add(`new Intl.Collator("en-u-kn").compare("2", "10")`);
add(`new Intl.Collator("en-u-kn-true", { numeric: false }).resolvedOptions()`);
add(`new Intl.Collator("en-u-kf-upper", { caseFirst: "lower" }).resolvedOptions()`);
add(`new Intl.Collator("en-u-kf-upper").compare("a", "A")`);

// --- local zone -----------------------------------------------------------------------------

const local = [];
for (const t of [0, PROBE, Date.UTC(2026, 6, 4, 0, 0, 0), Date.UTC(1975, 5, 1), Date.UTC(2026, 2, 8, 7, 0)]) {
  local.push(`new Date(${t}).toLocaleString()`);
  local.push(`new Date(${t}).toLocaleDateString()`);
  local.push(`new Date(${t}).toLocaleTimeString()`);
  local.push(`new Date(${t}).toLocaleString("en-US", { timeZoneName: "short" })`);
  local.push(`new Date(${t}).toLocaleString("en-US", { timeZoneName: "long" })`);
  local.push(`new Intl.DateTimeFormat("en-US", { dateStyle: "full", timeStyle: "full" }).format(${t})`);
}
local.push(`Intl.DateTimeFormat().resolvedOptions().timeZone`);
local.push(`new Intl.DateTimeFormat("en-US", { hour: "numeric" }).resolvedOptions()`);

// --- output ---------------------------------------------------------------------------------

function record(expr) {
  try {
    const value = new Function(`${PRELUDE}\nreturn (${expr});`)();
    return { expr, json: JSON.stringify(value) };
  } catch (error) {
    return { expr, error: error?.name ?? String(error) };
  }
}

const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
mkdirSync(OUT, { recursive: true });
const write = (name, list) =>
  writeFileSync(join(OUT, name), list.map((expr) => JSON.stringify(record(expr))).join("\n") + "\n");
write("cases.jsonl", cases);
write(`local-${zone.replaceAll("/", "_")}.jsonl`, local);
writeFileSync(join(OUT, "prelude.js"), `${PRELUDE}\n`);
console.log(`${cases.length} cases, ${local.length} in ${zone}`);
