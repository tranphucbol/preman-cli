// Records how @grpc/proto-loader (protobufjs) converts JSON to wire bytes and wire bytes back
// to the object preman prints, so tests/converter.rs can replay every case against the port.
// Run from the repo root: node crates/preman-protobuf/record/converter.mjs
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import * as protoLoader from "@grpc/proto-loader";
import { LOAD_OPTIONS } from "../../../packages/core/src/grpc/schema.ts";

const here = dirname(fileURLToPath(import.meta.url));
const protoDir = join(here, "..", "tests", "fixtures", "proto");
const out = join(here, "..", "tests", "fixtures", "converter.json");

const RICH = "conv/rich.proto";
const LEGACY = "conv/legacy.proto";

function load(file) {
  return protoLoader.loadSync(join(protoDir, file), { ...LOAD_OPTIONS, includeDirs: [protoDir] });
}

function varint(n) {
  const bytes = [];
  while (n > 127) {
    bytes.push((n & 127) | 128);
    n >>>= 7;
  }
  bytes.push(n);
  return Buffer.from(bytes);
}

// A FileDescriptorSet is field 1 repeated: the embedded methodDescriptor preman reads.
function descriptorSet(pkg) {
  const seen = new Set();
  const parts = [];
  for (const value of Object.values(pkg)) {
    for (const file of value.fileDescriptorProtos ?? []) {
      const key = file.toString("base64");
      if (seen.has(key)) continue;
      seen.add(key);
      parts.push(Buffer.from([0x0a]), varint(file.length), file);
    }
  }
  return Buffer.concat(parts);
}

const richPkg = load(RICH);
const legacyPkg = load(LEGACY);
const richSet = descriptorSet(richPkg);
const richDesc = protoLoader.loadFileDescriptorSetFromBuffer(richSet, LOAD_OPTIONS);

const schemas = {
  rich: { file: RICH, pkg: richPkg, service: "conv.rich.Conv" },
  legacy: { file: LEGACY, pkg: legacyPkg, service: "conv.legacy.Old" },
  "rich-descriptor": { pkg: richDesc, service: "conv.rich.Conv", set: richSet },
};

function methodOf(schema, method) {
  const definition = schemas[schema].pkg[schemas[schema].service][method];
  if (!definition) throw new Error(`no method ${method} in ${schema}`);
  return definition;
}

function encodeCase(schema, method, input) {
  const definition = methodOf(schema, method);
  try {
    return { kind: "encode", schema, method, input, hex: definition.requestSerialize(input).toString("hex") };
  } catch (error) {
    return { kind: "encode", schema, method, input, error: error.message };
  }
}

function decodeCase(schema, method, hex) {
  const definition = methodOf(schema, method);
  try {
    const object = definition.responseDeserialize(Buffer.from(hex, "hex"));
    return { kind: "decode", schema, method, hex, json: JSON.stringify(object, null, 2) };
  } catch (error) {
    return { kind: "decode", schema, method, hex, error: error.message };
  }
}

