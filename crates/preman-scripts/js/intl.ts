// @ts-nocheck
// The en-US `Intl` a script realm gets (ADR-036). QuickJS ships no Intl, and Node formats with
// ICU; this formats as Node's ICU does for en-US, from tables read out of Node by intl-data.mjs.
//
// Every locale formats as en-US and resolves to "en-US" unless it asked for "en" or "en-US": the
// ADR's known difference. Number, Date and String's locale methods route through it, so
// `toLocaleString` reads as it does in Node. Not here: formatRange, Segmenter, DisplayNames and
// Locale, and calendars or numbering systems other than gregory and latn.
//
// The module runs once per realm, so everything it makes belongs to the realm it installs into.
import {
  COLLATION,
  COMPOUND_UNITS,
  CURRENCIES,
  DATE_PATTERNS,
  LISTS,
  RELATIVE,
  UNITS,
  ZONE_ALIASES,
  ZONE_STRINGS,
  ZONES,
} from "./intl-data.ts";

const LOCALE = "en-US";
const ENGLISH = new Set(["en", "en-US"]);
const MINUTE = 60_000;
const MAX_TIME = 8.64e15;

function lazy(make) {
  let value;
  let made = false;
  return () => {
    if (!made) {
      value = make();
      made = true;
    }
    return value;
  };
}
const json = (text) => lazy(() => JSON.parse(text));
const currencies = json(CURRENCIES);
const units = json(UNITS);
const compoundUnits = json(COMPOUND_UNITS);
const PERCENT = "percent";
const PER = "-per-";

// [[short one, short other], [long ...], [narrow ...]] for a unit or a compound of two
// (intl-data.mjs says how a compound is put together).
function unitPatterns(unit) {
  const simple = units()[unit];
  if (simple) return simple;
  const { per, compound } = compoundUnits();
  if (compound[unit]) return compound[unit];
  const at = unit.indexOf(PER);
  const numerator = unit.slice(0, at);
  const suffixes = per[unit.slice(at + PER.length)];
  return units()[numerator].map((forms, i) =>
    forms.map((p) => (numerator === PERCENT && i !== 1 ? p : p + suffixes[i])),
  );
}
const relative = json(RELATIVE);
const lists = json(LISTS);
const zoneStrings = json(ZONE_STRINGS);
const datePatterns = json(DATE_PATTERNS);

// --- options --------------------------------------------------------------------------------

function define(target, values) {
  for (const key of Reflect.ownKeys(values)) {
    Object.defineProperty(target, key, {
      value: values[key],
      writable: true,
      enumerable: false,
      configurable: true,
    });
  }
}

function coerceOptions(options) {
  if (options === undefined) return Object.create(null);
  if (options === null) throw new TypeError("Cannot convert undefined or null to object");
  return Object(options);
}

function getOption(options, property, type, values, fallback, owner) {
  let value = options[property];
  if (value === undefined) return fallback;
  if (type === "boolean") return Boolean(value);
  value = String(value);
  if (values !== undefined && !values.includes(value)) {
    throw new RangeError(`Value ${value} out of range for Intl.${owner} options property ${property}`);
  }
  return value;
}

function defaultNumberOption(value, minimum, maximum, fallback, property) {
  if (value === undefined) return fallback;
  const number = Number(value);
  if (Number.isNaN(number) || number < minimum || number > maximum) {
    throw new RangeError(`${property} value is out of range.`);
  }
  return Math.floor(number);
}

function getNumberOption(options, property, minimum, maximum, fallback) {
  return defaultNumberOption(options[property], minimum, maximum, fallback, property);
}

// --- locales --------------------------------------------------------------------------------

const LANGUAGE_TAG =
  /^(?:[a-z]{2,3}|[a-z]{5,8})(?:-[a-z]{4})?(?:-(?:[a-z]{2}|\d{3}))?(?:-(?:[a-z\d]{5,8}|\d[a-z\d]{3}))*(?:-[a-wyz\d](?:-[a-z\d]{2,8})+)*(?:-x(?:-[a-z\d]{1,8})+)?$/i;

function canonicalTag(tag) {
  const subtags = tag.toLowerCase().split("-");
  let extension = false;
  return subtags
    .map((subtag, i) => {
      if (subtag.length === 1) extension = true;
      if (i === 0 || extension) return subtag;
      if (subtag.length === 4 && /^[a-z]/.test(subtag)) return subtag[0].toUpperCase() + subtag.slice(1);
      if (subtag.length === 2) return subtag.toUpperCase();
      return subtag;
    })
    .join("-");
}

function canonicalizeLocaleList(locales) {
  if (locales === undefined) return [];
  const list = typeof locales === "string" ? [locales] : Object(locales);
  const length = Math.min(Math.max(Math.trunc(Number(list.length)) || 0, 0), Number.MAX_SAFE_INTEGER);
  const seen = [];
  for (let k = 0; k < length; k++) {
    if (!(k in list)) continue;
    const tag = list[k];
    if (typeof tag !== "string" && (typeof tag !== "object" || tag === null)) {
      throw new TypeError("Language ID should be string or object.");
    }
    const text = String(tag);
    if (!LANGUAGE_TAG.test(text)) throw new RangeError(`Incorrect locale information provided`);
    const canonical = canonicalTag(text);
    if (!seen.includes(canonical)) seen.push(canonical);
  }
  return seen;
}

const withoutExtensions = (tag) => tag.replace(/-[a-wyz\d](?:-[a-z\d]{2,8})+|-x(?:-[a-z\d]{1,8})+/gi, "");

function resolveLocale(locales) {
  return resolveLocaleKeys(locales, NO_KEYS).locale;
}

const NO_KEYS = {};
const UNICODE_EXTENSION = /-u((?:-[a-z\d]{2,8})+?)(?=-[a-z\d](?:-|$)|$)/i;
const KEY = /^[a-z\d][a-z]$/i;

// The resolved locale and the -u- keys it keeps: a key stays when the shim honours its value
// (`relevant` lists them), as "en-US-u-nu-latn" does, and goes when it would promise more
// ("nu-arab"). `drop` names the keys an option overrode, which V8 removes from the tag.
function resolveLocaleKeys(locales, relevant, drop = []) {
  const [first] = canonicalizeLocaleList(locales);
  const base = first === undefined ? LOCALE : withoutExtensions(first);
  if (!ENGLISH.has(base)) return { locale: LOCALE, keys: {} };
  const keys = {};
  const subtags = (UNICODE_EXTENSION.exec(first)?.[1] ?? "").split("-").slice(1);
  for (let i = 0; i < subtags.length; i++) {
    if (!KEY.test(subtags[i])) continue;
    const key = subtags[i];
    const values = [];
    while (i + 1 < subtags.length && !KEY.test(subtags[i + 1])) values.push(subtags[++i]);
    const value = values.join("-") || "true";
    if (key in keys || !relevant[key]?.includes(value)) continue;
    keys[key] = value;
  }
  const kept = Object.entries(keys).filter(([key]) => !drop.includes(key));
  const extension = kept.map(([key, value]) => (value === "true" ? key : `${key}-${value}`)).join("-");
  return { locale: extension ? `${base}-u-${extension}` : base, keys };
}

function supportedLocalesOf(locales, options) {
  const requested = canonicalizeLocaleList(locales);
  if (options !== undefined)
    getOption(coerceOptions(options), "localeMatcher", "string", ["lookup", "best fit"], "best fit", "Locale");
  return requested.filter((tag) => ENGLISH.has(withoutExtensions(tag)));
}

const LOCALE_MATCHERS = ["lookup", "best fit"];
const TYPE_SEQUENCE = /^[a-z\d]{3,8}(?:-[a-z\d]{3,8})*$/i;

function readLocaleOptions(options, owner) {
  getOption(options, "localeMatcher", "string", LOCALE_MATCHERS, "best fit", owner);
}

function typeOption(options, property, owner) {
  const value = getOption(options, property, "string", undefined, undefined, owner);
  if (value !== undefined && !TYPE_SEQUENCE.test(value)) throw new RangeError(`Invalid ${property} : ${value}`);
}

// --- slots ----------------------------------------------------------------------------------

function slotsOf(store, owner, method) {
  return (receiver) => {
    const slots = typeof receiver === "object" && receiver !== null ? store.get(receiver) : undefined;
    if (slots === undefined) {
      throw new TypeError(
        `Method Intl.${owner}.prototype.${method} called on incompatible receiver ${String(receiver)}`,
      );
    }
    return slots;
  };
}

