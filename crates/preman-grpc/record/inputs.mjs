// Writes `record/inputs.jsonl`: the calls the gRPC suites make to the bridged grpc helpers, on the
// real fixture workspace (test/fixtures/ws: echo.proto, streaming.proto, the Descriptor Only
// request's embedded descriptor), plus the edges each helper has to get right and one case per
// place the original throws. Every argument is in the shape `record/original.mjs` takes (stores as
// their fields, `includeDirs` for `includeDirsFor`, probes to encode and decode). Run from the
// repository root:
//
//   node --import ./rust/ts-source.mjs crates/preman-grpc/record/inputs.mjs
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { VariableStore } from "@preman/core/vars/store.js";

const HERE = dirname(fileURLToPath(import.meta.url));
const CRATE = resolve(HERE, "..");
const REPO = resolve(CRATE, "../..");
const UNDEFINED = { $undefined: true };

const WS = join(REPO, "test/fixtures/ws");
const PROTO_ROOT = join(WS, "src/main/proto");
const ECHO = join(PROTO_ROOT, "echo/echo.proto");
const STREAMING = join(PROTO_ROOT, "echo/streaming.proto");
const PAYMENT = join(WS, "postman/collections/payment");
const ECHO_REQUEST = join(PAYMENT, "Echo.request.yaml");
const FIXTURES = join(CRATE, "fixtures");
const ODD = join(FIXTURES, "proto/odd");
const RICH_ROOT = join(REPO, "crates/preman-protobuf/tests/fixtures/proto");
const DESCRIPTOR = /^methodDescriptor: (\S+)$/m.exec(readFileSync(join(PAYMENT, "Descriptor Only.request.yaml"), "utf8"))[1];

const STORE = new VariableStore({
  environment: {
    grpc_url: "localhost:19099",
    greeting: "hello",
    trans_id: "260101123",
    mode: "SUCCEED",
    token: "tok-1",
    user: "admin",
    pass: "s3cret",
    method: "test.echo.EchoService.Echo",
    tls_url: "grpcs://api.zalopay.vn",
  },
});
const EMPTY = new VariableStore();

function serialize(_key, value) {
  if (value === undefined) return UNDEFINED;
  if (value instanceof Map) return { $map: [...value] };
  if (value instanceof Set) return { $set: [...value] };
  return value;
}

const lines = [];
const call = (fn, ...args) => lines.push(JSON.stringify({ fn, args }, serialize));

// parseMessageBody
const BODIES = [
  "",
  "   \n\t",
  "{}",
  '{"text": "hi", "amount": "9007199254740993"}',
  "// only a comment\n",
  "/* block */",
  '{\n  // why\n  "a": 1, /* inline */ "b": [1, 2]\n}',
  '{"a": "// not a comment", "b": "/* nor this */"}',
  "[1, 2, 3]",
  '"just a string"',
  "42",
  "-0",
  "1e400",
  "null",
  "true",
  '{"constructor": {"x": 1}, "2": "two", "1": "one", "b": 0}',
  '{"a": 1, "a": 2}',
  '{"a":}',
  "{",
  "[1,]",
  "nope",
  '{"a": 1}x',
  '{"a": 1,\n "b": tru}',
  '{\n  "text": "hi",\n  "amount": 12,\n}',
  '{"long": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", oops}',
  '{"a": "\\x"}',
  '{"a": "\u0001"}',
  '{"a": "unterminated',
  '{"a": -}',
  '{"a": 1.}',
  '{"a": 1e}',
  "{'a': 1}",
  "// comment\n{\"a\" 1}",
  "\ufeff{}",
  "{\r\n\"a\": 1,\r\n\"b\" 2}",
  '{"emoji": "😀", bad}',
  "undefined",
];
for (const raw of BODIES) {
  call("parseMessageBody", raw, "request body is not valid JSON");
  call("parseMessageBody", raw, "label");
}