const LONG_MAX = "9223372036854775807";
const ENCODE = [
  ["rich", "Scalars", {}],
  ["rich", "Scalars", { f_double: 1.5, f_float: 0.1, f_int32: -1, f_int64: "-2", f_uint32: 4294967295 }],
  ["rich", "Scalars", { f_uint64: "18446744073709551615", f_sint32: -5, f_sint64: "-9", f_fixed32: 7 }],
  ["rich", "Scalars", { f_fixed64: "123", f_sfixed32: -8, f_sfixed64: "-1234567890123", f_bool: true }],
  ["rich", "Scalars", { f_string: "héllo ☃ 😀", f_bytes: "aGVsbG8=", f_enum: "GREEN" }],
  ["rich", "Scalars", { f_int32: 0, f_int64: "0", f_bool: false, f_string: "", f_bytes: "", f_enum: 0 }],
  ["rich", "Scalars", { f_int32: "12abc", f_uint32: -1, f_double: "1e3", f_float: "x" }],
  ["rich", "Scalars", { f_int32: 3.7, f_int64: 3.7, f_uint64: -3, f_sint64: 1e20 }],
  ["rich", "Scalars", { f_int64: LONG_MAX, f_sint64: "-9223372036854775808" }],
  ["rich", "Scalars", { f_int64: "99999999999999999999" }],
  ["rich", "Scalars", { f_int64: "" }],
  ["rich", "Scalars", { f_int64: "1-2" }],
  ["rich", "Scalars", { f_int64: "-" }],
  ["rich", "Scalars", { f_int64: "NaN", f_uint64: "Infinity", f_fixed64: "0x10" }],
  ["rich", "Scalars", { f_int64: null, f_string: null, f_enum: null }],
  ["rich", "Scalars", { f_int64: { low: 5, high: 1 } }],
  ["rich", "Scalars", { f_int64: true, f_uint64: [1, 2] }],
  ["rich", "Scalars", { f_bytes: "not base64!" }],
  ["rich", "Scalars", { f_bytes: "YQ" }],
  ["rich", "Scalars", { f_bytes: "YQ=" }],
  ["rich", "Scalars", { f_bytes: "Y" }],
  ["rich", "Scalars", { f_bytes: "a-_b" }],
  ["rich", "Scalars", { f_bytes: [1, 2, 300, -1, "7"] }],
  ["rich", "Scalars", { f_bytes: { length: 2, 0: 9, 1: 8 } }],
  ["rich", "Scalars", { f_bytes: 5 }],
  ["rich", "Scalars", { f_bytes: null }],
  ["rich", "Scalars", { f_enum: "CRIMSON" }],
  ["rich", "Scalars", { f_enum: "BLUE" }],
  ["rich", "Scalars", { f_enum: -3 }],
  ["rich", "Scalars", { f_enum: 99 }],
  ["rich", "Scalars", { f_enum: "MISSING" }],
  ["rich", "Scalars", { f_enum: true }],
  ["rich", "Scalars", { f_bool: "false", f_string: 12.5, f_double: true }],
  ["rich", "Scalars", { f_string: { a: 1 } }],
  ["rich", "Scalars", { f_string: [1, [2, 3], null] }],
  ["rich", "Scalars", { f_double: "-0", f_float: 3.4e39, f_int32: 2147483648 }],
  ["rich", "Scalars", { unknown_field: 1, f_int32: 1 }],
  ["rich", "Scalars", []],
  ["rich", "Scalars", "text"],
  ["rich", "Scalars", null],
  ["rich", "Scalars", 5],
  ["rich", "Repeats", {}],
  ["rich", "Repeats", { r_int32: [1, -1, 300], r_int64: ["1", 2, "-3"], r_double: [0.5, "-0"] }],
  ["rich", "Repeats", { r_bool: [true, false, 1], r_enum: ["RED", 2, "NOPE", -3, 50] }],
  ["rich", "Repeats", { r_string: ["a", "", 3], r_bytes: ["AQI=", [5]], r_inner: [{ label: "x" }, {}] }],
  ["rich", "Repeats", { r_sint64: ["-1", "1"], r_fixed32: [1, 2], r_float: [1.25], r_uint64: ["5"] }],
  ["rich", "Repeats", { r_int32: [] }],
  ["rich", "Repeats", { r_int32: "1,2" }],
  ["rich", "Repeats", { r_int32: { 0: 1 } }],
  ["rich", "Repeats", { r_int32: 0, r_int64: "" }],
  ["rich", "Repeats", { r_inner: [1] }],
  ["rich", "Repeats", { r_inner: [null] }],
  ["rich", "Repeats", { r_bytes: [null] }],
  ["rich", "Repeats", { r_bytes: [5] }],
  ["rich", "Repeats", { r_string: [null] }],
  ["rich", "Repeats", { r_int64: [null] }],
  ["rich", "Repeats", { r_enum: [null, true] }],
  ["rich", "Maps", {}],
  ["rich", "Maps", { m_str: { b: "2", a: "1", 10: "ten", 2: "two" } }],
  ["rich", "Maps", { m_int32: { "-1": "5", 7: 8, x: "1" } }],
  ["rich", "Maps", { m_int64: { "-9": "neg", 12345678901: "big" } }],
  ["rich", "Maps", { m_uint32: { 1: true, 2: 0 }, m_uint64: { 3: 1.5 } }],
  ["rich", "Maps", { m_sint32: { "-2": "GREEN", 4: "NOPE", 5: 9 } }],
  ["rich", "Maps", { m_sint64: { "-3": "AQ==" }, m_fixed32: { 9: { label: "in" } } }],
  ["rich", "Maps", { m_fixed64: { 1: 2.5 }, m_sfixed32: { "-4": 4 }, m_sfixed64: { "-5": -5 } }],
  ["rich", "Maps", { m_bool: { true: "t", false: "f", "": "empty" } }],
  ["rich", "Maps", { m_inner: { k: { weight: "3", children: [{ label: "c" }] } } }],
  ["rich", "Maps", { m_int64: { "": "x" } }],
  ["rich", "Maps", { m_int64: { "1-1": "x" } }],
  ["rich", "Maps", { m_str: ["a", "b"] }],
  ["rich", "Maps", { m_str: "x" }],
  ["rich", "Maps", { m_inner: { k: 5 } }],
  ["rich", "Maps", { m_inner: { k: null } }],
  ["rich", "Maps", { m_str: { k: null } }],
  ["rich", "Maps", { m_sint64: { 1: null } }],
  ["rich", "Maps", { m_sint64: { 1: 5 } }],
  ["rich", "Choices", {}],
  ["rich", "Choices", { p_text: "t" }],
  ["rich", "Choices", { p_amount: "5", p_text: "both" }],
  ["rich", "Choices", { p_inner: { color: "RED" }, opt_count: 0, opt_note: "" }],
  ["rich", "Choices", { p_color: "BLUE", plain: "p", pick: "p_text" }],
  ["rich", "Choices", { opt_count: null, _opt_count: "opt_count" }],
  ["rich", "Wellknown", {}],
  ["rich", "Wellknown", { at: { seconds: "1700000000", nanos: 5 }, boxed: { value: "9" } }],
  ["rich", "Wellknown", { name: { value: "n" }, meta: { fields: { a: { stringValue: "x" } } } }],
  ["rich", "Wellknown", { any: { "@type": "type.googleapis.com/conv.rich.Inner", label: "l", weight: 2 } }],
  ["rich", "Wellknown", { any: { "@type": "conv.rich.Inner", label: "short" } }],
  ["rich", "Wellknown", { any: { "@type": ".conv.rich.Inner", label: "dot" } }],
  ["rich", "Wellknown", { any: { "@type": "x/google.protobuf.Timestamp", seconds: "3" } }],
  ["rich", "Wellknown", { any: { "@type": "Timestamp", seconds: "4" } }],
  ["rich", "Wellknown", { any: { "@type": "x/Missing", type_url: "u", value: "AQ==" } }],
  ["rich", "Wellknown", { any: { type_url: "raw", value: "AQI=" } }],
  ["rich", "Wellknown", { any: { "@type": "x/conv.rich.Color" } }],
  ["rich", "Wellknown", { any: { "@type": "x/conv.rich.Conv" } }],
  ["rich", "Wellknown", { any: { "@type": "x/conv" } }],
  ["rich", "Wellknown", { any: { "@type": "x/" } }],
  ["rich", "Wellknown", { any: { "@type": 5 } }],
  ["rich", "Wellknown", { any: { "@type": ["a"] } }],
  ["rich", "Wellknown", { any: { "@type": "" , type_url: "e" } }],
  ["rich", "Wellknown", { anys: [{ "@type": "/conv.rich.Empty" }, { type_url: "b" }] }],
  ["rich", "Wellknown", { any: { "@type": "x/conv.rich.Inner", label: 5, children: "bad" } }],
  ["rich", "Any", { "@type": "x/conv.rich.Inner", label: "top" }],
  ["rich", "Any", { type_url: "t", value: "AA==" }],
  ["rich", "Empty", {}],
  ["rich", "Empty", { anything: 1 }],
  ["rich", "Empty", []],
  ["rich", "Empty", "x"],
  ["rich", "Rich", { scalars: 5 }],
  ["rich", "Rich", { scalars: [] }],
  ["rich", "Rich", { scalars: null, repeats: { r_inner: [{ children: [{ color: 1 }] }] } }],
  ["rich", "Rich", { empty: "x" }],
  ["rich", "Rich", { empty: {} }],
  ["rich", "Rich", { inner: { weight: "1", label: "l", children: [{}, { label: "c" }] }, next: { next: {} } }],
  ["rich", "Inner", { children: [{ children: [{ children: [{ label: "deep" }] }] }] }],
  ["legacy", "Legacy", { id: "a" }],
  ["legacy", "Legacy", { id: "a", count: 0, packed_ids: [1, 2], loose_ids: [3, 4], kind: "KIND_TWO" }],
  ["legacy", "Legacy", { id: "a", block: { note: "n" }, row: [{ cell: "1" }, { cell: "2" }] }],
  ["legacy", "Legacy", { id: "a", kind: 0 }],
  ["legacy", "Legacy", { id: "a", kind: "NOPE" }],
  ["rich-descriptor", "Scalars", { f_enum: "CRIMSON", f_int64: "5" }],
];

