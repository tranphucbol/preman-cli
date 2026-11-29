// Writes js/intl-data.ts: the en-US data the Intl shim (js/intl.ts, ADR-036) formats with.
//
// Run with Node, whose ICU is the behaviour preman matches: `node crates/preman-scripts/js/intl-data.mjs`.
// Every table is read back out of Node's Intl rather than typed in, so regenerating after a Node
// upgrade is how the shim follows ICU. The output is CLDR data, under the Unicode licence.
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const OUT = join(dirname(fileURLToPath(import.meta.url)), "intl-data.ts");
const LOCALE = "en-US";
const TZDATA = "/usr/share/zoneinfo/tzdata.zi";
// The years a zone's rule is read from; a rule that changes inside them is kept as transitions.
const RULE_YEARS = [2024, 2025, 2026, 2027, 2028];
const TRANSITION_YEARS = [2010, 2040];
const HOUR = 3_600_000;
const MINUTE = 60_000;

// --- time zones ---------------------------------------------------------------------------

const offsetFormats = new Map();
function offsetAt(zone, t) {
  let format = offsetFormats.get(zone);
  if (!format) {
    format = new Intl.DateTimeFormat(LOCALE, {
      timeZone: zone,
      hourCycle: "h23",
      year: "numeric",
      month: "numeric",
      day: "numeric",
      hour: "numeric",
      minute: "numeric",
      era: "short",
    });
    offsetFormats.set(zone, format);
  }
  const parts = Object.fromEntries(format.formatToParts(t).map((p) => [p.type, p.value]));
  const year = parts.era === "BC" ? 1 - Number(parts.year) : Number(parts.year);
  const wall = Date.UTC(year, parts.month - 1, parts.day, parts.hour, parts.minute);
  return Math.round((wall - Math.floor(t / MINUTE) * MINUTE) / MINUTE);
}

function transitionsIn(zone, from, to) {
  const found = [];
  const step = 7 * 24 * HOUR;
  let t = from;
  let before = offsetAt(zone, t);
  while (t < to) {
    const next = Math.min(t + step, to);
    const after = offsetAt(zone, next);
    if (after !== before) {
      let lo = t;
      let hi = next;
      while (hi - lo > MINUTE) {
        const mid = lo + Math.floor((hi - lo) / 2 / MINUTE) * MINUTE;
        if (offsetAt(zone, mid) === before) lo = mid;
        else hi = mid;
      }
      found.push({ at: hi, from: before, to: offsetAt(zone, hi) });
      before = offsetAt(zone, hi);
      t = hi;
      continue;
    }
    t = next;
  }
  return found;
}

function daysInMonth(year, month) {
  return new Date(Date.UTC(year, month + 1, 0)).getUTCDate();
}

// A transition as the rule that produces it: month, a day the weekday falls on or after (or 32 for
// the month's last such weekday), the weekday, and the wall-clock minute in the offset before it.
function ruleCandidates(transition) {
  const wall = new Date(transition.at + transition.from * MINUTE);
  const year = wall.getUTCFullYear();
  const month = wall.getUTCMonth();
  const day = wall.getUTCDate();
  const minute = wall.getUTCHours() * 60 + wall.getUTCMinutes();
  const options = new Set();
  for (let after = Math.max(1, day - 6); after <= day; after++) options.add(after);
  if (day + 7 > daysInMonth(year, month)) options.add(32);
  return { month, weekday: wall.getUTCDay(), minute, options };
}

function inferRule(zone, offsets) {
  const perYear = RULE_YEARS.map((year) =>
    transitionsIn(zone, Date.UTC(year, 0, 1), Date.UTC(year + 1, 0, 1)),
  );
  if (perYear.some((list) => list.length !== 2)) return undefined;
  const rule = [];
  for (const index of [0, 1]) {
    const candidates = perYear.map((list) => ruleCandidates(list[index]));
    const [first] = candidates;
    const same = candidates.every(
      (c) => c.month === first.month && c.weekday === first.weekday && c.minute === first.minute,
    );
    if (!same) return undefined;
    const shared = [...first.options].filter((o) => candidates.every((c) => c.options.has(o)));
    if (shared.length === 0) return undefined;
    const after = shared.find((o) => o === 32 || (o - 1) % 7 === 0) ?? shared[0];
    rule.push(first.month, after, first.weekday, first.minute);
  }
  const [jan, jul] = offsets;
  if (perYear[0][0].from !== jan || perYear[0][0].to !== jul) return undefined;
  return rule;
}