// splitMethodPath
const METHOD_PATHS = [
  "test.echo.EchoService.Echo",
  "/test.echo.EchoService/Echo",
  "test.echo.EchoService/Echo",
  "  /test.echo.EchoService/Echo  ",
  "/a/b/c",
  "a//b",
  "//a/b",
  "/",
  "",
  "   ",
  "Echo",
  ".Echo",
  "Svc.",
  "Svc.Echo",
  "a/",
  "/a",
  "a.b.c.",
  "\u00a0pkg.Svc.M\ufeff",
];
for (const path of METHOD_PATHS) call("splitMethodPath", path);

// listMethods / isServiceDefinition
const SERVICE = { Ping: { path: "/test.echo.EchoService/Ping" }, Echo: { path: "/test.echo.EchoService/Echo" } };
const PACKAGES = [
  {
    "test.echo.EchoService": SERVICE,
    "test.echo.EchoRequest": { format: "Protocol Buffer 3 DescriptorProto", type: {}, fileDescriptorProtos: [] },
    "a.Z": { Zed: { path: "/a.Z/Zed" }, Alpha: { path: "/a.Z/Alpha" } },
    "test.echo.ReturnCode": { format: "Protocol Buffer 3 EnumDescriptorProto", type: {} },
  },
  {},
  { "b.Svc": { M: { path: 1 } }, "c.Svc": { M: { path: "/c.Svc/M" } }, "Ä.S": { é: { path: "x" } }, "Z.S": { e: { path: "y" } } },
  { "x.Y": {} },
];
for (const pkg of PACKAGES) call("listMethods", pkg);
const ENTRIES = [
  SERVICE,
  {},
  { a: { path: 1 } },
  { a: { path: "x" }, b: { nope: true } },
  { a: null },
  [{ path: "x" }],
  [],
  "svc",
  7,
  null,
  true,
  UNDEFINED,
  { format: "x", type: {} },
];
for (const entry of ENTRIES) call("isServiceDefinition", entry);

// parseAuthority / shouldUseTls
const AUTHORITIES = [
  "localhost:9090",
  "  localhost:9090  ",
  "grpc://localhost:9090",
  "GRPCS://Api.Example.com",
  "https://api.zalopay.vn/path?q=1#f",
  "http://host:80/a/b",
  "h2c+x.y-z://host:1",
  "1http://host:2",
  "[::1]:50051",
  "[::1]",
  "[::1]x",
  "[::1",
  "grpcs://[fe80::1]:443/x",
  "host:",
  ":9090",
  "host:port:9090",
  "host",
  "",
  "   ",
  "/path/only",
  "?q",
  "#f",
  "unix:///tmp/socket",
  "dns:///host:1",
  "user@host:22",
  "HOST.ZALOPAY.VN:9090",
  "a.zalopay.vn.evil:1",
];
for (const raw of AUTHORITIES) call("parseAuthority", raw);
const TLS_INPUTS = [
  { host: "localhost", port: "9090", scheme: UNDEFINED },
  { host: "localhost", port: "443", scheme: UNDEFINED },
  { host: "localhost", port: "0443", scheme: UNDEFINED },
  { host: "localhost", port: "9090", scheme: "grpcs" },
  { host: "localhost", port: "9090", scheme: "https" },
  { host: "localhost", port: "9090", scheme: "HTTPS" },
  { host: "localhost", port: "9090", scheme: "grpc" },
  { host: "API.ZaloPay.VN", port: "9090", scheme: UNDEFINED },
  { host: "zalopay.vn", port: "1", scheme: UNDEFINED },
  { host: "x.zalopay.vn.", port: UNDEFINED, scheme: UNDEFINED },
  { host: "İ.zalopay.vn", port: "1", scheme: UNDEFINED },
  { host: "", port: UNDEFINED, scheme: UNDEFINED },
  { host: null, port: "1", scheme: UNDEFINED },
  { host: UNDEFINED, port: "1", scheme: UNDEFINED },
  { host: 7, port: "1", scheme: UNDEFINED },
  { host: null, port: "443", scheme: UNDEFINED },
  { host: 7, port: "1", scheme: "grpcs" },
  { host: "h", port: 443, scheme: UNDEFINED },
];
for (const input of TLS_INPUTS) call("shouldUseTls", input);