function deep(depth) {
  let node = {};
  for (let i = 0; i < depth; i++) node = { children: [node] };
  return node;
}
ENCODE.push(["rich", "Inner", deep(99)]);
ENCODE.push(["rich", "Inner", deep(100)]);
ENCODE.push(["rich", "Inner", deep(101)]);
ENCODE.push(["rich", "Inner", deep(102)]);
let anyChain = { label: "end" };
for (let i = 0; i < 120; i++) anyChain = { "@type": "x/conv.rich.Wellknown", any: anyChain };
ENCODE.push(["rich", "Any", anyChain]);

const cases = ENCODE.map(([schema, method, input]) => encodeCase(schema, method, input));

// Decode: every encodable payload, then its truncations and byte flips.
let seed = 42;
function random() {
  seed = (seed * 1103515245 + 12345) & 0x7fffffff;
  return seed / 0x80000000;
}

const RESPONSE_METHOD = { Any: "Any" };
const decodes = [];
for (const c of cases) {
  if (c.hex === undefined) continue;
  const bytes = Buffer.from(c.hex, "hex");
  const method = RESPONSE_METHOD[c.method] ?? c.method;
  decodes.push([c.schema, method, c.hex]);
  if (bytes.length === 0 || bytes.length > 400) continue;
  for (const cut of new Set([1, Math.floor(bytes.length / 2), bytes.length - 1])) {
    if (cut > 0 && cut < bytes.length) decodes.push([c.schema, method, bytes.subarray(0, cut).toString("hex")]);
  }
  for (let i = 0; i < 3; i++) {
    const copy = Buffer.from(bytes);
    copy[Math.floor(random() * copy.length)] = Math.floor(random() * 256);
    decodes.push([c.schema, method, copy.toString("hex")]);
  }
}

