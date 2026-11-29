// Writes `record/inputs.jsonl`: the calls the Vitest suites make to the bridged http helpers
// (test/http.test.ts, test/sse.test.ts), plus the edges each helper has to get right: header
// casing, disabled rows, query re-encoding, URL shapes, cookie attributes, chunk boundaries. Every
// argument is in the shape `record/original.mjs` takes (URLs as strings, stores as their fields).
// Run from the repository root:
//
//   node --import ./rust/ts-source.mjs crates/preman-http/record/inputs.mjs
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { VariableStore } from "@preman/core/vars/store.js";

const HERE = dirname(fileURLToPath(import.meta.url));
const UNDEFINED = { $undefined: true };

const STORE = new VariableStore({
  globals: { host: "api.example.com" },
  environment: {
    jwt_token: "tok-1",
    user: "admin",
    pass: "s3cret",
    sig: "a+b&c=d",
    empty: "",
    key_name: "X-Key",
    nested: "{{jwt_token}}",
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
const instance = (name, calls) =>
  lines.push(JSON.stringify({ class: name, ctor: [], calls: calls.map(([method, ...args]) => ({ method, args })) }, serialize));

// normalizeKeyValues
const SOURCES = [
  { "X-Trace": "abc", page: 2, exact: true },
  [{ key: "transaction_id", value: "1", disabled: true }, { key: "start_time", value: "2" }, { key: "no_value" }],
  { authorization: null },
  { 10: "ten", 2: "two", b: "bee", a: "ay", "-1": "neg", "01": "lead" },
  { "  spaced  ": " v ", "": "dropped", "\u00a0\ufeff": "blank", "\u0085x": "nel" },
  [{ key: "  k  ", value: 1.5 }, { key: "f", value: false, disabled: false }, { key: "", value: "x" }],
  [{ key: "n", value: 1e21 }, { key: "m", value: -0 }, { key: "u", value: UNDEFINED }],
  [],
  {},
  "nope",
  7,
  true,
  null,
  UNDEFINED,
  [null],
  [{}],
  [{ key: 5, value: "x" }],
  [{ key: "a", value: { nested: true } }],
  { a: ["list"] },
  [{ key: "a", value: [1] }],
];
for (const source of SOURCES) {
  call("normalizeKeyValues", source, "headers");
  call("normalizeKeyValues", source, "query params in /x");
}

// header helpers
const HEADER_LISTS = [
  [
    { key: "Content-Type", value: "application/json" },
    { key: "authorization", value: "" },
  ],
  [{ key: "Content-Type", value: "text/plain" }],
  [
    { key: "x-tag", value: "a" },
    { key: "X-Tag", value: "b" },
    { key: "accept", value: "*/*" },
  ],
  [{ key: "accept", value: "*/*" }],
  [
    { key: "authorization", value: "one" },
    { key: "accept", value: "*/*" },
    { key: "Authorization", value: "two" },
  ],
  [{ key: "Authorization", value: "parked", disabled: true }],
  [
    { key: "content-type", value: "old", disabled: true },
    { key: "CONTENT-TYPE", value: "new" },
    { key: "content-type", value: "" },
  ],
  [
    { key: "10", value: "ten" },
    { key: "2", value: "two" },
    { key: "b", value: "1" },
    { key: "2", value: "again" },
    { key: "Cookie", value: "a=1" },
    { key: "cookie", value: "b=2" },
  ],
  [
    { key: "İ", value: "dotted" },
    { key: "K", value: "kelvin" },
    { key: "ß", value: "sharp" },
  ],
  [],
];
const NAMES = ["content-type", "Content-Type", "missing", "authorization", "AUTHORIZATION", "i̇", "k", "SS", "x-tag", ""];
for (const list of HEADER_LISTS) {
  for (const name of NAMES) {
    call("findHeader", list, name);
    call("hasHeader", list, name);
    call("setHeaderIfAbsent", structuredClone(list), name, "application/json");
    call("replaceHeader", structuredClone(list), name, "Bearer x");
  }
  call("dropEmptyValues", list);
  call("toOutgoingHeaders", list);
}

// mergeQuery
const QUERY_URLS = [
  "http://host/api?error_code=20&exact=true",
  "http://host/api?a=1",
  "http://host/api",
  "http://host/api?",
  "http://host/api?a=b%20c&d=e+f&g",
  "http://host/api?x=%zz&y=%E2%82%AC#frag",
  "https://host:8443/p/q?tags=a&tags=b",
];
const QUERY_PARAMS = [
  [
    { key: "error_code", value: "20" },
    { key: "exact", value: "true" },
    { key: "page", value: "2" },
  ],
  [],
  [
    { key: "a", value: "2" },
    { key: "space", value: "a b+c&d=e" },
    { key: "unicode", value: "café €" },
  ],
  [
    { key: "tags", value: "c" },
    { key: "off", value: "1", disabled: true },
    { key: "*-._~", value: "!'()" },
  ],
];
for (const url of QUERY_URLS) for (const params of QUERY_PARAMS) call("mergeQuery", url, params);

// pathPortion and resolveHttpUrl
const RAW_URLS = [
  "https://api.example.com/v1/users?a=1",
  "localhost:8080/health",
  "/api/v1/login",
  "{{admin_http_url}}/api/v1/login?a=1",
  "http://old/api/v1/login",
  "http://host/x",
  "https://host/x",
  "ws://host/socket",
  "ftp://host/file",
  "https://host:8443/api/v1/login?a=1",
  "{{base}}/api",
  "http://host",
  "HTTP://Host.Example:80/A?b#c",
  "https://host:443/x",
  "http://[::1]:3000/x",
  "http://user:pw@host/x",
  "http://host/a b?q=1 2",
  "host",
  "",
  "   ",
  "http://",
  "http://exa mple.com/",
  "mailto:x@example.com",
  "//host/path",
  "api/v1",
  "http://host/%7Euser/../x",
];
for (const raw of RAW_URLS) {
  call("pathPortion", raw);
  call("resolveHttpUrl", { rawUrl: raw });
  call("resolveHttpUrl", { rawUrl: raw, override: "127.0.0.1:3000" });
}
const OVERRIDES = ["http://new/ignored", "https://new", "new:9000/", "  ", "", "ws://bad", "http://", "new?x=1", "{{x}}"];
for (const override of OVERRIDES) {
  call("resolveHttpUrl", { rawUrl: "http://old/api/v1/login", override });
  call("resolveHttpUrl", { rawUrl: "/api/v1/login?a=1", override });
}
for (const tlsOverride of [true, false]) {
  for (const raw of ["http://host/x", "https://host/x", "http://host:443/x", "https://host:80/x", "host:8080/x"]) {
    call("resolveHttpUrl", { rawUrl: raw, tlsOverride });
    call("resolveHttpUrl", { rawUrl: raw, override: "other:1234", tlsOverride });
  }
}

// applyAuth
const AUTHS = [
  UNDEFINED,
  { type: "bearer", credentials: { token: "{{jwt_token}}" } },
  { type: "bearer", credentials: [{ key: "token", value: "{{jwt_token}}" }] },
  { type: "basic", credentials: { username: "{{user}}", password: "{{pass}}" } },
  { type: "apikey", credentials: { key: "api_key", value: "{{jwt_token}}", in: "query" } },
  { type: "apikey", credentials: { key: "X-Api-Key", value: "{{jwt_token}}" } },
  { type: "apikey", credentials: { key: "{{key_name}}", value: "{{sig}}", in: "header" } },
  { type: "apikey", credentials: { key: "q", value: "{{sig}}", in: "query" } },
  { type: "noauth" },
  { type: " Bearer ", credentials: { token: "t" } },
  { type: "bearer", credentials: { token: "{{missing}}" } },
  { type: "oauth2", credentials: { token: "t" } },
  { type: "bearer" },
];
const AUTH_HEADERS = [
  [],
  [{ key: "authorization", value: "Bearer mine" }],
  [
    { key: "X-Trace", value: "keep" },
    { key: "authorization", value: "Bearer one" },
    { key: "Authorization", value: "Bearer two" },
  ],
  [{ key: "Authorization", value: "Bearer parked", disabled: true }],
  [{ key: "X-Api-Key", value: "stale" }],
  [{ key: "x-key", value: "stale" }],
];
const AUTH_URLS = ["http://host/x", "http://host/x?api_key=stale", "http://host/x?q=1&q=2&b=%20"];
for (const auth of AUTHS) {
  for (const headers of AUTH_HEADERS) {
    for (const url of AUTH_URLS) call("applyAuth", { auth, headers: structuredClone(headers), url, store: STORE });
  }
  call("applyAuth", { auth, headers: [], url: "http://host/x", store: EMPTY });
}

// readRequestBody, serializeUrlencoded, renderBody
const BODIES = [
  UNDEFINED,
  { type: "json", content: '{"a":"{{jwt_token}}"}' },
  { type: " JSON ", content: "" },
  { type: "urlencoded", content: { a: "1", sig: "{{sig}}" } },
  { type: "urlencoded", urlencoded: [{ key: "a", value: "1" }, { key: "off", value: "x", disabled: true }] },
  { type: "urlencoded", urlencoded: { a: "1" }, content: "ignored" },
  { type: "urlencoded", content: "a=1&b=2" },
  { type: "urlencoded", content: [{ key: "x", value: "{{missing}}" }] },
  { type: "urlencoded", content: 5 },
  { type: "json", content: { a: 1 } },
  { content: { a: 1 } },
  { content: "plain" },
  { type: "xml" },
  {},
  { type: "text", content: "{{missing}}" },
  { type: "text", content: "{{nested}} and {{empty}}" },
];
for (const body of BODIES) {
  call("readRequestBody", { url: "http://host/x", ...(body === UNDEFINED ? {} : { body }) });
}
const ENTRY_LISTS = [
  [],
  [{ key: "a", value: "1" }],
  [
    { key: "space key", value: "a b" },
    { key: "amp&eq=", value: "x&y=z" },
    { key: "unicode", value: "café €" },
    { key: "*-._~", value: "!'()+" },
    { key: "nl", value: "line\r\nbreak" },
  ],
  [
    { key: "a", value: "1" },
    { key: "a", value: "2", disabled: true },
  ],
];
for (const entries of ENTRY_LISTS) call("serializeUrlencoded", entries);
const REQUEST_BODIES = [
  { mode: "", raw: "", urlencoded: UNDEFINED },
  { mode: "json", raw: '{"t":"{{jwt_token}}"}', urlencoded: UNDEFINED },
  { mode: "text", raw: "{{missing}}", urlencoded: UNDEFINED },
  { mode: "text", raw: "{{nested}}", urlencoded: UNDEFINED },
  { mode: "urlencoded", raw: "", urlencoded: [] },
  { mode: "urlencoded", raw: "", urlencoded: [{ key: "off", value: "x", disabled: true }] },
  { mode: "urlencoded", raw: "", urlencoded: [{ key: "sig", value: "{{sig}}" }, { key: "u", value: "{{user}}" }] },
  { mode: "urlencoded", raw: "", urlencoded: [{ key: "m", value: "{{missing}}" }] },
];
for (const body of REQUEST_BODIES) {
  call("renderBody", body, STORE);
  call("renderBody", body, EMPTY);
}

// isEventStream
for (const type of [
  UNDEFINED,
  "",
  "text/event-stream",
  "Text/Event-Stream; charset=utf-8",
  "  text/event-stream  ;x",
  "text/event-streams",
  "application/json",
  "text/event-stream\u00a0",
]) {
  call("isEventStream", type);
}

// CookieJar: absolute dates only, so a recording does not depend on when it ran
const ROOT = "http://example.com/";
instance("CookieJar", [
  ["storeFrom", ROOT, ["sid=abc; Path=/; HttpOnly", "theme=dark"]],
  ["headerFor", ROOT],
  ["get", "sid"],
  ["has", "theme"],
  ["has", "missing"],
  ["toObject"],
  ["all"],
]);
instance("CookieJar", [
  ["storeFrom", "http://example.com/api/v1/login", ["a=root; Path=/", "a=api; Path=/api", "b=dir"]],
  ["headerFor", "http://example.com/api/v1/x"],
  ["headerFor", "http://example.com/apiary"],
  ["headerFor", "http://example.com/"],
  ["get", "a"],
  ["toObject"],
  ["all"],
]);
instance("CookieJar", [
  ["storeFrom", "http://sub.example.com/", ["d=1; Domain=.Example.COM", "h=2", "x=3; Domain=other.com"]],
  ["headerFor", "http://example.com/"],
  ["headerFor", "http://deep.sub.example.com/"],
  ["headerFor", "http://sub.example.com/"],
  ["headerFor", "http://notexample.com/"],
  ["all"],
]);
instance("CookieJar", [
  ["storeFrom", ROOT, ["gone=1", "kept=1", "old=1; Expires=Wed, 21 Oct 2015 07:28:00 GMT"]],
  ["storeFrom", ROOT, ["gone=; Max-Age=0", "kept=2; Expires=Fri, 01 Jan 2100 00:00:00 GMT"]],
  ["storeFrom", ROOT, ["neg=1; Max-Age=-5", "bad=1; Max-Age=abc", "stamp=1; Expires=Sunday, 06-Nov-94 08:49:37 GMT"]],
  ["get", "gone"],
  ["get", "old"],
  ["get", "neg"],
  ["toObject"],
  ["all"],
]);
instance("CookieJar", [
  ["storeFrom", "https://example.com/a/b", ["s=1; Secure; SameSite=Strict", " spaced = v ; path = /a ", "=noname", "novalue", "q=\"quoted\"", "e=a=b=c"]],
  ["storeFrom", "https://example.com/", ["", ";", "p=1; Path=relative", "p2=1; Path=", "s=2; secure; httponly"]],
  ["headerFor", "https://example.com/a/b/c"],
  ["headerFor", "https://example.com/a"],
  ["toObject"],
  ["all"],
]);
instance("CookieJar", [
  ["storeFrom", "http://127.0.0.1:8080/", ["ip=1", "ipd=1; Domain=127.0.0.1"]],
  ["storeFrom", "http://localhost/", ["l=1; Domain=localhost"]],
  ["headerFor", "http://127.0.0.1:9090/"],
  ["headerFor", "http://localhost:3000/x"],
  ["get", "ip"],
  ["all"],
]);
instance("CookieJar", [["get", "x"], ["has", "x"], ["toObject"], ["all"], ["headerFor", ROOT]]);

// SseParser
const AT = 1_700_000_000_000;
const LATER = AT + 5;
const bytes = (text) => ({ $buffer: [...Buffer.from(text, "utf8")] });
const raw = (list) => ({ $buffer: list });
const STREAMS = [
  ["data: hello\n\n"],
  ["data: one\ndata: two\ndata: three\n\n"],
  ["event: delta\ndata: a\n\ndata: b\n\n"],
  ["id: 7\ndata: a\n\ndata: b\n\n"],
  ["id: bad\u0000id\ndata: a\n\n"],
  [": ping\n\n: ping\n\n"],
  ["retry: 3000\ndata: a\n\n"],
  ["data\n\n"],
  ["data:no-space\ndata:  two spaces\n\n"],
  ["data: a\r\n\r\ndata: b\r\rdata: c\n\n"],
  ["data: sp", "lit\n", "\n"],
  ["data: a\r", "\n\r", "\n"],
  ["\ufeffdata: bom\n\n"],
  ["data: unterminated"],
  ["data: block\n"],
  ["event: only\n\n"],
  ["id:\ndata: x\n\n"],
  ["data: x\nid: 9\n\n", "data: y\n\n"],
  ["", "data: z\n\n", ""],
  ["unknown: field\ndata: k\n\n"],
  ["event: e1\n", "event: e2\ndata: last wins\n\n"],
];
for (const chunks of STREAMS) {
  instance("SseParser", [...chunks.map((chunk, index) => ["push", bytes(chunk), AT + index]), ["end", LATER]]);
}
const euro = [...Buffer.from("data: €uro\n\n", "utf8")];
instance("SseParser", [["push", raw(euro.slice(0, 7)), AT], ["push", raw(euro.slice(7)), AT + 1], ["end", LATER]]);
instance("SseParser", [["push", raw(euro.slice(0, 8)), AT], ["push", raw(euro.slice(8)), AT + 1], ["end", LATER]]);
instance("SseParser", [["push", raw([0x64, 0x61, 0x74, 0x61, 0x3a, 0xff, 0xc3, 0x0a, 0x0a]), AT], ["end", LATER]]);
instance("SseParser", [["push", raw([0x64, 0x61, 0x74, 0x61, 0x3a, 0xe2, 0x82]), AT], ["end", LATER]]);
instance("SseParser", [["push", raw([0xef, 0xbb]), AT], ["push", raw([0xbf, 0x64, 0x61, 0x74, 0x61, 0x0a, 0x0a]), AT], ["end", LATER]]);
instance("SseParser", [["end", LATER]]);

writeFileSync(join(HERE, "inputs.jsonl"), `${lines.join("\n")}\n`);
console.log(`${lines.length} cases`);