// readLocalGrpcPort
const LOCALS = [
  "number",
  "string",
  "zero",
  "negative",
  "float",
  "hex",
  "huge",
  "bool",
  "empty-string",
  "no-grpc",
  "empty",
  "scalar",
  "broken",
  "duplicate",
];
const LOCAL_ROOTS = [WS, join(FIXTURES, "missing"), ...LOCALS.map((name) => join(FIXTURES, "local", name))];
for (const root of LOCAL_ROOTS) call("readLocalGrpcPort", root);

// resolveTarget
const TARGETS = [
  { url: "localhost:9090", workspaceRoot: WS },
  { url: "  grpcs://api.example.com:8443/x  ", workspaceRoot: WS },
  { url: "api.zalopay.vn:9090", workspaceRoot: WS },
  { url: "api.zalopay.vn:9090", workspaceRoot: WS, tlsOverride: false },
  { url: "localhost:9090", workspaceRoot: WS, tlsOverride: true },
  { url: "localhost:9090", workspaceRoot: WS, override: "other:1" },
  { url: "localhost:9090", workspaceRoot: WS, override: "   " },
  { url: "localhost:9090", workspaceRoot: WS, override: "" },
  { url: "", workspaceRoot: WS },
  { url: "   ", workspaceRoot: WS, defaultPort: 1234 },
  { url: "", workspaceRoot: join(FIXTURES, "missing") },
  { url: "", workspaceRoot: join(FIXTURES, "missing"), defaultPort: 1234 },
  { url: "", workspaceRoot: join(FIXTURES, "local/huge") },
  { url: "", workspaceRoot: join(FIXTURES, "local/string"), tlsOverride: true },
  { url: "", workspaceRoot: join(FIXTURES, "local/zero"), defaultPort: 443 },
  { url: "host", workspaceRoot: WS },
  { url: "host:", workspaceRoot: WS },
  { url: "/only/path", workspaceRoot: WS },
  { url: "grpc://", workspaceRoot: WS },
  { url: "x", workspaceRoot: WS, override: "nohost" },
  { url: "x", workspaceRoot: WS, override: "grpcs://" },
  { url: "[::1]", workspaceRoot: WS },
  { url: "[::1]:443", workspaceRoot: WS },
];
for (const options of TARGETS) call("resolveTarget", options);

// applyGrpcAuth
const META = [
  { key: "x-request-id", value: "r1" },
  { key: "Authorization", value: "Bearer old" },
  { key: "authorization", value: "Bearer disabled", disabled: true },
];
const AUTHS = [
  UNDEFINED,
  { type: "noauth" },
  { type: "  " },
  { type: "bearer", credentials: { token: "{{token}}" } },
  { type: "Bearer", credentials: [{ key: "token", value: "abc" }] },
  { type: "bearer", credentials: { token: "" } },
  { type: "basic", credentials: { username: "{{user}}", password: "{{pass}}" } },
  { type: "apikey", credentials: { key: "X-Api-Key", value: "k1" } },
  { type: "apikey", credentials: { key: "x-request-id", value: "k2", in: "header" } },
  { type: "apikey", credentials: { key: "X-Api-Key", value: "k1", in: " Query " } },
  { type: "apikey", credentials: { key: "", value: "k1" } },
  { type: "apikey", credentials: { key: 12, value: { nested: true } } },
  { type: "digest", credentials: {} },
  { type: "bearer", credentials: { token: "{{missing}}" } },
];
for (const auth of AUTHS) {
  call("applyGrpcAuth", { auth, metadata: structuredClone(META), store: STORE });
  call("applyGrpcAuth", { auth, metadata: [], store: STORE });
}
call("applyGrpcAuth", {
  auth: { type: "bearer", credentials: { token: "t" } },
  metadata: [{ key: "AUTHORIZATION", value: "x", disabled: true }, { key: "Authorization", value: "y" }],
  store: EMPTY,
});