function boundGetter(store, owner, name, make) {
  const check = slotsOf(store, owner, name);
  return {
    get() {
      const slots = check(this);
      slots.bound ??= make(slots);
      return slots.bound;
    },
    enumerable: false,
    configurable: true,
  };
}

function constructor(owner, store, init, methods, callable) {
  const ctor = function (locales, options) {
    if (new.target === undefined && !callable) throw new TypeError(`Constructor Intl.${owner} requires 'new'`);
    const target = new.target === undefined ? Object.create(ctor.prototype) : this;
    store.set(target, init(locales, options));
    return target;
  };
  Object.defineProperty(ctor, "name", { value: owner });
  define(ctor, { supportedLocalesOf });
  define(ctor.prototype, methods);
  Object.defineProperty(ctor.prototype, Symbol.toStringTag, { value: `Intl.${owner}`, configurable: true });
  return ctor;
}

// --- decimals -------------------------------------------------------------------------------
//
// A number is a sign and decimal digits, `0.digits × 10^point`, so rounding is decimal as ICU's is:
// a double rounds from its shortest representation, a bigint or a numeric string from all of it.

function parseDecimal(text, negative) {
  let exponent = 0;
  let body = text;
  const e = body.search(/e/i);
  if (e >= 0) {
    exponent = Number(body.slice(e + 1));
    body = body.slice(0, e);
  }
  const dot = body.indexOf(".");
  const integer = dot < 0 ? body : body.slice(0, dot);
  let digits = integer + (dot < 0 ? "" : body.slice(dot + 1));
  let point = integer.length + exponent;
  const lead = digits.search(/[1-9]/);
  if (lead < 0) return { negative, digits: "", point: 0 };
  digits = digits.slice(lead).replace(/0+$/, "");
  point -= lead;
  return { negative, digits, point };
}