const NAME_KINDS = ["short", "long", "shortGeneric", "longGeneric"];
function namesAt(zone, t) {
  return NAME_KINDS.map(
    (kind) =>
      new Intl.DateTimeFormat(LOCALE, { timeZone: zone, timeZoneName: kind })
        .formatToParts(t)
        .find((p) => p.type === "timeZoneName").value,
  );
}

function shortOffset(minutes) {
  const sign = minutes < 0 ? "-" : "+";
  const abs = Math.abs(minutes);
  const m = abs % 60;
  return `GMT${sign}${Math.floor(abs / 60)}${m ? `:${String(m).padStart(2, "0")}` : ""}`;
}
function longOffset(minutes) {
  const sign = minutes < 0 ? "-" : "+";
  const abs = Math.abs(minutes);
  return `GMT${sign}${String(Math.floor(abs / 60)).padStart(2, "0")}:${String(abs % 60).padStart(2, "0")}`;
}

function zoneNames() {
  const names = new Set(Intl.supportedValuesOf("timeZone"));
  for (const line of readFileSync(TZDATA, "utf8").split("\n")) {
    const [kind, a, b] = line.split(" ");
    if (kind === "Z") names.add(a);
    if (kind === "L") {
      names.add(a);
      names.add(b);
    }
  }
  for (let h = -14; h <= 12; h++) names.add(h === 0 ? "Etc/GMT" : `Etc/GMT${h > 0 ? "+" : ""}${h}`);
  return [...names].sort();
}

function canonical(name) {
  try {
    return new Intl.DateTimeFormat(LOCALE, { timeZone: name }).resolvedOptions().timeZone;
  } catch {
    return undefined;
  }
}

const strings = [];
const stringIndex = new Map();
function intern(value) {
  if (!stringIndex.has(value)) {
    stringIndex.set(value, strings.length);
    strings.push(value);
  }
  return stringIndex.get(value);
}

function zoneData() {
  const aliases = {};
  const zones = new Set();
  for (const name of zoneNames()) {
    const target = canonical(name);
    if (target === undefined) continue;
    zones.add(target);
    if (target !== name) aliases[name.toLowerCase()] = target;
  }
  const lines = [];
  for (const zone of [...zones].sort()) {
    const jan = Date.UTC(2026, 0, 15);
    const jul = Date.UTC(2026, 6, 15);
    const offsets = [offsetAt(zone, jan), offsetAt(zone, jul)];
    const names = [namesAt(zone, jan), namesAt(zone, jul)];
    const encodeNames = (list, offset) =>
      list
        .map((value, i) => {
          const fallback = i % 2 === 0 ? shortOffset(offset) : longOffset(offset);
          return value === fallback ? "" : intern(value);
        })
        .join(",");
    const fields = [zone, offsets[0], encodeNames(names[0], offsets[0])];
    const transitions = transitionsIn(
      zone,
      Date.UTC(TRANSITION_YEARS[0], 0, 1),
      Date.UTC(TRANSITION_YEARS[1], 0, 1),
    );
    const recent = transitionsIn(zone, Date.UTC(RULE_YEARS[0], 0, 1), Date.UTC(RULE_YEARS.at(-1) + 1, 0, 1));
    if (recent.length === 0 && offsets[0] === offsets[1]) {
      fields.push("", "", transitions.length ? transitionField(transitions) : "");
    } else {
      fields.push(offsets[1], encodeNames(names[1], offsets[1]));
      const rule = inferRule(zone, offsets);
      fields.push(rule ? `R${rule.join(".")}` : transitionField(transitions));
    }
    lines.push(fields.join(";"));
  }
  return { zones: lines.join("\n"), aliases };
}

// A zone with no steady rule keeps its transitions from 2010 to 2040 instead: minutes since the
// previous one (the first since the epoch) and the new offset, both in base 36, after the offset
// before the first.
function transitionField(transitions) {
  let previous = 0;
  const fields = transitions.map((t) => {
    const at = t.at / MINUTE;
    const field = `${(at - previous).toString(36)}.${t.to.toString(36)}`;
    previous = at;
    return field;
  });
  return `T${[transitions[0].from.toString(36), ...fields].join(".")}`;
}