// resolveMethod
const ECHO_PROBES = {
  encode: [
    { text: "hi", amount: "9007199254740993", trans_id: "260101123", mode: "SUCCEED" },
    {},
    { text: "", amount: 0, mode: 0 },
    { amount: -1, mode: "NOPE" },
    { mode: 7, amount: "abc" },
    { text: 5, amount: { low: 1, high: 2 } },
    [],
    { amount: null, text: null },
    { amount: 1.9e19 },
    { text: "ü😀" },
  ],
  decode: [
    "",
    "0801120268691a0568656c6c6f2095012a03313233",
    "0803",
    "0807",
    "20ffffffffffffffffff01",
    "ff",
    "0a05",
    "1a",
    "3a0161",
    "080112026869",
  ],
};
const ECHO_METHOD = {
  requestFilePath: ECHO_REQUEST,
  schemaLocation: "../../../src/main/proto/echo/echo.proto",
  methodDescriptor: UNDEFINED,
  methodPath: "test.echo.EchoService.Echo",
  includeDirs: [PROTO_ROOT],
  ...ECHO_PROBES,
};
const DESCRIPTOR_PROBES = {
  encode: [
    { product_code: "AC005" },
    { product_code: "AC005", system_id: "AEV2_SYSTEM", trans_id: { value: "5" }, transaction_amount: "100" },
    { source_asset: { user_wallet: { zalopay_id: "z1" } }, fee_items: [{ type: "TRANS_FEE", amount: 3 }] },
    { system_id: "NOPE", fee_items: {} },
  ],
  decode: ["", "08011202686922080a0208011a0161", "0809", "1a"],
};
const METHODS = [
  ECHO_METHOD,
  { ...ECHO_METHOD, methodPath: "/test.echo.EchoService/Ping", encode: [{}], decode: ["0801"] },
  { ...ECHO_METHOD, methodPath: "test.echo.EchoService/Echo", schemaLocation: ECHO },
  { ...ECHO_METHOD, includeDirs: [] },
  { ...ECHO_METHOD, includeDirs: [join(FIXTURES, "missing"), PROTO_ROOT] },
  { ...ECHO_METHOD, methodPath: "test.echo.Nope.Echo" },
  { ...ECHO_METHOD, methodPath: "test.echo.EchoService.Nope" },
  { ...ECHO_METHOD, methodPath: "test.echo.EchoRequest.text" },
  { ...ECHO_METHOD, methodPath: "test.echo.ReturnCode.OK" },
  { ...ECHO_METHOD, methodPath: "Echo" },
  { ...ECHO_METHOD, methodPath: "/a/b/c" },
  { ...ECHO_METHOD, schemaLocation: "./missing.proto" },
  { ...ECHO_METHOD, schemaLocation: UNDEFINED },
  { ...ECHO_METHOD, schemaLocation: "./missing.proto", methodDescriptor: DESCRIPTOR, methodPath: "pe.aev2.ExchangeService.Exchange", ...DESCRIPTOR_PROBES },
  { ...ECHO_METHOD, schemaLocation: UNDEFINED, methodDescriptor: DESCRIPTOR, methodPath: "pe.aev2.ExchangeService.Exchange", ...DESCRIPTOR_PROBES },
  { ...ECHO_METHOD, methodDescriptor: DESCRIPTOR, preferDescriptor: true, methodPath: "pe.aev2.ExchangeService.Exchange", ...DESCRIPTOR_PROBES },
  { ...ECHO_METHOD, methodDescriptor: DESCRIPTOR, preferDescriptor: true },
  { ...ECHO_METHOD, methodDescriptor: DESCRIPTOR },
  { ...ECHO_METHOD, schemaLocation: UNDEFINED, methodDescriptor: DESCRIPTOR, methodPath: "pe.aev2.ExchangeService.Nope" },
  { ...ECHO_METHOD, schemaLocation: UNDEFINED, methodDescriptor: "", methodPath: "pe.aev2.ExchangeService.Exchange" },
  { ...ECHO_METHOD, schemaLocation: UNDEFINED, methodDescriptor: "@@@@", methodPath: "a.B.C" },
  { ...ECHO_METHOD, schemaLocation: "./missing.proto", methodDescriptor: "!!", methodPath: "a.B.C" },
  { ...ECHO_METHOD, schemaLocation: UNDEFINED, methodDescriptor: 5, methodPath: "a.B.C" },
  { ...ECHO_METHOD, schemaLocation: UNDEFINED, methodDescriptor: true, methodPath: "a.B.C" },
  { ...ECHO_METHOD, schemaLocation: UNDEFINED, methodDescriptor: { a: 1 }, methodPath: "a.B.C" },
  { ...ECHO_METHOD, schemaLocation: UNDEFINED, methodDescriptor: "CgVoZWxsbw==", methodPath: "a.B.C" },
  { ...ECHO_METHOD, schemaLocation: UNDEFINED, methodDescriptor: "AAAA", methodPath: "a.B.C" },
  { ...ECHO_METHOD, schemaLocation: join(ODD, "syntax.proto"), methodPath: "odd.S.M" },
  { ...ECHO_METHOD, schemaLocation: join(ODD, "missing-import.proto"), methodPath: "odd.S.M", includeDirs: [ODD, PROTO_ROOT] },
  { ...ECHO_METHOD, schemaLocation: join(ODD, "shapes.proto"), methodPath: "odd.shapes.Nothing.Go", includeDirs: [ODD, PROTO_ROOT] },
  {
    requestFilePath: join(ODD, "x.request.yaml"),
    schemaLocation: "shapes.proto",
    methodPath: "odd.shapes.Shapes.Back",
    includeDirs: [PROTO_ROOT, ODD],
    encode: [
      { name: "n", code: "OK", at: { seconds: "5", nanos: 7 }, counts: { a: "1", b: -2 }, blobs: ["AQI=", "", [1, 2]], flag: false },
      { code: "INVALID_ARGUMENT", counts: [], blobs: "x" },
    ],
    decode: ["", "0a016e1001", "1a0408051007220508011201612a0101300", "300122070a0161100f"],
  },
  { requestFilePath: join(ODD, "x.request.yaml"), schemaLocation: "bare.proto", methodPath: "Naked.Go", includeDirs: [ODD], encode: [{ a: "x" }], decode: ["0a0178"] },
  { requestFilePath: join(ODD, "x.request.yaml"), schemaLocation: "bare.proto", methodPath: "/Naked/Go", includeDirs: [ODD] },
  { ...ECHO_METHOD, schemaLocation: join(ODD, "syntax.proto"), methodDescriptor: DESCRIPTOR, methodPath: "pe.aev2.ExchangeService.Exchange" },
  {
    requestFilePath: join(RICH_ROOT, "conv/x.request.yaml"),
    schemaLocation: "rich.proto",
    methodPath: "conv.rich.Conv.Rich",
    includeDirs: [RICH_ROOT],
    encode: [{ scalars: { f_int64: "-5", f_bytes: "AQ==" }, maps: { m_bool: { true: 1 } }, choices: { p_color: "CRIMSON" } }],
    decode: ["0a0408011001"],
  },
];
for (const name of ["Chat", "Upload", "Download"]) {
  METHODS.push({ ...ECHO_METHOD, schemaLocation: STREAMING, methodPath: `test.echo.StreamService.${name}` });
}
for (const options of METHODS) call("resolveMethod", options);