const NUMERIC_STRING = /^[+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?$/i;
const RADIX_STRING = /^0[xob][\da-f]+$/i;

// A value as ICU sees it: a decimal, or "nan" / "infinity" with a sign.
function toIntlMathematicalValue(value) {
  let primitive = value;
  if ((typeof primitive === "object" && primitive !== null) || typeof primitive === "function") {
    primitive = Object(primitive).valueOf();
    if (typeof primitive === "object" || typeof primitive === "function") primitive = Number(value);
  }
  if (typeof primitive === "bigint") {
    const negative = primitive < 0n;
    return parseDecimal((negative ? -primitive : primitive).toString(), negative);
  }
  if (typeof primitive === "string") {
    const text = primitive.trim();
    if (NUMERIC_STRING.test(text)) {
      const negative = text[0] === "-";
      return parseDecimal(text.replace(/^[+-]/, ""), negative);
    }
    if (RADIX_STRING.test(text)) return parseDecimal(BigInt(text).toString(), false);
    if (text === "") return parseDecimal("0", false);
    const number = Number(text);
    return numberValue(number);
  }
  return numberValue(Number(primitive));
}

function numberValue(number) {
  if (Number.isNaN(number)) return { nan: true };
  const negative = number < 0 || Object.is(number, -0);
  if (!Number.isFinite(number)) return { infinity: true, negative };
  return parseDecimal(Math.abs(number).toString(), negative);
}

const isZero = (dec) => dec.digits === "";

function shouldIncrement(mode, negative, half, odd) {
  switch (mode) {
    case "ceil":
      return !negative;
    case "floor":
      return negative;
    case "expand":
      return true;
    case "trunc":
      return false;
    case "halfCeil":
      return half > 0 || (half === 0 && !negative);
    case "halfFloor":
      return half > 0 || (half === 0 && negative);
    case "halfTrunc":
      return half > 0;
    case "halfEven":
      return half > 0 || (half === 0 && odd);
    default:
      return half >= 0;
  }
}

// Rounds to a multiple of `increment × 10^magnitude`.
function roundDecimal(dec, magnitude, increment, mode) {
  if (isZero(dec)) return dec;
  const scale = dec.digits.length - dec.point;
  const common = Math.max(scale, -magnitude);
  const value = BigInt(dec.digits) * 10n ** BigInt(common - scale);
  const unit = BigInt(increment) * 10n ** BigInt(magnitude + common);
  let quotient = value / unit;
  const remainder = value % unit;
  if (remainder !== 0n) {
    const twice = 2n * remainder;
    const half = twice > unit ? 1 : twice === unit ? 0 : -1;
    if (shouldIncrement(mode, dec.negative, half, quotient % 2n === 1n)) quotient += 1n;
  }
  const scaled = quotient * unit;
  if (scaled === 0n) return { negative: dec.negative, digits: "", point: 0 };
  const text = scaled.toString();
  return { negative: dec.negative, digits: text.replace(/0+$/, ""), point: text.length - common };
}

const shift = (dec, by) => (isZero(dec) ? dec : { ...dec, point: dec.point + by });

// --- number formatting ----------------------------------------------------------------------

const ROUNDING_INCREMENTS = [1, 2, 5, 10, 20, 25, 50, 100, 200, 250, 500, 1000, 2000, 2500, 5000];
const ROUNDING_MODES = [
  "ceil",
  "floor",
  "expand",
  "trunc",
  "halfCeil",
  "halfFloor",
  "halfExpand",
  "halfTrunc",
  "halfEven",
];

// ECMA-402 SetNumberFormatDigitOptions.
function digitOptions(slots, options, mnfdDefault, mxfdDefault, notation, owner) {
  const mnid = getNumberOption(options, "minimumIntegerDigits", 1, 21, 1);
  let mnfd = options.minimumFractionDigits;
  let mxfd = options.maximumFractionDigits;
  let mnsd = options.minimumSignificantDigits;
  let mxsd = options.maximumSignificantDigits;
  const increment = getNumberOption(options, "roundingIncrement", 1, 5000, 1);
  if (!ROUNDING_INCREMENTS.includes(increment)) throw new RangeError("roundingIncrement value is out of range.");
  const roundingMode = getOption(options, "roundingMode", "string", ROUNDING_MODES, "halfExpand", owner);
  const priority = getOption(
    options,
    "roundingPriority",
    "string",
    ["auto", "morePrecision", "lessPrecision"],
    "auto",
    owner,
  );
  const trailing = getOption(options, "trailingZeroDisplay", "string", ["auto", "stripIfInteger"], "auto", owner);
  if (increment !== 1) mxfdDefault = mnfdDefault;
  slots.minimumIntegerDigits = mnid;
  slots.roundingIncrement = increment;
  slots.roundingMode = roundingMode;
  slots.trailingZeroDisplay = trailing;
  const hasSd = mnsd !== undefined || mxsd !== undefined;
  const hasFd = mnfd !== undefined || mxfd !== undefined;
  let needSd = true;
  let needFd = true;
  if (priority === "auto") {
    needSd = hasSd;
    if (needSd || (!hasFd && notation === "compact")) needFd = false;
  }
  if (needSd) {
    if (hasSd) {
      mnsd = defaultNumberOption(mnsd, 1, 21, 1, "minimumSignificantDigits");
      mxsd = defaultNumberOption(mxsd, mnsd, 21, 21, "maximumSignificantDigits");
    } else {
      mnsd = 1;
      mxsd = 21;
    }
    slots.minimumSignificantDigits = mnsd;
    slots.maximumSignificantDigits = mxsd;
  }
  if (needFd) {
    if (hasFd) {
      mnfd = defaultNumberOption(mnfd, 0, 100, undefined, "minimumFractionDigits");
      mxfd = defaultNumberOption(mxfd, 0, 100, undefined, "maximumFractionDigits");
      if (mnfd === undefined) mnfd = Math.min(mnfdDefault, mxfd);
      else if (mxfd === undefined) mxfd = Math.max(mxfdDefault, mnfd);
      else if (mnfd > mxfd) throw new RangeError("maximumFractionDigits value is out of range.");
    } else {
      mnfd = mnfdDefault;
      mxfd = mxfdDefault;
    }
    slots.minimumFractionDigits = mnfd;
    slots.maximumFractionDigits = mxfd;
  }
  if (!needSd && !needFd) {
    slots.minimumFractionDigits = 0;
    slots.maximumFractionDigits = 0;
    slots.minimumSignificantDigits = 1;
    slots.maximumSignificantDigits = 2;
    slots.roundingType = "morePrecision";
    slots.roundingPriority = "morePrecision";
  } else if (priority === "auto") {
    slots.roundingType = hasSd ? "significantDigits" : "fractionDigits";
    slots.roundingPriority = "auto";
  } else {
    slots.roundingType = priority;
    slots.roundingPriority = priority;
  }
  if (increment !== 1) {
    if (slots.roundingType !== "fractionDigits") {
      throw new TypeError("For roundingIncrement, roundingPriority must be auto and significant digits unset.");
    }
    if (slots.maximumFractionDigits !== slots.minimumFractionDigits) {
      throw new RangeError("maximumFractionDigits value is out of range.");
    }
  }
}

function roundFixed(slots, dec) {
  const rounded = roundDecimal(dec, -slots.maximumFractionDigits, slots.roundingIncrement, slots.roundingMode);
  return { dec: rounded, minFraction: slots.minimumFractionDigits, magnitude: -slots.maximumFractionDigits };
}

function roundPrecision(slots, dec) {
  const precision = slots.maximumSignificantDigits;
  if (isZero(dec)) {
    return { dec, minFraction: slots.minimumSignificantDigits - 1, magnitude: 1 - precision };
  }
  const rounded = roundDecimal(dec, dec.point - precision, 1, slots.roundingMode);
  const point = isZero(rounded) ? 1 : rounded.point;
  return {
    dec: rounded,
    minFraction: Math.max(0, slots.minimumSignificantDigits - point),
    magnitude: point - precision,
  };
}

// ECMA-402 FormatNumericToString's rounding: the digits and how many fraction digits to show.
function roundNumber(slots, dec) {
  switch (slots.roundingType) {
    case "significantDigits":
      return roundPrecision(slots, dec);
    case "fractionDigits":
      return roundFixed(slots, dec);
    default: {
      const s = roundPrecision(slots, dec);
      const f = roundFixed(slots, dec);
      const sMorePrecise = s.magnitude <= f.magnitude;
      if (slots.roundingType === "morePrecision") return sMorePrecise ? s : f;
      return sMorePrecise ? f : s;
    }
  }
}

function digitsOf(slots, rounded) {
  const { dec, minFraction } = rounded;
  const { digits, point } = dec;
  let integer = point > 0 ? digits.slice(0, point).padEnd(point, "0") : "";
  let fraction = point < 0 ? "0".repeat(-point) + digits : digits.slice(Math.max(point, 0));
  if (fraction.length < minFraction) fraction = fraction.padEnd(minFraction, "0");
  if (slots.trailingZeroDisplay === "stripIfInteger" && /^0*$/.test(fraction)) fraction = "";
  integer = integer.padStart(slots.minimumIntegerDigits, "0");
  return { integer, fraction };
}

const COMPACT_SHORT = ["", "K", "M", "B", "T"];
const COMPACT_LONG = ["", " thousand", " million", " billion", " trillion"];
const compactMultiplier = (magnitude) => (magnitude < 3 ? 0 : Math.min(Math.floor(magnitude / 3), 4) * 3);

// The rounded digits, and the power of ten taken out of them for compact or scientific notation.
function roundForNotation(slots, dec) {
  if (slots.notation === "standard" || isZero(dec)) return { rounded: roundNumber(slots, dec), exponent: 0 };
  const scientific = slots.notation !== "compact";
  const choose = (magnitude) =>
    scientific
      ? slots.notation === "engineering"
        ? Math.floor(magnitude / 3) * 3
        : magnitude
      : compactMultiplier(magnitude);
  const magnitude = dec.point - 1;
  let exponent = choose(magnitude);
  let rounded = roundNumber(slots, shift(dec, -exponent));
  if (isZero(rounded.dec) || rounded.dec.point - 1 === magnitude - exponent) return { rounded, exponent };
  const next = choose(magnitude + 1);
  if (next === exponent) return { rounded, exponent };
  rounded = roundNumber(slots, shift(rounded.dec, exponent - next));
  exponent = next;
  return { rounded, exponent };
}

function groupInteger(slots, integer, parts) {
  const grouping = slots.useGrouping;
  const minimum = grouping === "min2" ? 5 : 4;
  if (grouping === false || integer.length < minimum) {
    parts.push({ type: "integer", value: integer });
    return;
  }
  const head = integer.length % 3 || 3;
  parts.push({ type: "integer", value: integer.slice(0, head) });
  for (let i = head; i < integer.length; i += 3) {
    parts.push({ type: "group", value: "," });
    parts.push({ type: "integer", value: integer.slice(i, i + 3) });
  }
}

function signOf(slots, value, zero) {
  switch (slots.signDisplay) {
    case "never":
      return "";
    case "always":
      return value.negative ? "-" : "+";
    case "exceptZero":
      return zero ? "" : value.negative ? "-" : "+";
    case "negative":
      return value.negative && !zero ? "-" : "";
    default:
      return value.negative ? "-" : "";
  }
}

const SYMBOL_END = /\p{S}$/u;
const NBSP = "\u00a0";

function currencyData(code) {
  return currencies()[code] ?? [code, code, 2, code, code];
}

function pluralOne(number) {
  return number === "1";
}

function formatToPartsNumber(slots, x) {
  const value = toIntlMathematicalValue(x);
  const parts = [];
  const numberParts = [];
  let plainNumber;
  let zero = false;
  let shifted = 0;
  if (value.nan) {
    numberParts.push({ type: "nan", value: "NaN" });
    plainNumber = "NaN";
  } else if (value.infinity) {
    numberParts.push({ type: "infinity", value: "∞" });
    plainNumber = "∞";
  } else {
    let dec = value;
    if (slots.style === "percent") dec = shift(dec, 2);
    const { rounded, exponent } = roundForNotation(slots, dec);
    zero = isZero(rounded.dec);
    shifted = exponent;
    const { integer, fraction } = digitsOf(slots, rounded);
    groupInteger(slots, integer, numberParts);
    if (fraction) numberParts.push({ type: "decimal", value: "." }, { type: "fraction", value: fraction });
    plainNumber = fraction ? `${integer}.${fraction}` : integer;
    if (slots.notation === "compact") {
      const index = exponent / 3;
      if (index > 0) {
        if (slots.compactDisplay === "long" && slots.style !== "currency") {
          numberParts.push({ type: "literal", value: " " }, { type: "compact", value: COMPACT_LONG[index].slice(1) });
        } else numberParts.push({ type: "compact", value: COMPACT_SHORT[index] });
      }
    } else if (slots.notation !== "standard") {
      numberParts.push({ type: "exponentSeparator", value: "E" });
      if (exponent < 0) numberParts.push({ type: "exponentMinusSign", value: "-" });
      numberParts.push({ type: "exponentInteger", value: String(Math.abs(exponent)) });
    }
  }
  // NaN takes a sign only when every number does.
  const sign = value.nan ? (slots.signDisplay === "always" ? "+" : "") : signOf(slots, value, zero);
  // "1K feet", "1E3 feet": the plural follows the number as shown, exponent included.
  const one = shifted === 0 && pluralOne(plainNumber);
  const accounting = slots.style === "currency" && slots.currencySign === "accounting" && sign === "-";
  if (accounting) parts.push({ type: "literal", value: "(" });
  else if (sign) parts.push({ type: sign === "-" ? "minusSign" : "plusSign", value: sign });
  if (slots.style === "currency" && slots.currencyDisplay !== "name") {
    const [symbol, narrow] = currencyData(slots.currency);
    const text =
      slots.currencyDisplay === "code" ? slots.currency : slots.currencyDisplay === "narrowSymbol" ? narrow : symbol;
    parts.push({ type: "currency", value: text });
    if (!SYMBOL_END.test(text) && numberParts[0].type === "integer") parts.push({ type: "literal", value: NBSP });
    parts.push(...numberParts);
  } else {
    parts.push(...numberParts);
  }
  if (slots.style === "percent") parts.push({ type: "percentSign", value: "%" });
  if (slots.style === "currency" && slots.currencyDisplay === "name") {
    const [, , , singular, other] = currencyData(slots.currency);
    parts.push({ type: "literal", value: " " }, { type: "currency", value: one ? singular : other });
  }
  if (slots.style === "unit") {
    const widths = { short: 0, long: 1, narrow: 2 };
    const pattern = unitPatterns(slots.unit)[widths[slots.unitDisplay]][one ? 0 : 1];
    const after = pattern.slice(pattern.indexOf("{0}") + 3);
    const before = pattern.slice(0, pattern.indexOf("{0}"));
    if (before) parts.splice(sign && !accounting ? 1 : 0, 0, ...unitParts(before));
    parts.push(...unitParts(after));
  }
  if (accounting) parts.push({ type: "literal", value: ")" });
  return parts;
}

function unitParts(text) {
  const match = /^(\s*)(.*?)(\s*)$/su.exec(text);
  const out = [];
  if (match[1]) out.push({ type: "literal", value: match[1] });
  if (match[2]) out.push({ type: "unit", value: match[2] });
  if (match[3]) out.push({ type: "literal", value: match[3] });
  return out;
}

const joinParts = (parts) => parts.map((part) => part.value).join("");

const SANCTIONED_UNITS = lazy(() => new Set(Object.keys(units())));

function isWellFormedUnit(unit) {
  const known = SANCTIONED_UNITS();
  if (known.has(unit)) return true;
  const per = unit.indexOf(PER);
  return per > 0 && known.has(unit.slice(0, per)) && known.has(unit.slice(per + PER.length));
}

const numberSlots = new WeakMap();

const NUMBER_KEYS = { nu: ["latn"] };

function initNumberFormat(locales, input) {
  const { locale } = resolveLocaleKeys(locales, NUMBER_KEYS);
  const options = coerceOptions(input);
  const owner = "NumberFormat";
  readLocaleOptions(options, owner);
  typeOption(options, "numberingSystem", owner);
  const slots = { locale };
  slots.style = getOption(options, "style", "string", ["decimal", "percent", "currency", "unit"], "decimal", owner);
  let currency = getOption(options, "currency", "string", undefined, undefined, owner);
  if (currency !== undefined && !/^[a-z]{3}$/i.test(currency))
    throw new RangeError(`Invalid currency code : ${currency}`);
  const currencyDisplay = getOption(
    options,
    "currencyDisplay",
    "string",
    ["code", "symbol", "narrowSymbol", "name"],
    "symbol",
    owner,
  );
  const currencySign = getOption(options, "currencySign", "string", ["standard", "accounting"], "standard", owner);
  const unit = getOption(options, "unit", "string", undefined, undefined, owner);
  if (unit !== undefined && !isWellFormedUnit(unit))
    throw new RangeError(`Invalid unit argument for Intl.NumberFormat() '${unit}'`);
  const unitDisplay = getOption(options, "unitDisplay", "string", ["short", "narrow", "long"], "short", owner);
  if (slots.style === "currency") {
    if (currency === undefined) throw new TypeError("Currency code is required with currency style.");
    currency = currency.toUpperCase();
    Object.assign(slots, { currency, currencyDisplay, currencySign });
  }
  if (slots.style === "unit") {
    if (unit === undefined) throw new TypeError("Unit is required with unit style.");
    Object.assign(slots, { unit, unitDisplay });
  }
  slots.notation = getOption(
    options,
    "notation",
    "string",
    ["standard", "scientific", "engineering", "compact"],
    "standard",
    owner,
  );
  let mnfdDefault = 0;
  let mxfdDefault = slots.style === "percent" ? 0 : 3;
  if (slots.style === "currency" && slots.notation === "standard") {
    mnfdDefault = mxfdDefault = currencyData(currency)[2];
  }
  digitOptions(slots, options, mnfdDefault, mxfdDefault, slots.notation, owner);
  const compactDisplay = getOption(options, "compactDisplay", "string", ["short", "long"], "short", owner);
  if (slots.notation === "compact") slots.compactDisplay = compactDisplay;
  slots.useGrouping = groupingOption(options, slots.notation === "compact" ? "min2" : "auto");
  slots.signDisplay = getOption(
    options,
    "signDisplay",
    "string",
    ["auto", "never", "always", "exceptZero", "negative"],
    "auto",
    owner,
  );
  return slots;
}

function groupingOption(options, fallback) {
  const value = options.useGrouping;
  if (value === undefined) return fallback;
  if (value === true) return "always";
  if (!value) return false;
  const text = String(value);
  if (text === "true" || text === "false") return fallback;
  if (!["min2", "auto", "always"].includes(text)) {
    throw new RangeError(`Value ${text} out of range for Intl.NumberFormat options property useGrouping`);
  }
  return text;
}

const NUMBER_RESOLVED = [
  "locale",
  "numberingSystem",
  "style",
  "currency",
  "currencyDisplay",
  "currencySign",
  "unit",
  "unitDisplay",
  "minimumIntegerDigits",
  "minimumFractionDigits",
  "maximumFractionDigits",
  "minimumSignificantDigits",
  "maximumSignificantDigits",
  "useGrouping",
  "notation",
  "compactDisplay",
  "signDisplay",
  "roundingIncrement",
  "roundingMode",
  "roundingPriority",
  "trailingZeroDisplay",
];

function resolvedFrom(slots, keys, extra) {
  const out = {};
  for (const key of keys) {
    const value = key === "numberingSystem" ? "latn" : key === "calendar" ? "gregory" : slots[key];
    if (value !== undefined) out[key] = value;
  }
  return Object.assign(out, extra);
}

const numberSlotsOf = (method) => slotsOf(numberSlots, "NumberFormat", method);
const formatParts = numberSlotsOf("formatToParts");
const resolvedNumber = numberSlotsOf("resolvedOptions");

const NumberFormat = constructor(
  "NumberFormat",
  numberSlots,
  initNumberFormat,
  {
    formatToParts(value) {
      return formatToPartsNumber(formatParts(this), value);
    },
    resolvedOptions() {
      return resolvedFrom(resolvedNumber(this), NUMBER_RESOLVED);
    },
  },
  true,
);
Object.defineProperty(
  NumberFormat.prototype,
  "format",
  boundGetter(numberSlots, "NumberFormat", "format", (slots) => {
    const format = (value) => joinParts(formatToPartsNumber(slots, value));
    return format;
  }),
);

// --- plural rules ---------------------------------------------------------------------------

const pluralSlots = new WeakMap();

// ICU keeps plural rules for "en" alone.
const PLURAL_LOCALE = "en";

function initPluralRules(locales, input) {
  resolveLocale(locales);
  const locale = PLURAL_LOCALE;
  const options = coerceOptions(input);
  readLocaleOptions(options, "PluralRules");
  const slots = { locale, notation: "standard" };
  slots.type = getOption(options, "type", "string", ["cardinal", "ordinal"], "cardinal", "PluralRules");
  digitOptions(slots, options, 0, 3, "standard", "PluralRules");
  return slots;
}

function pluralCategory(slots, value) {
  const number = Number(value);
  if (!Number.isFinite(number)) return "other";
  const rounded = roundNumber(slots, numberValue(Math.abs(number)));
  const { integer, fraction } = digitsOf({ ...slots, trailingZeroDisplay: slots.trailingZeroDisplay }, rounded);
  if (slots.type === "cardinal") return integer.replace(/^0+(?=\d)/, "") === "1" && fraction === "" ? "one" : "other";
  if (/[1-9]/.test(fraction)) return "other";
  const n = Number(BigInt(integer) % 100n);
  if (n % 10 === 1 && n !== 11) return "one";
  if (n % 10 === 2 && n !== 12) return "two";
  if (n % 10 === 3 && n !== 13) return "few";
  return "other";
}

const pluralSelect = slotsOf(pluralSlots, "PluralRules", "select");
const pluralResolved = slotsOf(pluralSlots, "PluralRules", "resolvedOptions");
const PluralRules = constructor(
  "PluralRules",
  pluralSlots,
  initPluralRules,
  {
    select(value) {
      return pluralCategory(pluralSelect(this), value);
    },
    resolvedOptions() {
      const slots = pluralResolved(this);
      const categories = slots.type === "cardinal" ? ["one", "other"] : ["few", "one", "two", "other"];
      const keys = [
        "locale",
        "type",
        "minimumIntegerDigits",
        "minimumFractionDigits",
        "maximumFractionDigits",
        "minimumSignificantDigits",
        "maximumSignificantDigits",
      ];
      return Object.assign(resolvedFrom(slots, keys), {
        pluralCategories: categories,
        roundingIncrement: slots.roundingIncrement,
        roundingMode: slots.roundingMode,
        roundingPriority: slots.roundingPriority,
        trailingZeroDisplay: slots.trailingZeroDisplay,
      });
    },
  },
  false,
);

// --- relative time --------------------------------------------------------------------------

const relativeSlots = new WeakMap();
const RELATIVE_UNITS = ["year", "quarter", "month", "week", "day", "hour", "minute", "second"];

function initRelativeTimeFormat(locales, input) {
  const { locale } = resolveLocaleKeys(locales, NUMBER_KEYS);
  const options = coerceOptions(input);
  const owner = "RelativeTimeFormat";
  readLocaleOptions(options, owner);
  typeOption(options, "numberingSystem", owner);
  return {
    locale,
    style: getOption(options, "style", "string", ["long", "short", "narrow"], "long", owner),
    numeric: getOption(options, "numeric", "string", ["always", "auto"], "always", owner),
    number: initNumberFormat(locale, undefined),
  };
}

function relativeParts(slots, value, unitInput) {
  const number = Number(value);
  let unit = String(unitInput);
  if (unit.endsWith("s")) unit = unit.slice(0, -1);
  if (!RELATIVE_UNITS.includes(unit)) throw new RangeError(`Invalid unit argument for format() '${String(unitInput)}'`);
  if (!Number.isFinite(number)) throw new RangeError("Invalid time value");
  const [pastOne, pastOther, futureOne, futureOther, phrases] = relative()[`${slots.style}:${unit}`];
  if (slots.numeric === "auto" && Object.hasOwn(phrases, String(number))) {
    return [{ type: "literal", value: phrases[String(number)] }];
  }
  const past = number < 0 || Object.is(number, -0);
  const numberParts = formatToPartsNumber(slots.number, Math.abs(number));
  const one = pluralOne(joinParts(numberParts));
  const pattern = past ? (one ? pastOne : pastOther) : one ? futureOne : futureOther;
  const at = pattern.indexOf("{0}");
  const parts = [];
  if (at > 0) parts.push({ type: "literal", value: pattern.slice(0, at) });
  for (const part of numberParts) parts.push({ ...part, unit });
  if (at + 3 < pattern.length) parts.push({ type: "literal", value: pattern.slice(at + 3) });
  return parts;
}

const relativeOf = (method) => slotsOf(relativeSlots, "RelativeTimeFormat", method);
const relativeFormat = relativeOf("format");
const relativeFormatToParts = relativeOf("formatToParts");
const relativeResolved = relativeOf("resolvedOptions");
const RelativeTimeFormat = constructor(
  "RelativeTimeFormat",
  relativeSlots,
  initRelativeTimeFormat,
  {
    format(value, unit) {
      return joinParts(relativeParts(relativeFormat(this), value, unit));
    },
    formatToParts(value, unit) {
      return relativeParts(relativeFormatToParts(this), value, unit);
    },
    resolvedOptions() {
      const slots = relativeResolved(this);
      return { locale: slots.locale, style: slots.style, numeric: slots.numeric, numberingSystem: "latn" };
    },
  },
  false,
);

// --- lists ----------------------------------------------------------------------------------

const listSlots = new WeakMap();

function initListFormat(locales, input) {
  const locale = resolveLocale(locales);
  if (input !== undefined && (typeof input !== "object" || input === null)) {
    throw new TypeError("Options must be an object");
  }
  const options = coerceOptions(input);
  readLocaleOptions(options, "ListFormat");
  return {
    locale,
    type: getOption(options, "type", "string", ["conjunction", "disjunction", "unit"], "conjunction", "ListFormat"),
    style: getOption(options, "style", "string", ["long", "short", "narrow"], "long", "ListFormat"),
  };
}

function listParts(slots, items) {
  const strings = [];
  if (items !== undefined) {
    for (const item of items) {
      if (typeof item !== "string") throw new TypeError(`Iterable yielded ${String(item)} which is not a string`);
      strings.push(item);
    }
  }
  const [pair, start, middle, end] = lists()[`${slots.type}:${slots.style}`];
  const parts = [];
  strings.forEach((value, i) => {
    if (i > 0) {
      const literal = strings.length === 2 ? pair : i === 1 ? start : i === strings.length - 1 ? end : middle;
      parts.push({ type: "literal", value: literal });
    }
    parts.push({ type: "element", value });
  });
  return parts;
}

const listOf = (method) => slotsOf(listSlots, "ListFormat", method);
const listFormat = listOf("format");
const listFormatToParts = listOf("formatToParts");
const listResolved = listOf("resolvedOptions");
const ListFormat = constructor(
  "ListFormat",
  listSlots,
  initListFormat,
  {
    format(items) {
      return joinParts(listParts(listFormat(this), items));
    },
    formatToParts(items) {
      return listParts(listFormatToParts(this), items);
    },
    resolvedOptions() {
      const slots = listResolved(this);
      return { locale: slots.locale, type: slots.type, style: slots.style };
    },
  },
  false,
);

// --- collation ------------------------------------------------------------------------------
//
// A string becomes collation elements, each a primary (the letter), a secondary (accents) and a
// tertiary (case) weight, compared level by level as UCA does. The weights are positions in
// Node's own order of a repertoire of Latin, Greek, Cyrillic and common symbols; a character
// outside it sorts after them all by code point.

const collation = lazy(() => {
  const data = JSON.parse(COLLATION);
  const letters = new Map();
  data.groups.forEach((group, index) => {
    for (const ch of group) {
      letters.set(ch, { p: index + 1, s: 1, t: data.tertiary[ch] ?? 0, pseudo: data.secondary[ch] });
    }
  });
  const currency = data.groups.findIndex((group) => CURRENCY_SIGN.test(group));
  return {
    letters,
    symbols: currency + 1 - SYMBOL_GAP,
    marks: data.marks,
    expansions: data.expansions,
    ignorable: new Set(data.ignorable),
    variable: data.variable,
    implicit: data.groups.length + 1,
    zero: letters.get("0").p,
  };
});

const COMPAT_TERTIARY = 0.25;
const CURRENCY_SIGN = /^\p{Sc}/u;
const SYMBOL = /\p{S}/u;
// An emoji or other symbol the table does not list sorts with the symbols, after the ones it
// lists and before the currency signs, by code point, as in the root collation.
const SYMBOL_GAP = 0.5;
const CODE_POINT_SPREAD = 1e-7;
const isUpper = (ch) => ch !== ch.toLowerCase();

function elementsOf(text, slots) {
  const table = collation();
  const out = [];
  const push = (ch, bump) => {
    if (table.ignorable.has(ch)) return;
    const mark = table.marks[ch];
    if (mark !== undefined) {
      out.push({ p: 0, s: mark, t: 0, c: 0 });
      return;
    }
    const expansion = table.expansions[ch];
    if (expansion !== undefined) {
      const [plain, pseudo] = expansion;
      [...plain].forEach((c, i) => {
        push(c, bump + (i === 0 ? 0.5 : 0));
        if (i === 0 && pseudo) out.push({ p: 0, s: pseudo, t: 0, c: 0 });
      });
      return;
    }
    const letter = table.letters.get(ch);
    if (letter !== undefined) {
      if (slots.ignorePunctuation && letter.p <= table.variable) return;
      out.push({ p: letter.p, s: 1, t: letter.t, b: bump, c: isUpper(ch) ? 1 : 0 });
      if (letter.pseudo) out.push({ p: 0, s: letter.pseudo, t: 0, c: 0 });
      return;
    }
    const compat = ch.normalize("NFKD");
    if (compat !== ch) {
      for (const c of compat) push(c, bump + COMPAT_TERTIARY);
      return;
    }
    const code = ch.codePointAt(0);
    const p = SYMBOL.test(ch) ? table.symbols + code * CODE_POINT_SPREAD : table.implicit + code;
    out.push({ p, s: 1, t: 0, b: bump, c: isUpper(ch) ? 1 : 0 });
  };
  const chars = [...text.normalize("NFD")];
  for (let i = 0; i < chars.length; i++) {
    const ch = chars[i];
    if (slots.numeric && ch >= "0" && ch <= "9") {
      let j = i;
      while (j < chars.length && chars[j] >= "0" && chars[j] <= "9") j++;
      const run = chars
        .slice(i, j)
        .join("")
        .replace(/^0+(?=\d)/, "");
      out.push({ p: table.zero + run.length * 1e-6, s: 1, t: 0, c: 0 });
      for (const digit of run) out.push({ p: table.letters.get(digit).p, s: 1, t: 0, c: 0 });
      i = j - 1;
      continue;
    }
    push(ch, 0);
  }
  return out;
}

function compareLevel(a, b) {
  const length = Math.min(a.length, b.length);
  for (let i = 0; i < length; i++) if (a[i] !== b[i]) return a[i] < b[i] ? -1 : 1;
  return a.length === b.length ? 0 : a.length < b.length ? -1 : 1;
}

function collate(slots, x, y) {
  const a = elementsOf(String(x), slots);
  const b = elementsOf(String(y), slots);
  const primaries = (list) => list.filter((e) => e.p !== 0).map((e) => e.p);
  const result = compareLevel(primaries(a), primaries(b));
  if (result !== 0 || slots.sensitivity === "base") return result;
  const sign = slots.caseFirst === "upper" ? -1 : 1;
  // caseFirst turns the case order around, not a compatibility form's place after its letters.
  const tertiaries = (list) => list.filter((e) => e.p !== 0).map((e) => sign * e.t + (e.b ?? 0));
  // The case level weighs upper against lower only: æ and ae, Æ and AE are equal there.
  const cases = (list) => list.filter((e) => e.p !== 0).map((e) => sign * e.c);
  if (slots.sensitivity === "case") return compareLevel(cases(a), cases(b));
  const secondary = compareLevel(
    a.map((e) => e.s),
    b.map((e) => e.s),
  );
  if (secondary !== 0 || slots.sensitivity === "accent") return secondary;
  return compareLevel(tertiaries(a), tertiaries(b));
}

const collatorSlots = new WeakMap();

const COLLATOR_KEYS = { kf: ["upper", "lower", "false"], kn: ["true", "false"] };

function initCollator(locales, input) {
  const { locale, keys } = resolveLocaleKeys(locales, COLLATOR_KEYS);
  const options = coerceOptions(input);
  const owner = "Collator";
  const usage = getOption(options, "usage", "string", ["sort", "search"], "sort", owner);
  readLocaleOptions(options, owner);
  typeOption(options, "collation", owner);
  const numeric = getOption(options, "numeric", "boolean", undefined, keys.kn === "true", owner);
  const caseFirst = getOption(options, "caseFirst", "string", ["upper", "lower", "false"], keys.kf ?? "false", owner);
  const sensitivity = getOption(
    options,
    "sensitivity",
    "string",
    ["base", "accent", "case", "variant"],
    "variant",
    owner,
  );
  const ignorePunctuation = getOption(options, "ignorePunctuation", "boolean", undefined, false, owner);
  return { locale, usage, sensitivity, ignorePunctuation, numeric, caseFirst };
}

const collatorResolved = slotsOf(collatorSlots, "Collator", "resolvedOptions");
const Collator = constructor(
  "Collator",
  collatorSlots,
  initCollator,
  {
    resolvedOptions() {
      const slots = collatorResolved(this);
      return {
        locale: slots.locale,
        usage: slots.usage,
        sensitivity: slots.sensitivity,
        ignorePunctuation: slots.ignorePunctuation,
        collation: "default",
        numeric: slots.numeric,
        caseFirst: slots.caseFirst,
      };
    },
  },
  true,
);
Object.defineProperty(
  Collator.prototype,
  "compare",
  boundGetter(collatorSlots, "Collator", "compare", (slots) => {
    const compare = (x, y) => collate(slots, x, y);
    return compare;
  }),
);

// --- time zones -----------------------------------------------------------------------------

const zones = lazy(() => {
  const byName = new Map();
  for (const line of ZONES.split("\n")) {
    const [name, off1, names1, off2, names2, rule] = line.split(";");
    byName.set(name.toLowerCase(), { name, line: [off1, names1, off2, names2, rule] });
  }
  return { byName, aliases: JSON.parse(ZONE_ALIASES) };
});

const OFFSET_ZONE = /^([+-])(\d{2})(?::?(\d{2}))?$/;

// The canonical name of a zone, as Node's resolvedOptions reports it, or undefined.
function canonicalZone(name) {
  const offset = OFFSET_ZONE.exec(name);
  if (offset) {
    const hours = Number(offset[2]);
    const minutes = Number(offset[3] ?? 0);
    if (hours > 23 || minutes > 59) return undefined;
    return `${offset[1]}${offset[2]}:${String(minutes).padStart(2, "0")}`;
  }
  const { byName, aliases } = zones();
  const lower = name.toLowerCase();
  return aliases[lower] ?? byName.get(lower)?.name;
}

function zoneEntry(name) {
  const entry = zones().byName.get(name.toLowerCase());
  if (entry === undefined) return undefined;
  if (entry.parsed === undefined) {
    const [off1, names1, off2, names2, rule] = entry.line;
    entry.parsed = {
      offsets: [Number(off1), off2 === "" ? undefined : Number(off2)],
      names: [names1.split(","), names2 === "" ? undefined : names2.split(",")],
      rule: parseRule(rule),
    };
  }
  return entry.parsed;
}

function parseRule(rule) {
  if (rule === "") return undefined;
  const fields = rule.slice(1).split(".");
  if (rule[0] === "R") return { kind: "rule", numbers: fields.map(Number) };
  const initial = parseInt(fields[0], 36);
  const transitions = [];
  let at = 0;
  for (let i = 1; i < fields.length; i += 2) {
    at += parseInt(fields[i], 36);
    transitions.push([at * MINUTE, parseInt(fields[i + 1], 36)]);
  }
  return { kind: "transitions", initial, transitions };
}

function transitionAt(year, month, after, weekday, minute, offsetBefore) {
  let day;
  if (after === 32) {
    day = new Date(Date.UTC(year, month + 1, 0)).getUTCDate();
    while (new Date(Date.UTC(year, month, day)).getUTCDay() !== weekday) day--;
  } else {
    day = after;
    while (new Date(Date.UTC(year, month, day)).getUTCDay() !== weekday) day++;
  }
  return Date.UTC(year, month, day) + (minute - offsetBefore) * MINUTE;
}

function zoneOffset(entry, t) {
  const [off1, off2] = entry.offsets;
  const { rule } = entry;
  if (rule === undefined) return off1;
  if (rule.kind === "rule") {
    const [m1, a1, w1, min1, m2, a2, w2, min2] = rule.numbers;
    const year = new Date(t).getUTCFullYear();
    const start = transitionAt(year, m1, a1, w1, min1, off1);
    const end = transitionAt(year, m2, a2, w2, min2, off2);
    return t >= start && t < end ? off2 : off1;
  }
  let offset = rule.initial;
  for (const [at, next] of rule.transitions) {
    if (at > t) break;
    offset = next;
  }
  return offset;
}

function shortOffset(minutes) {
  const sign = minutes < 0 ? "-" : "+";
  const abs = Math.abs(minutes);
  const rest = abs % 60;
  return `GMT${sign}${Math.floor(abs / 60)}${rest ? `:${String(rest).padStart(2, "0")}` : ""}`;
}

function longOffset(minutes) {
  const sign = minutes < 0 ? "-" : "+";
  const abs = Math.abs(minutes);
  return `GMT${sign}${String(Math.floor(abs / 60)).padStart(2, "0")}:${String(abs % 60).padStart(2, "0")}`;
}

const ZONE_NAME_KINDS = { short: 0, long: 1, shortGeneric: 2, longGeneric: 3 };

function zoneName(zone, offset, kind) {
  if (kind === "shortOffset") return shortOffset(offset);
  if (kind === "longOffset") return longOffset(offset);
  const index = ZONE_NAME_KINDS[kind];
  const fallback = index % 2 === 0 ? shortOffset(offset) : longOffset(offset);
  const entry = zone.entry;
  if (entry === undefined) return fallback;
  const names =
    entry.offsets[1] !== undefined && offset === entry.offsets[1]
      ? entry.names[1]
      : offset === entry.offsets[0]
        ? entry.names[0]
        : undefined;
  const id = names?.[index];
  return id === undefined || id === "" ? fallback : zoneStrings()[Number(id)];
}

// --- date and time formatting ---------------------------------------------------------------

const ERA = [undefined, "narrow", "short", "long"];
const YEAR = [undefined, "numeric", "2-digit"];
const MONTH = [undefined, "numeric", "2-digit", "narrow", "short", "long"];
const CYCLES = ["h11", "h12", "h23", "h24"];
const STYLES = [undefined, "full", "long", "medium", "short"];
const STYLE_WIDTHS = { full: "long", long: "long", medium: "short" };
const STYLE_ZONES = { full: "long", long: "short" };
const TEXT_WIDTHS = ["narrow", "short", "long"];
const ZONE_KINDS = ["short", "long", "shortOffset", "longOffset", "shortGeneric", "longGeneric"];
const COMPONENTS = [
  "weekday",
  "era",
  "year",
  "month",
  "day",
  "dayPeriod",
  "hour",
  "minute",
  "second",
  "fractionalSecondDigits",
  "timeZoneName",
];
const COMPONENT_VALUES = {
  weekday: TEXT_WIDTHS,
  era: TEXT_WIDTHS,
  year: ["2-digit", "numeric"],
  month: ["2-digit", "numeric", "narrow", "short", "long"],
  day: ["2-digit", "numeric"],
  dayPeriod: TEXT_WIDTHS,
  hour: ["2-digit", "numeric"],
  minute: ["2-digit", "numeric"],
  second: ["2-digit", "numeric"],
  timeZoneName: ZONE_KINDS,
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
const WEEKDAYS = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const ERAS = { narrow: ["B", "A"], short: ["BC", "AD"], long: ["Before Christ", "Anno Domini"] };

function nameAt(name, width) {
  return width === "narrow" ? name[0] : width === "short" ? name.slice(0, 3) : name;
}

// ICU says "noon" only for a time that reads as exactly 12:00 in the fields the pattern shows.
function flexibleDayPeriod(slots, f) {
  const { hour } = f;
  const shows = (tokens) => slots.tokens.some((token) => tokens.includes(token));
  const noon = hour === 12 && (f.minute === 0 || !shows(["%m", "%mm"])) && (f.second === 0 || !shows(["%s", "%ss"]));
  if (noon) return slots.dayPeriod === "narrow" ? "n" : "noon";
  if (hour < 12) return "in the morning";
  if (hour < 18) return "in the afternoon";
  if (hour < 21) return "in the evening";
  return "at night";
}

const at = (list, value) => Math.max(0, list.indexOf(value));
const code = (text, index) => text.charCodeAt(index) - 0x30;

function templateOf(slots) {
  const patterns = datePatterns();
  const { templates } = patterns;
  if (slots.dateStyle !== undefined || slots.timeStyle !== undefined) {
    const cycle = slots.timeStyle === undefined ? 0 : at(CYCLES, slots.hourCycle);
    return templates[
      code(patterns.styles, (at(STYLES, slots.dateStyle) * 5 + at(STYLES, slots.timeStyle)) * 4 + cycle)
    ];
  }
  const dateKey =
    (((at(ERA, slots.era) * 4 + at(ERA, slots.weekday)) * 3 + at(YEAR, slots.year)) * 6 + at(MONTH, slots.month)) * 3 +
    at(YEAR, slots.day);
  const hasHour = slots.hour !== undefined || slots.dayPeriod !== undefined;
  const timeKey =
    (((((at(YEAR, slots.hour) * 3 + at(YEAR, slots.minute)) * 3 + at(YEAR, slots.second)) * 4 +
      at(ERA, slots.dayPeriod)) *
      4 +
      (hasHour ? at(CYCLES, slots.hourCycle) : 0)) *
      2 +
      (slots.fractionalSecondDigits === undefined ? 0 : 1)) *
      2 +
    (slots.timeZoneName === undefined ? 0 : 1);
  const clock =
    hasHour || slots.minute !== undefined || slots.second !== undefined || slots.fractionalSecondDigits !== undefined;
  // A zone name alone counts as no time field, so its recorded template brings a date with it.
  const time = clock || slots.timeZoneName === undefined ? templates[code(patterns.time, timeKey)] : ["%z"];
  if (dateKey === 0) return time;
  if (time.length === 0) return templates[code(patterns.date, dateKey)];
  const before = templates[code(patterns.beforeTime, dateKey)];
  let [glue] = templates[code(patterns.glue, dateKey)];
  // A weekday alone joins its time with a space in the patterns ICU has for that pairing.
  const weekdayOnly =
    slots.era === undefined && slots.year === undefined && slots.month === undefined && slots.day === undefined;
  if (
    weekdayOnly &&
    slots.hour !== undefined &&
    slots.timeZoneName === undefined &&
    slots.fractionalSecondDigits === undefined &&
    (slots.minute !== undefined ||
      (slots.second === undefined && (slots.hourCycle === "h11" || slots.hourCycle === "h12")))
  ) {
    glue = " ";
  }
  return [...before, glue, ...time];
}

function mergeLiterals(tokens) {
  const out = [];
  for (const token of tokens) {
    const last = out.length - 1;
    if (!isField(token) && last >= 0 && !isField(out[last])) out[last] += token;
    else out.push(token);
  }
  return out;
}

const isField = (token) => token.length <= 3 && token[0] === "%";

function dateFields(slots, t) {
  const { zone } = slots;
  const offset = zone.local ? -new Date(t).getTimezoneOffset() : (zone.fixed ?? zoneOffset(zone.entry, t));
  const wall = new Date(t + offset * MINUTE);
  return {
    offset,
    year: wall.getUTCFullYear(),
    month: wall.getUTCMonth(),
    day: wall.getUTCDate(),
    weekday: wall.getUTCDay(),
    hour: wall.getUTCHours(),
    minute: wall.getUTCMinutes(),
    second: wall.getUTCSeconds(),
    millisecond: wall.getUTCMilliseconds(),
  };
}

const pad = (value, length = 2) => String(value).padStart(length, "0");

function hourIn(cycle, hour) {
  switch (cycle) {
    case "h11":
      return hour % 12;
    case "h23":
      return hour;
    case "h24":
      return hour || 24;
    default:
      return hour % 12 || 12;
  }
}

const TOKEN_TYPES = {
  G: "era",
  y: "year",
  M: "month",
  L: "month",
  d: "day",
  E: "weekday",
  h: "hour",
  m: "minute",
  s: "second",
  S: "fractionalSecond",
  a: "dayPeriod",
  B: "dayPeriod",
  z: "timeZoneName",
};

function widthOf(slots, field) {
  return slots[field] ?? STYLE_WIDTHS[slots.dateStyle];
}

function fieldValue(slots, token, f) {
  const eraYear = f.year <= 0 ? 1 - f.year : f.year;
  switch (token) {
    case "%G":
      return ERAS[widthOf(slots, "era") ?? "short"][f.year <= 0 ? 0 : 1];
    case "%y":
      return String(eraYear);
    case "%yy":
      return pad(eraYear % 100);
    case "%M":
      return String(f.month + 1);
    case "%MM":
      return pad(f.month + 1);
    case "%L":
      return nameAt(MONTHS[f.month], widthOf(slots, "month"));
    case "%d":
      return String(f.day);
    case "%dd":
      return pad(f.day);
    case "%E":
      return nameAt(WEEKDAYS[f.weekday], widthOf(slots, "weekday"));
    case "%h":
      return String(hourIn(slots.hourCycle, f.hour));
    case "%hh":
      return pad(hourIn(slots.hourCycle, f.hour));
    case "%m":
      return String(f.minute);
    case "%mm":
      return pad(f.minute);
    case "%s":
      return String(f.second);
    case "%ss":
      return pad(f.second);
    case "%S":
      return pad(f.millisecond, 3).slice(0, slots.fractionalSecondDigits);
    case "%a":
      return f.hour < 12 ? "AM" : "PM";
    case "%B":
      return flexibleDayPeriod(slots, f);
    case "%z":
      return zoneName(slots.zone, f.offset, slots.timeZoneName ?? STYLE_ZONES[slots.timeStyle]);
    default:
      return token;
  }
}

function timeValue(date) {
  const t = date === undefined ? Date.now() : Number(date);
  if (!Number.isFinite(t) || Math.abs(t) > MAX_TIME) throw new RangeError("Invalid time value");
  return Math.trunc(t) + 0;
}

function formatToPartsDate(slots, date) {
  const f = dateFields(slots, timeValue(date));
  return slots.tokens.map((token) =>
    isField(token)
      ? { type: TOKEN_TYPES[token[1]], value: fieldValue(slots, token, f) }
      : { type: "literal", value: token },
  );
}

// ICU puts a narrow no-break space before AM and PM; V8 turns it back into a space in format
// and toLocaleString, which scripts compare against, and leaves it in formatToParts.
const NARROW_SPACE = /\u202f/g;
const formatDate = (slots, date) => joinParts(formatToPartsDate(slots, date)).replace(NARROW_SPACE, " ");

const dateSlots = new WeakMap();

const DATE_KEYS = { ca: ["gregory"], hc: CYCLES, nu: ["latn"] };

function initDateTimeFormat(locales, input, required = "any", defaults = "date") {
  resolveLocale(locales);
  const options = coerceOptions(input);
  const owner = "DateTimeFormat";
  readLocaleOptions(options, owner);
  typeOption(options, "calendar", owner);
  typeOption(options, "numberingSystem", owner);
  const hour12 = getOption(options, "hour12", "boolean", undefined, undefined, owner);
  let hourCycle = getOption(options, "hourCycle", "string", CYCLES, undefined, owner);
  if (hour12 !== undefined) hourCycle = undefined;
  const { keys } = resolveLocaleKeys(locales, DATE_KEYS);
  const overridden = hour12 !== undefined || (hourCycle !== undefined && hourCycle !== keys.hc);
  const { locale } = resolveLocaleKeys(locales, DATE_KEYS, overridden ? ["hc"] : []);
  if (hour12 === undefined) hourCycle ??= keys.hc;
  const slots = { locale };
  const zoneInput = options.timeZone;
  slots.timeZone = zoneInput === undefined ? localZone().name : canonicalZone(String(zoneInput));
  if (slots.timeZone === undefined) throw new RangeError(`Invalid time zone specified: ${String(zoneInput)}`);
  slots.zone = zoneFor(slots.timeZone);
  let explicit = false;
  for (const component of COMPONENTS) {
    const value =
      component === "fractionalSecondDigits"
        ? getNumberOption(options, component, 1, 3, undefined)
        : getOption(options, component, "string", COMPONENT_VALUES[component], undefined, owner);
    if (value !== undefined) {
      slots[component] = value;
      explicit = true;
    }
  }
  getOption(options, "formatMatcher", "string", ["basic", "best fit"], "best fit", owner);
  const dateStyle = getOption(options, "dateStyle", "string", STYLES.slice(1), undefined, owner);
  const timeStyle = getOption(options, "timeStyle", "string", STYLES.slice(1), undefined, owner);
  slots.hourCycle = hour12 === true ? "h12" : hour12 === false ? "h23" : (hourCycle ?? "h12");
  if (dateStyle !== undefined || timeStyle !== undefined) {
    if (explicit)
      throw new TypeError(
        `Can't set option ${COMPONENTS.find((c) => slots[c] !== undefined)} when ${dateStyle !== undefined ? "dateStyle" : "timeStyle"} is used`,
      );
    if (required === "date" && timeStyle !== undefined) throw new TypeError("Invalid option : timeStyle");
    if (required === "time" && dateStyle !== undefined) throw new TypeError("Invalid option : dateStyle");
    slots.dateStyle = dateStyle;
    slots.timeStyle = timeStyle;
  } else {
    let needDefaults = true;
    if (required !== "time" && ["weekday", "year", "month", "day"].some((c) => slots[c] !== undefined))
      needDefaults = false;
    if (
      required !== "date" &&
      ["dayPeriod", "hour", "minute", "second", "fractionalSecondDigits"].some((c) => slots[c] !== undefined)
    ) {
      needDefaults = false;
    }
    if (needDefaults && (defaults === "date" || defaults === "all")) slots.year = slots.month = slots.day = "numeric";
    if (needDefaults && (defaults === "time" || defaults === "all"))
      slots.hour = slots.minute = slots.second = "numeric";
  }
  slots.tokens = mergeLiterals(templateOf(slots));
  return slots;
}

const zoneFor = (name) => {
  const local = localZone();
  if (name === local.name) return local;
  const offset = OFFSET_ZONE.exec(name);
  if (offset) {
    const minutes = Number(offset[2]) * 60 + Number(offset[3]);
    return { name, fixed: offset[1] === "-" ? -minutes : minutes };
  }
  return { name, entry: zoneEntry(name) };
};

let localZoneName = "UTC";
const localZone = lazy(() => {
  const name = canonicalZone(localZoneName) ?? localZoneName;
  return { name, local: true, entry: zoneEntry(name) };
});

const TOKEN_OPTIONS = {
  "%yy": ["year", "2-digit"],
  "%y": ["year", "numeric"],
  "%M": ["month", "numeric"],
  "%MM": ["month", "2-digit"],
  "%d": ["day", "numeric"],
  "%dd": ["day", "2-digit"],
  "%h": ["hour", "numeric"],
  "%hh": ["hour", "2-digit"],
  "%m": ["minute", "numeric"],
  "%mm": ["minute", "2-digit"],
  "%s": ["second", "numeric"],
  "%ss": ["second", "2-digit"],
};

function resolvedDate(slots) {
  const out = { locale: slots.locale, calendar: "gregory", numberingSystem: "latn", timeZone: slots.timeZone };
  const shown = {};
  for (const token of slots.tokens) {
    if (!isField(token)) continue;
    const known = TOKEN_OPTIONS[token];
    if (known) shown[known[0]] = known[1];
    else if (token === "%G") shown.era = slots.era;
    else if (token === "%L") shown.month = slots.month;
    else if (token === "%E") shown.weekday = slots.weekday;
    else if (token === "%B") shown.dayPeriod = slots.dayPeriod;
    else if (token === "%S") shown.fractionalSecondDigits = slots.fractionalSecondDigits;
    else if (token === "%z") shown.timeZoneName = slots.timeZoneName;
  }
  if (shown.hour !== undefined || slots.timeStyle !== undefined) {
    out.hourCycle = slots.hourCycle;
    out.hour12 = slots.hourCycle === "h11" || slots.hourCycle === "h12";
  }
  if (slots.dateStyle === undefined && slots.timeStyle === undefined) {
    for (const component of COMPONENTS) if (shown[component] !== undefined) out[component] = shown[component];
  }
  if (slots.dateStyle !== undefined) out.dateStyle = slots.dateStyle;
  if (slots.timeStyle !== undefined) out.timeStyle = slots.timeStyle;
  return out;
}

const dateOf = (method) => slotsOf(dateSlots, "DateTimeFormat", method);
const dateFormatToParts = dateOf("formatToParts");
const dateResolved = dateOf("resolvedOptions");
const DateTimeFormat = constructor(
  "DateTimeFormat",
  dateSlots,
  (locales, options) => initDateTimeFormat(locales, options),
  {
    formatToParts(date) {
      return formatToPartsDate(dateFormatToParts(this), date);
    },
    resolvedOptions() {
      return resolvedDate(dateResolved(this));
    },
  },
  true,
);
Object.defineProperty(
  DateTimeFormat.prototype,
  "format",
  boundGetter(dateSlots, "DateTimeFormat", "format", (slots) => {
    const format = (date) => formatDate(slots, date);
    return format;
  }),
);

// --- installation ---------------------------------------------------------------------------

const SUPPORTED_KEYS = {
  calendar: () => ["gregory"],
  collation: () => ["default"],
  currency: () => Object.keys(currencies()),
  numberingSystem: () => ["latn"],
  timeZone: () => [...zones().byName.values()].map((zone) => zone.name),
  unit: () => Object.keys(units()),
};

function defaultOr(cache, key, locales, options, make) {
  if (locales === undefined && options === undefined) return (cache[key] ??= make());
  return make();
}

export function installIntl(realm, zone) {
  localZoneName = zone;
  const Intl = {};
  define(Intl, {
    NumberFormat,
    DateTimeFormat,
    Collator,
    PluralRules,
    RelativeTimeFormat,
    ListFormat,
    getCanonicalLocales: (locales) => canonicalizeLocaleList(locales),
    supportedValuesOf(key) {
      const list = SUPPORTED_KEYS[String(key)];
      if (list === undefined) throw new RangeError(`Invalid key : ${String(key)}`);
      return list();
    },
  });
  Object.defineProperty(Intl, Symbol.toStringTag, { value: "Intl", configurable: true });
  define(realm, { Intl });

  const cache = {};
  const dateString = (kind, required, defaults) =>
    function (locales, options) {
      const t = Date.prototype.valueOf.call(this);
      if (Number.isNaN(t)) return "Invalid Date";
      const slots = defaultOr(cache, kind, locales, options, () =>
        initDateTimeFormat(locales, options, required, defaults),
      );
      return formatDate(slots, t);
    };
  define(realm.Date.prototype, {
    toLocaleString: dateString("any", "any", "all"),
    toLocaleDateString: dateString("date", "date", "date"),
    toLocaleTimeString: dateString("time", "time", "time"),
  });
  const thisNumber = Number.prototype.valueOf;
  const thisBigInt = BigInt.prototype.valueOf;
  define(realm.Number.prototype, {
    toLocaleString(locales, options) {
      const value = thisNumber.call(this);
      return joinParts(
        formatToPartsNumber(
          defaultOr(cache, "number", locales, options, () => initNumberFormat(locales, options)),
          value,
        ),
      );
    },
  });
  define(realm.BigInt.prototype, {
    toLocaleString(locales, options) {
      const value = thisBigInt.call(this);
      return joinParts(
        formatToPartsNumber(
          defaultOr(cache, "number", locales, options, () => initNumberFormat(locales, options)),
          value,
        ),
      );
    },
  });
  define(realm.String.prototype, {
    localeCompare(that, locales, options) {
      if (this === undefined || this === null)
        throw new TypeError("String.prototype.localeCompare called on null or undefined");
      const slots = defaultOr(cache, "collator", locales, options, () => initCollator(locales, options));
      return collate(slots, String(this), String(that));
    },
  });
}