// --- date and time patterns ---------------------------------------------------------------
//
// ICU picks a pattern for each mix of fields and widths, and appends the fields no pattern holds
// ("2026 (day: 2)"). Rather than port that search, every mix is read back as a template: field
// tokens (`%M` unpadded, `%MM` padded, `%L` a month name at the asked width) between literals.

const PROBE = Date.UTC(2026, 0, 2, 3, 4, 5, 6);
const ERA = [undefined, "narrow", "short", "long"];
const WEEKDAY = ERA;
const YEAR = [undefined, "numeric", "2-digit"];
const MONTH = [undefined, "numeric", "2-digit", "narrow", "short", "long"];
const DAY = YEAR;
const CLOCK = YEAR;
const DAY_PERIOD = ERA;
const CYCLES = ["h11", "h12", "h23", "h24"];
const STYLES = [undefined, "full", "long", "medium", "short"];
// A time no pattern of ICU's pairs with a weekday, so the join is the one every other time gets.
const JOIN_PROBE = { hour: "numeric", minute: "numeric", timeZoneName: "short" };

// The widths a style gives a name; anything else asks for its width itself.
const STYLE_WIDTHS = { full: "long", long: "long", medium: "short" };
const WIDTH_LENGTHS = { era: 2, month: 3, weekday: 3 };

// A name's token carries no width: it is the asked one, which this checks rather than assumes.
function name(token, type, value, options) {
  const asked = options[type] ?? STYLE_WIDTHS[options.dateStyle];
  const found = value.length === 1 ? "narrow" : value.length === WIDTH_LENGTHS[type] ? "short" : "long";
  if (asked !== found) throw new Error(`${type} ${value} is ${found}, not ${asked}: ${JSON.stringify(options)}`);
  return token;
}

function tokens(options) {
  const parts = new Intl.DateTimeFormat(LOCALE, { timeZone: "UTC", ...options }).formatToParts(PROBE);
  return parts.map(({ type, value }) => {
    const padded = value.length === 2 && value[0] === "0";
    switch (type) {
      case "literal":
        return value;
      case "era":
        return name("%G", type, value, options);
      case "year":
        return value.length === 2 ? "%yy" : "%y";
      case "month":
        return /^\d/.test(value) ? (padded ? "%MM" : "%M") : name("%L", type, value, options);
      case "day":
        return padded ? "%dd" : "%d";
      case "weekday":
        return name("%E", type, value, options);
      case "hour":
        return padded ? "%hh" : "%h";
      case "minute":
        return padded ? "%mm" : "%m";
      case "second":
        return padded ? "%ss" : "%s";
      case "fractionalSecond":
        return "%S";
      case "dayPeriod":
        return value === "AM" || value === "PM" ? "%a" : "%B";
      case "timeZoneName":
        return "%z";
      default:
        throw new Error(`unexpected part ${type}`);
    }
  });
}

function defined(options) {
  return Object.fromEntries(Object.entries(options).filter(([, v]) => v !== undefined));
}

function dateOptions(index) {
  let rest = index;
  const day = DAY[rest % 3];
  rest = Math.floor(rest / 3);
  const month = MONTH[rest % 6];
  rest = Math.floor(rest / 6);
  const year = YEAR[rest % 3];
  rest = Math.floor(rest / 3);
  const weekday = WEEKDAY[rest % 4];
  const era = ERA[Math.floor(rest / 4)];
  return defined({ era, weekday, year, month, day });
}
const DATE_KEYS = 4 * 4 * 3 * 6 * 3;

function timeOptions(index) {
  let rest = index;
  const zone = rest % 2;
  rest = Math.floor(rest / 2);
  const fraction = rest % 2;
  rest = Math.floor(rest / 2);
  const hourCycle = CYCLES[rest % 4];
  rest = Math.floor(rest / 4);
  const dayPeriod = DAY_PERIOD[rest % 4];
  rest = Math.floor(rest / 4);
  const second = CLOCK[rest % 3];
  rest = Math.floor(rest / 3);
  const minute = CLOCK[rest % 3];
  const hour = CLOCK[Math.floor(rest / 3)];
  return defined({
    hour,
    minute,
    second,
    dayPeriod,
    fractionalSecondDigits: fraction ? 3 : undefined,
    timeZoneName: zone ? "short" : undefined,
    hourCycle: hour || dayPeriod ? hourCycle : undefined,
  });
}
const TIME_KEYS = 3 * 3 * 3 * 4 * 4 * 2 * 2;