// resolveGrpcCall
const ENTRY = { filePath: ECHO_REQUEST, ancestors: [{ kind: "collection", name: "payment" }] };
const ECHO_CALL = {
  $kind: "grpc-request",
  name: "Echo",
  url: "{{grpc_url}}",
  methodPath: "test.echo.EchoService.Echo",
  message: { content: '{\n  "text": "{{greeting}}",\n  "amount": "9007199254740993",\n  "trans_id": "{{trans_id}}",\n  "mode": "{{mode}}"\n}' },
  metadata: [{ key: "X-Request-Id", value: "{{trans_id}}" }],
  schema: { source: "file", location: "../../../src/main/proto/echo/echo.proto" },
};
const CALL = { entry: ENTRY, request: ECHO_CALL, store: STORE, workspaceRoot: WS, includeDirs: [PROTO_ROOT], ...ECHO_PROBES };
const CALLS = [
  CALL,
  { ...CALL, urlOverride: "other:1", tlsOverride: true },
  { ...CALL, request: { ...ECHO_CALL, url: "" } },
  { ...CALL, request: { ...ECHO_CALL, url: "{{tls_url}}:443" } },
  { ...CALL, request: { ...ECHO_CALL, url: "{{nope}}" } },
  { ...CALL, request: { ...ECHO_CALL, url: "{{nope}}" }, urlOverride: "localhost:1" },
  { ...CALL, request: { ...ECHO_CALL, methodPath: "{{method}}" } },
  { ...CALL, request: { ...ECHO_CALL, methodPath: "{{nope}}" } },
  { ...CALL, request: { ...ECHO_CALL, message: { content: '{"text": "{{nope}}"}' } } },
  { ...CALL, request: { ...ECHO_CALL, message: { content: '{"text": }' } } },
  { ...CALL, request: { ...ECHO_CALL, message: UNDEFINED } },
  { ...CALL, request: { ...ECHO_CALL, message: { content: "// nothing\n" } } },
  { ...CALL, request: { ...ECHO_CALL, metadata: { "X-One": "1", "x-two": "{{token}}", "": "dropped" } } },
  {
    ...CALL,
    request: {
      ...ECHO_CALL,
      metadata: [
        { key: "Authorization", value: "Bearer literal" },
        { key: "x-off", value: "1", disabled: true },
        { key: "X-Mixed", value: "a" },
      ],
      auth: { type: "bearer", credentials: { token: "{{token}}" } },
    },
  },
  { ...CALL, request: { ...ECHO_CALL, auth: { type: "apikey", credentials: { key: "k", value: "v", in: "query" } } } },
  {
    ...CALL,
    entry: {
      filePath: ECHO_REQUEST,
      ancestors: [
        { kind: "collection", name: "payment", auth: { type: "basic", credentials: { username: "{{user}}", password: "{{pass}}" } } },
        { kind: "folder", name: "nested" },
      ],
    },
  },
  {
    ...CALL,
    entry: {
      filePath: ECHO_REQUEST,
      ancestors: [
        { kind: "collection", name: "payment", auth: { type: "bearer", credentials: { token: "outer" } } },
        { kind: "folder", name: "nested", auth: { type: "apikey", credentials: { key: "x-key", value: "inner" } } },
      ],
    },
  },
  { ...CALL, request: { ...ECHO_CALL, auth: { type: "digest" } } },
  {
    ...CALL,
    request: { ...ECHO_CALL, schema: { source: "file", location: "./missing.proto" }, methodDescriptor: DESCRIPTOR, methodPath: "pe.aev2.ExchangeService.Exchange" },
    ...DESCRIPTOR_PROBES,
  },
  { ...CALL, request: { ...ECHO_CALL, schema: UNDEFINED } },
  { ...CALL, preferDescriptor: true, request: { ...ECHO_CALL, methodDescriptor: DESCRIPTOR } },
  { ...CALL, workspaceRoot: join(FIXTURES, "local/number"), request: { ...ECHO_CALL, url: "" } },
];
for (const options of CALLS) call("resolveGrpcCall", options);

writeFileSync(join(HERE, "inputs.jsonl"), `${lines.join("\n")}\n`);
console.log(`wrote ${lines.length} inputs`);
