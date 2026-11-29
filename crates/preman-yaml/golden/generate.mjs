// Writes the golden files `tests/golden.rs` compares against: what yaml 2.9 does with each input.
// Run from the repository root: node crates/preman-yaml/golden/generate.mjs
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { isMap, isSeq, parse, parseDocument, stringify } from "yaml";

const here = dirname(fileURLToPath(import.meta.url));

/** A JS value as JSON, with what JSON cannot say marked the way the Rust side writes it. */
function encode(value) {
  if (value === null || typeof value === "string" || typeof value === "boolean") return value;
  if (typeof value === "number") {
    if (Number.isNaN(value)) return { $num: "NaN" };
    if (!Number.isFinite(value)) return { $num: value > 0 ? "Infinity" : "-Infinity" };
    if (Object.is(value, -0)) return { $num: "-0" };
    return value;
  }
  if (Array.isArray(value)) return value.map(encode);
  if (value instanceof Uint8Array) return { $other: "binary" };
  if (value instanceof Set) return { $other: "set" };
  if (value instanceof Map) return { $other: "omap" };
  if (value instanceof Date) return { $other: "date" };
  if (typeof value === "object") return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, encode(v)]));
  return { $undefined: true };
}

const strings = [
  "", " ", "plain", "two words", "1", "-1", "+1", "1.5", "1e3", ".5", "1.", "0x1f", "0o17", "0b1", "1_000",
  "true", "True", "TRUE", "false", "yes", "no", "on", "off", "null", "Null", "~", ".inf", "-.inf", ".nan", ".NaN",
  "2020-01-01", "a: b", "a:b", "a:", ":a", "a #b", "a#b", "#a", "- a", "-a", "-", "?", "? a", "?a", "[a]", "{a}",
  "a,b", "a, b", "&a", "*a", "!a", "|a", ">a", "'a", '"a', "%a", "@a", "`a", "say \"hi\"", "it's", "it's \"x\"",
  "\"hi\" there", "'hi' there", "a\nb", "a\nb\n", "a\nb\n\n", "\na", "\n\na\n", " a\nb", "a\n b", "a \nb", "a\n\nb",
  "a\n ", "a\t\nb", "tab\there", "\ttab", "trail ", "trail\t", "a\u0001b", "a\u007fb", "a\u0085b", "a\u00a0b",
  "a\u2028b", "a\u0000b", "a\u001bb", "---", "--- a", "...", "a\n---\nb", "%YAML", "ünïcödé", "emoji 🎉",
  "a long line that would fold at eighty columns if folding were on, but lineWidth zero turns it off entirely",
  "a long double quoted line with a newline in it\nwhich is over forty characters long \"quoted\"",
  "short \"q\"\nline", "x\\y", "C:\\path\\to", "{{host}}/api", "https://example.com/a?b=c#d", "key: value\nnext: 1",
];

const stringCases = strings.map((s) => {
  const docs = {
    root: stringify(s, { lineWidth: 0 }),
    value: stringify({ k: s }, { lineWidth: 0 }),
    item: stringify([s], { lineWidth: 0 }),
    nested: stringify([{ key: s, value: s }], { lineWidth: 0 }),
    deep: stringify({ a: { b: [s] } }, { lineWidth: 0 }),
  };
  let key;
  try {
    key = stringify({ [s]: 1 }, { lineWidth: 0 });
  } catch (e) {
    key = `ERR ${e.message}`;
  }
  return { s, ...docs, key };
});

const values = [
  { a: 1, b: [1, 2, { c: null }], d: {}, e: [], f: "x\ny" },
  [[1, 2], [], [[]], { a: [] }],
  { n: [NaN, Infinity, -Infinity, -0, 1e21, 1e-7, 0.1, 123456789012345680000] },
  { 2: "b", 1: "a", z: "z", "01": "x" },
  { nested: { deeper: { deepest: ["a", { k: "v", l: ["m"] }] } } },
  { t: true, f: false, nil: null, s: "", q: "'" },
  [],
  {},
];
const valueCases = values.map((v) => ({ value: encode(v), text: stringify(v, { lineWidth: 0 }) }));