function datePatterns() {
  const templates = [];
  const templateIndex = new Map();
  const index = (template) => {
    const key = JSON.stringify(template);
    if (!templateIndex.has(key)) {
      templateIndex.set(key, templates.length);
      templates.push(template);
    }
    return String.fromCharCode(0x30 + templateIndex.get(key));
  };
  const empty = index([]);
  const date = [];
  const beforeTime = [];
  const glue = [];
  const mismatches = [];
  for (let i = 0; i < DATE_KEYS; i++) {
    const options = dateOptions(i);
    if (Object.keys(options).length === 0) {
      date.push(empty);
      beforeTime.push(empty);
      glue.push(empty);
      continue;
    }
    // The date as it reads alone and before a time, which differ once an era is in it (an era
    // alone is not a date field, so without a time it brings a whole date with it), and the
    // literal joining date and time.
    const joined = tokens({ ...options, ...JOIN_PROBE });
    const tail = tokens(JOIN_PROBE);
    const head = joined.slice(0, joined.length - tail.length);
    const between = head.at(-1);
    const fits =
      JSON.stringify(joined.slice(head.length)) === JSON.stringify(tail) &&
      typeof between === "string" &&
      !between.startsWith("%");
    if (!fits) mismatches.push(JSON.stringify(options));
    date.push(index(tokens(options)));
    beforeTime.push(index(head.slice(0, -1)));
    glue.push(index([between]));
  }
  const time = [];
  for (let i = 0; i < TIME_KEYS; i++) {
    const options = timeOptions(i);
    time.push(Object.keys(options).length === 0 ? empty : index(tokens(options)));
  }
  const styles = [];
  for (const dateStyle of STYLES)
    for (const timeStyle of STYLES)
      for (const hourCycle of CYCLES) {
        const options = defined({ dateStyle, timeStyle, hourCycle: timeStyle ? hourCycle : undefined });
        styles.push(dateStyle || timeStyle ? index(tokens(options)) : empty);
      }
  if (mismatches.length) throw new Error(`date + time not joined by one literal:\n  ${mismatches.join("\n  ")}`);
  return {
    templates,
    date: date.join(""),
    beforeTime: beforeTime.join(""),
    glue: glue.join(""),
    time: time.join(""),
    styles: styles.join(""),
  };
}

// --- numbers ------------------------------------------------------------------------------

function currencies() {
  const table = {};
  for (const code of Intl.supportedValuesOf("currency")) {
    const part = (options, value) =>
      new Intl.NumberFormat(LOCALE, { style: "currency", currency: code, ...options })
        .formatToParts(value)
        .find((p) => p.type === "currency").value;
    const digits = new Intl.NumberFormat(LOCALE, { style: "currency", currency: code }).resolvedOptions()
      .maximumFractionDigits;
    table[code] = [
      part({}, 1),
      part({ currencyDisplay: "narrowSymbol" }, 1),
      digits,
      part({ currencyDisplay: "name", maximumFractionDigits: 0 }, 1),
      part({ currencyDisplay: "name", maximumFractionDigits: 0 }, 2),
    ];
  }
  return table;
}

const NUMBER_PARTS = new Set(["integer", "group", "decimal", "fraction"]);
function patternOf(parts) {
  let out = "";
  let placed = false;
  for (const p of parts) {
    if (NUMBER_PARTS.has(p.type)) {
      if (!placed) out += "{0}";
      placed = true;
    } else out += p.value;
  }
  return out;
}

function units() {
  const table = {};
  for (const unit of Intl.supportedValuesOf("unit")) {
    table[unit] = ["short", "long", "narrow"].map((unitDisplay) => {
      const format = new Intl.NumberFormat(LOCALE, { style: "unit", unit, unitDisplay });
      return [patternOf(format.formatToParts(1)), patternOf(format.formatToParts(2))];
    });
  }
  return table;
}

