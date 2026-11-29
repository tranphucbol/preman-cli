// Writes `record/inputs.jsonl`: the calls `rust-anything record --inputs` replays against the
// original on top of its generated cases, which never contain a `{{token}}`, never hold a real
// store and never feed a dynamic variable a sample.
//
//   node crates/preman-vars/record/inputs.mjs
//
// Dynamic variables only ever reach the original here with a sample for every occurrence: an
// unfed one is random, so it can be recorded only by the tests that assert its shape.
import { writeFileSync } from "node:fs";

const SCOPES = ["globals", "collection", "data", "environment", "local"];

/** A `VariableStore` as a recording serializes it. */
function store(scopes = {}, dirty = {}) {
  return {
    scopes: Object.fromEntries(
      SCOPES.map((scope) => [scope, { $map: Object.entries(scopes[scope] ?? {}) }]),
    ),
    dirty: Object.fromEntries(SCOPES.map((scope) => [scope, { $set: dirty[scope] ?? [] }])),
  };
}

const UNDEFINED = { $undefined: true };

const env = store({
  globals: { host: "global-host", shared: "from-globals", only_global: "g" },
  collection: { shared: "from-collection", base: "{{scheme}}://{{host}}:{{port}}" },
  data: { row: "7", shared: "from-data" },
  environment: {
    host: "localhost",
    port: "9090",
    scheme: "https",
    greeting: "hi",
    shared: "from-environment",
    token: "Bearer {{secret}}",
    secret: "s3cr3t",
    dollar: "$& and $1 and $$ and $`",
    json: '{"a":1,"b":[true,null]}',
    empty: "",
    spaced: "  keep my spaces  ",
    braces: "{{",
    closing: "}}",
    half: "{{gree",
    nested_dyn: "id-{{$guid}}",
    dyn_name: "$guid",
    unicode: "straße İstanbul 😀",
    "with space": "spaced key",
    "a.b": "dotted",
    "ü": "umlaut",
    "😀": "emoji key",
  },
  local: { shared: "from-local", user: "alice" },
});

const cyclic = store({
  environment: {
    a: "{{b}}",
    b: "{{a}}",
    self: "{{self}}",
    x: "{{y}}-{{z}}",
    y: "{{z}}",
    z: "end",
    p: "{{q}}",
    q: "{{r}}",
    r: "{{p}}",
  },
});

/** A chain `l0 -> l1 -> ... -> l{depth}` whose last link is plain text. */
function chain(depth) {
  const vars = {};
  for (let i = 0; i < depth; i += 1) vars[`l${i}`] = `{{l${i + 1}}}`;
  vars[`l${depth}`] = "bottom";
  return store({ environment: vars });
}

const templates = [
  "{{host}}:{{port}}",
  "{{ host }}:{{\tport\t}}",
  "{{  greeting  }}",
  "{{scheme}}://{{host}}:{{port}}/v1/{{user}}?row={{row}}",
  "{{shared}}",
  "{{only_global}} {{row}}",
  "{{base}}/path",
  "Authorization: {{token}}",
  "{{dollar}}",
  "{{json}}",
  '{"payload": {{json}}, "name": "{{user}}"}',
  "[{{empty}}]",
  "<{{spaced}}>",
  "{{braces}}greeting}}",
  "{{half}}ting}}",
  "{{closing}}",
  "{{unicode}}",
  "{{with space}}",
  "{{a.b}}",
  "{{ü}}",
  "{{😀}}",
  "{{missing}}",
  "{{missing}} and {{missing}} and {{other}}",
  "{{host}}{{missing}}{{port}}",
  "no tokens at all",
  "",
  "{{",
  "}}",
  "{{}}",
  "{{ }}",
  "{{   }}",
  "{{{host}}}",
  "{{{{host}}}}",
  "{{host}",
  "{host}}",
  "{{ho{st}}",
  "{{ho}st}}",
  "{{host}}}}{{",
  "{{{{",
  "{{\nhost\n}}",
  "{{\r\nhost }}",
  "{{\u00a0host\u00a0}}",
  "{{\ufeffhost\ufeff}}",
  "{{\u0085host\u0085}}",
  "{{\u2028host\u2029}}",
  "{{\u3000host}}",
  "{{\u200bhost}}",
  "{{host\u000b}}",
  "{{host\f}}",
  "😀{{host}}😀",
  "{{host}}\u0000{{port}}",
  "{{dyn_name}}",
  "{{nested_dyn}}",
];