const HANDMADE = [
  ["rich", "Scalars", ""],
  ["rich", "Scalars", "ff"],
  ["rich", "Scalars", "ffffffffffffffffffffff01"],
  ["rich", "Scalars", "18ffffffffffffffffff01"],
  ["rich", "Scalars", "18ffffffff0f"],
  ["rich", "Scalars", "18ffffffffff"],
  ["rich", "Scalars", "20ffffffffffffffffff7f"],
  ["rich", "Scalars", "20ffffffffffffffffffff01"],
  ["rich", "Scalars", "2080808080808080808001"],
  ["rich", "Scalars", "2080"],
  ["rich", "Scalars", "4d0100"],
  ["rich", "Scalars", "09000000000000f03f"],
  ["rich", "Scalars", "09000000"],
  ["rich", "Scalars", "0900000000000000"],
  ["rich", "Scalars", "51010000"],
  ["rich", "Scalars", "1500000080"],
  ["rich", "Scalars", "150000c07f"],
  ["rich", "Scalars", "09000000000000f07f"],
  ["rich", "Scalars", "09000000000000f8ff"],
  ["rich", "Scalars", "0900000000000000800a"],
  ["rich", "Scalars", "7205c3a9e298"],
  ["rich", "Scalars", "720aff"],
  ["rich", "Scalars", "7a05010203"],
  ["rich", "Scalars", "7a00"],
  ["rich", "Scalars", "8001fdffffffffffffffff01"],
  ["rich", "Scalars", "800163"],
  ["rich", "Scalars", "800101"],
  ["rich", "Scalars", "6802"],
  ["rich", "Scalars", "3801"],
  ["rich", "Scalars", "4003"],
  ["rich", "Scalars", "0f"],
  ["rich", "Scalars", "0e"],
  ["rich", "Scalars", "f80701"],
  ["rich", "Scalars", "fa0703616263"],
  ["rich", "Scalars", "fb07fc07"],
  ["rich", "Scalars", "fb0708011a00fc07"],
  ["rich", "Scalars", "fb07"],
  ["rich", "Scalars", "fd07010203"],
  ["rich", "Scalars", "f907"],
  ["rich", "Scalars", "1801"],
  ["rich", "Scalars", "1a03010203"],
  ["rich", "Scalars", "0a00"],
  ["rich", "Scalars", "0a0401020304"],
  ["rich", "Repeats", "0a03017f05"],
  ["rich", "Repeats", "0801080208ff01"],
  ["rich", "Repeats", "0a0201"],
  ["rich", "Repeats", "0a02ff"],
  ["rich", "Repeats", "2a0201fd"],
  ["rich", "Repeats", "28032863"],
  ["rich", "Repeats", "32026869320130"],
  ["rich", "Repeats", "42024001420210014200"],
  ["rich", "Repeats", "4a020102"],
  ["rich", "Repeats", "48014802"],
  ["rich", "Repeats", "52080100000002000000"],
  ["rich", "Repeats", "1a08000000000000e03f"],
  ["rich", "Repeats", "220101"],
  ["rich", "Maps", "0a00"],
  ["rich", "Maps", "0a050a01611201"],
  ["rich", "Maps", "0a03120162"],
  ["rich", "Maps", "0a030a0161"],
  ["rich", "Maps", "0a0612016212016c"],
  ["rich", "Maps", "0a080a01611201621801"],
  ["rich", "Maps", "0a050a016112016e0a050a016112016f"],
  ["rich", "Maps", "120408ff0110ff"],
  ["rich", "Maps", "12020801"],
  ["rich", "Maps", "1a06087f12017a"],
  ["rich", "Maps", "1a0d08ffffffffffffffffff0112017a"],
  ["rich", "Maps", "1a04120161"],
  ["rich", "Maps", "1a0408801001"],
  ["rich", "Maps", "220408011001"],
  ["rich", "Maps", "2a0b080a1100000000000004c0"],
  ["rich", "Maps", "320408031063"],
  ["rich", "Maps", "320408041001"],
  ["rich", "Maps", "3a050801120101"],
  ["rich", "Maps", "3a0408011200"],
  ["rich", "Maps", "42070d0300000012001220"],
  ["rich", "Maps", "42050d07000000"],
  ["rich", "Maps", "420a0d0700000012031201"],
  ["rich", "Maps", "4a0d0902000000000000001500002040"],
  ["rich", "Maps", "520a0dfcffffff1004"],
  ["rich", "Maps", "5a0d09fbffffffffffffff1009"],
  ["rich", "Maps", "620508011201"],
  ["rich", "Maps", "620408001200"],
  ["rich", "Maps", "6a0d0a016b12080801120463686964"],
  ["rich", "Maps", "6a030a016b"],
  ["rich", "Maps", "6a050a016b1200"],
  ["rich", "Maps", "0a050a015f5f70726f746f5f5f"],
  ["rich", "Maps", "0a0d0a095f5f70726f746f5f5f120178"],
  ["rich", "Maps", "0a0e0a0b636f6e7374727563746f72120178"],
  ["rich", "Choices", "0a01611002"],
  ["rich", "Choices", "1005"],
  ["rich", "Choices", "2003"],
  ["rich", "Choices", "28002a00"],
  ["rich", "Choices", "1a00"],
  ["rich", "Wellknown", "0a1d0a1b747970652e676f6f676c65617069732e636f6d2f782e5912020801"],
  ["rich", "Wellknown", "120608011005"],
  ["rich", "Wellknown", "1a020809"],
  ["rich", "Wellknown", "220e0a0c0a01611207120578797a7a"],
  ["rich", "Wellknown", "2a00"],
  ["rich", "Wellknown", "32030a016e"],
  ["rich", "Any", "0a0161120201ff"],
  ["rich", "Empty", "0801"],
  ["rich", "Empty", "ff"],
  ["rich", "Empty", ""],
  ["rich", "Rich", "3200"],
  ["rich", "Rich", "3a020a00"],
  ["rich", "Rich", "3a03080110"],
  ["rich", "Rich", "4200420a3a00"],
  ["rich", "Rich", "3a020801" + "3a021201"],
  ["rich", "Inner", "2200"],
  ["rich", "Inner", "18fdffffffffffffffff01"],
  ["rich", "Inner", "1801"],
  ["rich", "Inner", "18e400"],
  ["legacy", "Legacy", ""],
  ["legacy", "Legacy", "0a0161"],
  ["legacy", "Legacy", "1007"],
  ["legacy", "Legacy", "0a01611a0301020320032004"],
  ["legacy", "Legacy", "0a0161220203042001"],
  ["legacy", "Legacy", "0a01612b32016e2c"],
  ["legacy", "Legacy", "0a01613b40013c3b40023c"],
  ["legacy", "Legacy", "0a01612b"],
  ["legacy", "Legacy", "0a01613b4001"],
  ["legacy", "Legacy", "0a01614803"],
  ["legacy", "Legacy", "0a01614801"],
  ["rich-descriptor", "Scalars", "8001018001"],
  ["rich-descriptor", "Scalars", "800101"],
  ["rich-descriptor", "Inner", "1801"],
];
decodes.push(...HANDMADE);