// A compound unit ("kilometer-per-hour") is its numerator's pattern and a suffix per
// denominator, measured against a reference numerator. CLDR's own compounds ("mph") are listed
// whole, and a percent keeps only "%" in short and narrow, which the shim knows; anything else
// that does not compose stops the generator.
const UNIT_DISPLAYS = ["short", "long", "narrow"];
const PERCENT = "percent";
function compoundUnits(table) {
  const pattern = (unit, unitDisplay, n) =>
    patternOf(new Intl.NumberFormat(LOCALE, { style: "unit", unit, unitDisplay }).formatToParts(n));
  const names = Object.keys(table);
  const per = {};
  for (const b of names) {
    const reference = b === "meter" ? "foot" : "meter";
    per[b] = UNIT_DISPLAYS.map((display) => {
      const whole = pattern(`${reference}-per-${b}`, display, 2);
      const base = pattern(reference, display, 2);
      if (!whole.startsWith(base)) throw new Error(`${reference}-per-${b} does not compose: ${whole}`);
      return whole.slice(base.length);
    });
  }
  const compound = {};
  for (const a of names) {
    for (const b of names) {
      const unit = `${a}-per-${b}`;
      const actual = UNIT_DISPLAYS.map((display) => [pattern(unit, display, 1), pattern(unit, display, 2)]);
      const composed = UNIT_DISPLAYS.map((display, i) =>
        table[a][i].map((p) => (a === PERCENT && display !== "long" ? p : p + per[b][i])),
      );
      if (JSON.stringify(actual) === JSON.stringify(composed)) continue;
      if (a === PERCENT) throw new Error(`${unit} breaks the percent rule`);
      compound[unit] = actual;
    }
  }
  return { per, compound };
}

// --- relative time and lists --------------------------------------------------------------

const RELATIVE_UNITS = ["year", "quarter", "month", "week", "day", "hour", "minute", "second"];
function relativeTime() {
  const table = {};
  for (const style of ["long", "short", "narrow"]) {
    for (const unit of RELATIVE_UNITS) {
      const always = new Intl.RelativeTimeFormat(LOCALE, { style });
      const auto = new Intl.RelativeTimeFormat(LOCALE, { style, numeric: "auto" });
      const pattern = (value) =>
        always
          .formatToParts(value, unit)
          .map((p) => (p.type === "literal" ? p.value : "{0}"))
          .join("");
      const phrases = {};
      for (const value of [-2, -1, 0, 1, 2]) {
        const phrase = auto.format(value, unit);
        if (phrase !== always.format(value, unit)) phrases[value] = phrase;
      }
      table[`${style}:${unit}`] = [pattern(-1), pattern(-2), pattern(1), pattern(2), phrases];
    }
  }
  return table;
}

function lists() {
  const table = {};
  for (const type of ["conjunction", "disjunction", "unit"]) {
    for (const style of ["long", "short", "narrow"]) {
      const format = new Intl.ListFormat(LOCALE, { type, style });
      const between = (items, index) =>
        format
          .formatToParts(items)
          .filter((p) => p.type === "literal")
          .map((p) => p.value)[index];
      table[`${type}:${style}`] = [
        between(["A", "B"], 0),
        between(["A", "B", "C", "D"], 0),
        between(["A", "B", "C", "D"], 1),
        between(["A", "B", "C", "D"], 2),
      ];
    }
  }
  return table;
}

// --- collation ----------------------------------------------------------------------------

const COLLATION_RANGES = [
  [0x0000, 0x024f],
  [0x0250, 0x02ff],
  [0x0300, 0x036f],
  [0x0370, 0x03ff],
  [0x0400, 0x04ff],
  [0x1e00, 0x1eff],
  [0x2000, 0x206f],
  [0x20a0, 0x20c0],
  [0x2100, 0x215f],
  [0x2190, 0x21ff],
  [0x2200, 0x22ff],
];