const lines = [];
const push = (fn, args) => lines.push(JSON.stringify({ fn, args }));

for (const text of templates) {
  if (text.includes("nested_dyn")) {
    push("interpolate", [text, env, ["fed-guid"]]);
    push("interpolateStrict", [text, env, "the nested request", ["fed-guid"]]);
    continue;
  }
  push("interpolate", [text, env]);
  push("interpolate", [text, env, []]);
  push("interpolateStrict", [text, env, "request 'Say Hello'"]);
}

const cycles = [
  "{{a}}",
  "{{b}}",
  "{{self}}",
  "{{x}}",
  "{{p}}",
  "before {{a}} after",
  "{{z}} then {{self}}",
  "{{missing}} then {{a}}",
];
for (const text of cycles) {
  push("interpolate", [text, cyclic]);
  push("interpolateStrict", [text, cyclic, "cycle"]);
}

for (const depth of [1, 9, 10, 11, 12, 20]) {
  push("interpolate", ["{{l0}}", chain(depth)]);
  push("interpolateStrict", ["start {{l0}} end", chain(depth), "deep"]);
  push("interpolate", ["{{l1}}", chain(depth)]);
}

// Dynamic variables, every occurrence fed a sample.
const fed = [
  ["{{$guid}}", ["11111111-1111-4111-8111-111111111111"]],
  ["{{$guid}} {{$guid}}", ["first", "second"]],
  ["{{ $randomUUID }}-{{$timestamp}}", ["u", "1700000000"]],
  ["{{$isoTimestamp}}", ["2026-01-01T00:00:00.000Z"]],
  ["{{$randomInt}}{{host}}{{$randomInt}}", ["1", "2"]],
  ["{{$randomFirstName}} {{$randomLastName}}", ["Ada", "Lovelace"]],
  ["{{$randomEmail}}", ["$& weird $1"]],
  ["{{$guid}}", ["{{host}}"]],
  ["{{$guid}}", ["{{$guid}}"]],
  ["{{$guid}}", [""]],
  ["{{$guid}}", ["one", "extra", "unused"]],
  ["{{$notAThing}}", []],
  ["{{$notAThing}} {{$randmoInt}} {{$guid}}", ["g"]],
  ["{{$}}", []],
  ["{{$ guid}}", []],
  ["{{$guid }}", ["trimmed"]],
  ["{{$GUID}}", []],
  ["{{$randomint}}", []],
  ["{{$timestamp}}{{missing}}", ["42"]],
  ["{{$unknownThing}}{{$unknownThing}}", []],
  ["{{dyn_name}} {{$guid}}", ["fed"]],
  ["{{nested_dyn}} {{nested_dyn}}", ["a", "b"]],
  ["{{$guid}}", [1]],
  ["{{$guid}} {{$guid}}", [true, 2.5]],
];
for (const [text, samples] of fed) {
  push("interpolate", [text, env, samples]);
  push("interpolateStrict", [text, env, "dynamic", samples]);
}

// Not a store: the original reaches `store.get` only for a token that is not dynamic.
for (const notAStore of [null, UNDEFINED, {}, [], "store", 1, { scopes: {} }]) {
  push("interpolate", ["plain", notAStore]);
  push("interpolate", ["{{host}}", notAStore]);
  push("interpolate", ["{{$guid}}", notAStore, ["fed"]]);
  push("interpolateStrict", ["{{host}}", notAStore, "no store"]);
}