function nested(depth) {
  // Inner.children (4) nested `depth` times
  let bytes = Buffer.alloc(0);
  for (let i = 0; i < depth; i++) bytes = Buffer.concat([Buffer.from([0x22]), varint(bytes.length), bytes]);
  return bytes.toString("hex");
}
for (const depth of [99, 100, 101, 102]) decodes.push(["rich", "Inner", nested(depth)]);
let group = Buffer.alloc(0);
for (let i = 0; i < 101; i++) group = Buffer.concat([Buffer.from([0x0b]), group, Buffer.from([0x0c])]);
decodes.push(["rich", "Empty", group.toString("hex")]);
decodes.push(["rich", "Scalars", Buffer.concat([Buffer.from([0xfb, 0x07]), group, Buffer.from([0xfc, 0x07])]).toString("hex")]);

for (const [schema, method, hex] of decodes) cases.push(decodeCase(schema, method, hex));

// proto-loader writes every file as proto3 (`toDescriptor("proto3")`), which prost-reflect
// rejects for legacy.proto's enum; real descriptors carry their own syntax, so only rich is kept.
const sets = { "rich-descriptor": richSet.toString("base64") };
writeFileSync(out, `${JSON.stringify({ protos: { rich: RICH, legacy: LEGACY }, sets, cases }, null, 1)}\n`);
console.log(`wrote ${cases.length} cases to ${out}`);