function collation() {
  const base = new Intl.Collator(LOCALE, { sensitivity: "base" });
  const accent = new Intl.Collator(LOCALE, { sensitivity: "accent" });
  const variant = new Intl.Collator(LOCALE, { sensitivity: "variant" });
  const punctuation = new Intl.Collator(LOCALE, { ignorePunctuation: true });
  const chars = [];
  for (const [from, to] of COLLATION_RANGES)
    for (let c = from; c <= to; c++) {
      const ch = String.fromCodePoint(c);
      // Decomposed and compatibility characters the shim derives at run time, except the ones
      // ICU weighs apart from their decomposition (spacing accents, the long s).
      const compat = ch.normalize("NFKD");
      if (ch.normalize("NFD") !== ch || (compat !== ch && accent.compare(ch, compat) === 0)) continue;
      if (/\p{Cs}|\p{Cn}/u.test(ch)) continue;
      chars.push(ch);
    }
  const ignorable = [];
  const marks = [];
  const letters = [];
  for (const ch of chars) {
    if (variant.compare(ch, "") === 0) ignorable.push(ch);
    else if (/\p{M}/u.test(ch) && base.compare(`a${ch}`, "a") === 0) marks.push(ch);
    else letters.push(ch);
  }
  marks.sort((a, b) => accent.compare(`a${a}`, `a${b}`));
  const markWeight = new Map();
  let weight = 1;
  marks.forEach((m, i) => {
    if (i > 0 && accent.compare(`a${marks[i - 1]}`, `a${m}`) !== 0) weight++;
    markWeight.set(m, weight + 1);
  });

  const singles = [...letters].sort((a, b) => variant.compare(a, b) || (a < b ? -1 : 1));
  const formed = [];
  for (const ch of singles) {
    const last = formed.at(-1);
    if (last && base.compare(last[0], ch) === 0) last.push(ch);
    else formed.push([ch]);
  }
  // A letter that sorts as two (æ as ae, ß as ss) takes its case variants with it.
  const ascii = "abcdefghijklmnopqrstuvwxyz";
  const expansions = {};
  const groups = [];
  for (const group of formed) {
    let found;
    if (/\p{L}/u.test(group[0]))
      for (const a of ascii) for (const b of ascii) if (!found && base.compare(group[0], a + b) === 0) found = a + b;
    if (found) for (const ch of group) expansions[ch] = found;
    else groups.push(group);
  }

  // A letter that equals its group's first at the base level but not at the accent level carries
  // a secondary weight of its own, placed between the combining marks it sorts between.
  const pseudo = (ch, lead) => {
    let lo = 0;
    let hi = marks.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (accent.compare(`${lead}${marks[mid]}`, ch) < 0) lo = mid + 1;
      else hi = mid;
    }
    const below = lo > 0 ? markWeight.get(marks[lo - 1]) : 1;
    return below + 0.5;
  };
  const secondary = {};
  const tertiary = {};
  for (const group of groups) {
    const lead = group[0];
    for (const ch of group) {
      if (accent.compare(ch, lead) !== 0) secondary[ch] = pseudo(ch, lead);
      const peers = group.filter((o) => accent.compare(o, ch) === 0);
      const t = peers.indexOf(ch);
      if (t > 0) tertiary[ch] = t;
    }
  }
  const expansionData = {};
  for (const [ch, to] of Object.entries(expansions)) {
    const upper = ch !== ch.toLowerCase();
    const plain = upper ? to.toUpperCase() : to;
    const s = accent.compare(ch, to) !== 0 ? pseudo(ch, to[0]) : 0;
    expansionData[ch] = [plain, s];
  }
  const variable = groups.filter((g) => punctuation.compare(g[0], "") === 0).length;
  return {
    groups: groups.map((g) => g.join("")),
    marks: Object.fromEntries(markWeight),
    secondary,
    tertiary,
    expansions: expansionData,
    ignorable: ignorable.join(""),
    variable,
  };
}

// --- output -------------------------------------------------------------------------------

const { zones, aliases } = zoneData();
const unitTable = units();
const data = {
  ZONES: zones,
  ZONE_STRINGS: JSON.stringify(strings),
  ZONE_ALIASES: JSON.stringify(aliases),
  DATE_PATTERNS: JSON.stringify(datePatterns()),
  CURRENCIES: JSON.stringify(currencies()),
  UNITS: JSON.stringify(unitTable),
  COMPOUND_UNITS: JSON.stringify(compoundUnits(unitTable)),
  RELATIVE: JSON.stringify(relativeTime()),
  LISTS: JSON.stringify(lists()),
  COLLATION: JSON.stringify(collation()),
};
const header = `// generated by crates/preman-scripts/js/intl-data.mjs from Node ${process.version} (ICU ${process.versions.icu}, CLDR ${process.versions.cldr}, tz ${process.versions.tz}); do not edit
// Unicode CLDR and tz data: Unicode License v3 and public domain respectively.
// Each table is a JSON string, parsed on first use, so a script that never formats pays nothing.
`;
writeFileSync(
  OUT,
  header +
    Object.entries(data)
      .map(([name, value]) => `export const ${name} = ${JSON.stringify(value)};\n`)
      .join(""),
);
console.log(
  Object.entries(data)
    .map(([name, value]) => `${name} ${value.length}`)
    .join("\n"),
);