const texts = [
  "", "# only a comment\n", "a: 1\n", "a: 1\na: 2\n", "1: a\n0x1: b\n", "1: a\n'1': b\n", "a: 1\n---\nb: 2\n",
  "x: &a {type: ' Bearer '}\nauth: *a\n", "name: !!str 12\norder: !!int '7'\nf: !!float '1'\nn: !!null ''\n",
  "t:\tTabbed\n", "\ufeffbom: yes\n", "s: !!set {a: ~, b: null}\n", "o: !!omap [a: 1]\n", "b: !!binary aGk=\n",
  "d: !!timestamp 2020-01-01\n", "d: 2020-01-01\n", "k: [1, 2, {x: y}]\n", "? [a, b]\n: c\n", "~: a\ntrue: b\n1.50: c\n",
  "a: |\n  one\n  two\n\nb: >\n  folded\n  text\n", "a: |+\n  keep\n\n", "a: |-\n  strip\n", "a: |2\n    indented\n",
  "plain: multi\n  line\n  scalar\n", "q: \"esc \\t \\u00e9 \\x41\"\n", "q: 'it''s'\n", "- a\n- b: 1\n  c: 2\n- - x\n",
  "n: [0o17, 0x1F, -.inf, .NaN, +1.5e3, 1., 0b1, 1_000]\n", "__proto__: 1\nconstructor: 2\n", "2: b\n1: a\nz: c\n",
  "e: []\nm: {}\n", "x: *nope\n", "a: [\n", "a: b: c\n", "- a\nb: 1\n",
];
const parseCases = texts.map((text) => {
  const out = { text };
  try {
    out.strict = encode(parse(text));
  } catch (e) {
    out.strict = { $error: true };
  }
  try {
    const doc = parseDocument(text);
    out.lenient = doc.errors.some((e) => !["DUPLICATE_KEY", "MULTIPLE_DOCS"].includes(e.code))
      ? { $error: true }
      : encode(doc.toJS());
  } catch (e) {
    out.lenient = { $error: true };
  }
  return out;
});

// Errors `yaml` raises itself, rather than its lexer: their text and position are reproduced, while
// a syntax error's text is the parser's (ADR-003).
const errorTexts = [
  "a: 1\na: 2\n", "  k: 1\n  k: 2\n", "x: {a: 1, a: 2}\n", "é: 1\né: 2\n", "&a k: 1\n&b k: 2\n", "!!str k: 1\nk: 2\n",
  "? k\n: 1\nk: 2\n", "1: a\n0x1: b\n", "a: 1\n--- b\n", "a: 1\n...\nb: 2\n", "- a\n---\n", "a: 1\n---\nb: 2\n",
  "s: !!set\n  a: 1\n", "s: !!set {a: ~, b: 2}\n", "a: *x\n", "a: &x 1\nb: [*y]\n",
  `${"x".repeat(70)}: 1\n${"x".repeat(70)}: 2\n`, `k: {${"a".repeat(30)}: 1, ${"b".repeat(30)}: 2, ${"a".repeat(30)}: 3}\n`,
  `${"p".repeat(90)}: 1\n${"p".repeat(90)}: 2\n`, "lines:\n  - one\n  - two\nkey: 1\nkey: 2\n",
];
const errorCases = errorTexts.map((text) => {
  const out = { text };
  for (const [mode, read] of [["strict", parse], ["lenient", (t) => parseDocument(t).toJS()]]) {
    try {
      read(text);
    } catch (e) {
      out[mode] = e.message;
    }
  }
  return out;
});

function setKeyed(text, field, updates) {
  const doc = parseDocument(text);
  let seq = doc.get(field);
  if (!isSeq(seq)) doc.set(field, (seq = doc.createNode([])));
  for (const [key, value] of Object.entries(updates)) {
    const existing = seq.items.find((item) => isMap(item) && item.get("key") === key);
    if (existing && isMap(existing)) existing.set("value", value);
    else seq.add(doc.createNode({ key, value }));
  }
  return doc.toString();
}

const editTexts = [
  "", "# c\n", "name: x\n", "name: x", "values: 3\nname: x\n", "values:\nname: x\n", "values: []\n", "values: [{key: a}]\n",
  "values:\n  - key: a\n    value: b\n", "values:\n- key: a\n  value: 'b' # c\n- key: q\n  value:\n# tail\nother: 1\n",
  "values:\n  - key: a\n    value: |\n      x\n  - key: b\n", "values: [{key: a, value: 'q'}, {key: c, value: d}]\n",
  "name: Dev\nvalues:\n  - key: host\n    value: \"old\"\n    enabled: true\n  - key: port\n    value: 80\n",
  "values:\n  - key: a\n    value: {x: 1}\n  - key: c\n    value:\n      - 1\n", "values:\n  - not a map\n  - key: a\n",
  "{name: x}\n", "{values: 3}\n", "values:\n  a: 1\n  b: 2\nafter: x\n", "- a\n", "hello\n", "a: 1\na: 2\n",
  "values: &v\n  - key: a\n    value: b\nother: *v\n", "values:\n  - key: a\n    value: >\n      folded\n",
  "values:\n  - {key: a, value: b}\n  - key: c\n",
];
const updateSets = [
  { a: "new" },
  { a: "1", c: "true", z: "" },
  { a: "multi\nline", b: "it's", c: 'say "hi"', d: "a: b", e: "- x", f: "{{var}}" },
];
const editCases = [];
for (const text of editTexts) {
  for (const updates of updateSets) {
    let out;
    try {
      out = { text: setKeyed(text, "values", updates) };
      out.parsed = encode(parse(out.text));
    } catch (e) {
      out = { error: e.message };
    }
    editCases.push({ input: text, updates: Object.entries(updates), ...out });
  }
}

const write = (name, rows) => writeFileSync(join(here, name), rows.map((r) => JSON.stringify(r)).join("\n") + "\n");
write("strings.jsonl", stringCases);
write("values.jsonl", valueCases);
write("parse.jsonl", parseCases);
write("errors.jsonl", errorCases);
write("edits.jsonl", editCases);