// VariableStore: whole lifecycles.
const sequences = [
  {
    ctor: [{ environment: { b: "2", a: "1", 10: "ten", 2: "two" }, local: { z: "z" } }],
    calls: [
      ["snapshot", "environment"],
      ["get", "a"],
      ["get", "z"],
      ["has", "10"],
      ["set", "environment", "a", "1"],
      ["hasChanges"],
      ["changes", "environment"],
      ["set", "environment", "a", "one"],
      ["set", "environment", "1", "numeric key"],
      ["set", "environment", "c", "3"],
      ["unset", "environment", "b"],
      ["unset", "environment", "never"],
      ["hasChanges"],
      ["changes", "environment"],
      ["snapshot", "environment"],
      ["set", "environment", "b", "back"],
      ["snapshot", "environment"],
      ["changes", "environment"],
      ["changes", "local"],
    ],
  },
  {
    ctor: [],
    calls: [
      ["get", "k"],
      ["set", "globals", "k", "g"],
      ["get", "k"],
      ["set", "collection", "k", "c"],
      ["set", "environment", "k", "e"],
      ["get", "k"],
      ["set", "data", "k", "d"],
      ["get", "k"],
      ["set", "local", "k", "l"],
      ["get", "k"],
      ["getIn", "data", "k"],
      ["unset", "local", "k"],
      ["get", "k"],
      ["has", "k"],
      ["has", "nope"],
      ["unset", "local", "k"],
      ["changes", "local"],
      ["hasChanges"],
    ],
  },
  {
    ctor: [{}],
    calls: [
      ["set", "local", "n", 42],
      ["set", "local", "f", 1.5],
      ["set", "local", "neg0", { $num: "-0" }],
      ["set", "local", "nan", { $num: "NaN" }],
      ["set", "local", "inf", { $num: "-Infinity" }],
      ["set", "local", "big", 1e21],
      ["set", "local", "small", 1e-7],
      ["set", "local", "t", true],
      ["set", "local", "nul", null],
      ["set", "local", "undef", UNDEFINED],
      ["set", "local", "obj", { b: 1, a: [1, "x", null, UNDEFINED], 2: { $num: "NaN" }, 1: true }],
      ["set", "local", "arr", [1, [2, [3]], {}]],
      ["set", "local", "nested", { inner: { $undefined: true }, keep: "yes" }],
      ["set", "local", "str", "plain"],
      ["set", "local", "emptyObj", {}],
      ["set", "local", "emptyArr", []],
      ["set", "local", "unicode", { "😀": "straße\u2028" }],
      ["snapshot", "local"],
      ["changes", "local"],
      ["set", "local", "n", "42"],
      ["set", "local", "nul", ""],
      ["changes", "local"],
    ],
  },
  {
    ctor: [{ globals: { a: "1" }, data: { a: "2" } }],
    calls: [
      ["set", "constructor", "k", "v"],
      ["set", "__proto__", "k", "v"],
      ["set", "toString", "k", "v"],
      ["set", "hasOwnProperty", "k", "v"],
      ["set", "valueOf", "k", "v"],
      ["set", "Globals", "k", "v"],
      ["set", ["globals"], "k", "v"],
      ["getIn", ["data"], "a"],
      ["getIn", "constructor", "a"],
      ["getIn", "__proto__", "a"],
      ["getIn", "isPrototypeOf", "a"],
      ["unset", "constructor", "a"],
      ["unset", "__proto__", "a"],
      ["unset", "nope", "a"],
      ["snapshot", "constructor"],
      ["snapshot", "__proto__"],
      ["snapshot", "toLocaleString"],
      ["snapshot", "nope"],
      ["snapshot", ["globals"]],
      ["changes", "constructor"],
      ["changes", "__proto__"],
      ["changes", "nope"],
      ["changes", ["globals"]],
      ["hasChanges"],
      ["unset", ["globals"], "a"],
      ["changes", "globals"],
    ],
  },
  {
    ctor: [{ environment: ["x", "y"], local: "ab", data: null, globals: 5, collection: true }],
    calls: [
      ["snapshot", "environment"],
      ["snapshot", "local"],
      ["snapshot", "data"],
      ["get", "0"],
      ["get", "1"],
      ["has", "2"],
    ],
  },
  {
    ctor: [{ environment: { "": "empty key", " ": "space", "{{x}}": "token key" } }],
    calls: [
      ["get", ""],
      ["get", " "],
      ["get", "{{x}}"],
      ["set", "environment", "", "changed"],
      ["unset", "environment", " "],
      ["snapshot", "environment"],
      ["changes", "environment"],
    ],
  },
  { ctor: [null], calls: [["get", "a"]] },
  { ctor: [UNDEFINED], calls: [["get", "a"], ["hasChanges"]] },
  { ctor: ["str"], calls: [["snapshot", "globals"]] },
  { ctor: [[{ a: 1 }]], calls: [["snapshot", "globals"]] },
];
for (const { ctor, calls } of sequences) {
  lines.push(
    JSON.stringify({
      class: "VariableStore",
      ctor,
      calls: calls.map(([method, ...args]) => ({ method, args })),
    }),
  );
}

writeFileSync(new URL("./inputs.jsonl", import.meta.url), `${lines.join("\n")}\n`);
console.log(`${lines.length} inputs`);
