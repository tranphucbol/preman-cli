// Records what the TypeScript `invokeHttp` puts on the wire and what it makes of the bytes a
// server sends back, as `tests/fixtures/wire.json`. `tests/wire.rs` replays every case against
// the Rust transport with the same scripted server and asserts the same bytes and results.
//
//   node --import ./rust/ts-source.mjs crates/preman-http/record/wire.mjs
//
// A case is one exchange: the request to make, and for each connection the server accepts, the
// raw response it writes (`{port}` is the server's port). `hold` keeps the socket open after it,
// `end` closes it after writing. Every request byte the server read is recorded, as latin1 text.
import { writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { brotliCompressSync, deflateRawSync, deflateSync, gzipSync } from "node:zlib";
import { invokeHttp } from "@preman/core/http/invoke.js";
import { CookieJar } from "@preman/core/http/cookies.js";
import { emptyTlsCerts } from "@preman/core/tls/certs.js";

const OUT = new URL("../tests/fixtures/wire.json", import.meta.url);
const b64 = (data) => Buffer.from(data).toString("base64");
const ok = (body = "ok", extra = "") =>
  `HTTP/1.1 200 OK\r\nContent-Length: ${Buffer.byteLength(body)}\r\n${extra}\r\n${body}`;
const raw = (head, body) => Buffer.concat([Buffer.from(head, "latin1"), Buffer.from(body)]);
const encoded = (encoding, body, contentType = "text/plain") =>
  raw(
    `HTTP/1.1 200 OK\r\nContent-Type: ${contentType}\r\nContent-Encoding: ${encoding}\r\nContent-Length: ${body.length}\r\n\r\n`,
    body,
  );

const CASES = [
  { name: "get with query and authored casing", request: { path: "/path?q=1&b=%20x#frag", headers: [{ key: "X-Custom", value: "a" }, { key: "accept", value: "*/*" }] }, responses: [ok()] },
  { name: "post with utf8 body", request: { method: "POST", path: "/p", headers: [{ key: "Content-Type", value: "text/plain" }], body: "héllo ✓" }, responses: [ok()] },
  { name: "post without body", request: { method: "POST", path: "/p" }, responses: [ok()] },
  { name: "put without body", request: { method: "PUT", path: "/p" }, responses: [ok()] },
  { name: "delete without body", request: { method: "DELETE", path: "/p" }, responses: [ok()] },
  { name: "get with body", request: { method: "GET", path: "/p", body: "{}" }, responses: [ok()] },
  { name: "binary body", request: { method: "POST", path: "/b", body: { $base64: b64([0, 1, 255, 254]) } }, responses: [ok()] },
  { name: "duplicate headers", request: { path: "/d", headers: [{ key: "X-A", value: "1" }, { key: "x-a", value: "2" }, { key: "Cookie", value: "a=1" }, { key: "cookie", value: "b=2" }, { key: "X-Off", value: "z", disabled: true }] }, responses: [ok()] },
  { name: "authored host and connection", request: { path: "/h", headers: [{ key: "host", value: "example.test" }, { key: "Connection", value: "close" }] }, responses: [ok()] },
  { name: "authored content-length", request: { method: "POST", path: "/cl", headers: [{ key: "content-length", value: "2" }], body: "hi" }, responses: [ok()] },
  { name: "latin1 header value", request: { path: "/l", headers: [{ key: "X-Name", value: "café" }] }, responses: [ok()] },
  { name: "integer-like header keys", request: { path: "/i", headers: [{ key: "X-Z", value: "z" }, { key: "10", value: "ten" }, { key: "2", value: "two" }] }, responses: [ok()] },
  { name: "jar cookie", request: { path: "/j", jar: ["sid=abc; Path=/"] }, responses: [ok()] },
  { name: "authored cookie beats jar", request: { path: "/j", jar: ["sid=abc; Path=/"], headers: [{ key: "cookie", value: "mine=1" }] }, responses: [ok()] },
  { name: "invalid header value", request: { path: "/x", headers: [{ key: "X-Bad", value: "a\nb" }] }, responses: [] },
  { name: "invalid header name", request: { path: "/x", headers: [{ key: "X Bad", value: "a" }] }, responses: [] },
  { name: "header value beyond latin1", request: { path: "/x", headers: [{ key: "X-Bad", value: "✓" }] }, responses: [] },
  {
    name: "response header rules",
    request: { path: "/r" },
    responses: [
      raw(
        "HTTP/1.1 201 Totally Fine\r\nSet-Cookie: a=1\r\nX-A: one\r\nContent-Type: text/plain\r\nset-cookie: b=2\r\nx-a: two\r\nContent-Type: text/html\r\nX-Latin: caf\xe9\r\nX-Space: padded   \r\nCookie: c=1\r\nCookie: d=2\r\nServer: s1\r\nServer: s2\r\nContent-Length: 2\r\n\r\n",
        "hi",
      ),
    ],
  },
  { name: "chunked body", request: { path: "/c" }, responses: ["HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n"] },
  { name: "close-delimited body", request: { path: "/e" }, responses: [{ data: "HTTP/1.1 200 OK\r\n\r\nuntil the end", end: true }] },
  { name: "truncated content-length", request: { path: "/t" }, responses: [{ data: "HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nhalf", end: true }] },
  { name: "truncated chunked", request: { path: "/t" }, responses: [{ data: "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhel", end: true }] },
  { name: "no response", request: { path: "/n" }, responses: [{ data: "", end: true }] },
  { name: "informational then final", request: { path: "/i" }, responses: ["HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 103 Early Hints\r\nLink: </x>\r\n\r\n" + ok("final")] },
  { name: "head with length", request: { method: "HEAD", path: "/h" }, responses: ["HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n"] },
  { name: "no content", request: { path: "/n" }, responses: ["HTTP/1.1 204 No Content\r\n\r\n"] },
  { name: "not modified", request: { path: "/n" }, responses: ["HTTP/1.1 304 Not Modified\r\nContent-Length: 10\r\n\r\n"] },
  { name: "server error", request: { path: "/s" }, responses: ["HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\n\r\ndown"] },
  { name: "empty reason", request: { path: "/s" }, responses: ["HTTP/1.1 299 \r\nContent-Length: 0\r\n\r\n"] },
  { name: "gzip", request: { path: "/z" }, responses: [encoded("gzip", gzipSync("zipped ✓"))] },
  { name: "gzip two members", request: { path: "/z" }, responses: [encoded("x-gzip", Buffer.concat([gzipSync("one "), gzipSync("two")]))] },
  { name: "deflate", request: { path: "/z" }, responses: [encoded("deflate", deflateSync("deflated"))] },
  { name: "raw deflate", request: { path: "/z" }, responses: [encoded("Deflate ", deflateRawSync("raw deflated"))] },
  { name: "brotli", request: { path: "/z" }, responses: [encoded("br", brotliCompressSync("brotli"))] },
  { name: "identity", request: { path: "/z" }, responses: [encoded("identity", Buffer.from("plain"))] },
  { name: "unknown encoding", request: { path: "/z" }, responses: [encoded("zstd", Buffer.from("as is"))] },
  { name: "head with gzip", request: { method: "HEAD", path: "/z" }, responses: ["HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: 20\r\n\r\n"] },
  { name: "charset latin1", request: { path: "/cs" }, responses: [encoded("identity", Buffer.from([0x63, 0x61, 0x66, 0xe9, 0x80]), "text/plain; charset=ISO-8859-1")] },
  { name: "charset binary", request: { path: "/cs" }, responses: [encoded("identity", Buffer.from([0x63, 0xe9, 0x9f]), "text/plain; charset=binary")] },
  { name: "charset utf16le", request: { path: "/cs" }, responses: [encoded("identity", Buffer.from("hé✓\u{1F600}x", "utf16le").subarray(0, 13), 'text/plain; charset="utf-16le"')] },
  { name: "charset ucs2", request: { path: "/cs" }, responses: [encoded("identity", Buffer.from("ab", "utf16le"), "text/plain;charset = ucs2")] },
  { name: "charset ascii", request: { path: "/cs" }, responses: [encoded("identity", Buffer.from([0x61, 0xe9, 0xff, 0x80]), "text/plain; charset=ascii")] },
  { name: "charset base64", request: { path: "/cs" }, responses: [encoded("identity", Buffer.from([0xfb, 0xff, 0x01]), "text/plain; charset=base64")] },
  { name: "charset base64url", request: { path: "/cs" }, responses: [encoded("identity", Buffer.from([0xfb, 0xff, 0x01, 0x02]), "text/plain; charset=base64url")] },
  { name: "charset hex", request: { path: "/cs" }, responses: [encoded("identity", Buffer.from([0x00, 0xab, 0x10]), "text/plain; charset=HEX")] },
  { name: "charset unknown", request: { path: "/cs" }, responses: [encoded("identity", Buffer.from("ok ✓"), "text/plain; charset=windows-1252")] },
  { name: "charset UTF-8", request: { path: "/cs" }, responses: [encoded("identity", Buffer.from([0x6f, 0xff, 0xe2, 0x9c, 0x61, 0xf0, 0x9f, 0x98]), "text/plain; charset=UTF-8")] },
  {
    name: "redirect post 302",
    request: { method: "POST", path: "/start", headers: [{ key: "Content-Type", value: "text/plain" }, { key: "Authorization", value: "Bearer t" }], body: "payload" },
    responses: ["HTTP/1.1 302 Found\r\nLocation: /next?x=1\r\nSet-Cookie: s=1; Path=/\r\nContent-Length: 0\r\n\r\n", ok("landed")],
  },
  {
    name: "redirect 307 keeps body",
    request: { method: "PUT", path: "/start", body: "payload" },
    responses: ["HTTP/1.1 307 Temporary Redirect\r\nLocation: http://127.0.0.1:{port}/again\r\nContent-Length: 0\r\n\r\n", ok()],
  },
  {
    name: "redirect 303 head",
    request: { method: "HEAD", path: "/start" },
    responses: ["HTTP/1.1 303 See Other\r\nLocation: /other\r\nContent-Length: 0\r\n\r\n", "HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\n"],
  },
  {
    name: "redirect cross origin strips credentials",
    request: { path: "/start", headers: [{ key: "Authorization", value: "Bearer t" }, { key: "Cookie", value: "a=1" }, { key: "X-Keep", value: "k" }] },
    responses: ["HTTP/1.1 301 Moved Permanently\r\nLocation: http://localhost:{port}/moved\r\nContent-Length: 0\r\n\r\n", ok()],
  },
  {
    name: "redirect limit",
    request: { path: "/loop", maxRedirects: 1 },
    responses: ["HTTP/1.1 302 Found\r\nLocation: /loop2\r\nContent-Length: 0\r\n\r\n", "HTTP/1.1 302 Found\r\nLocation: /loop3\r\nContent-Length: 4\r\n\r\nmore"],
  },
  { name: "redirect without location", request: { path: "/r" }, responses: ["HTTP/1.1 302 Found\r\nContent-Length: 4\r\n\r\nhere"] },
  { name: "timeout", request: { path: "/slow", timeoutMs: 150 }, responses: [{ data: "", hold: true }] },
  { name: "timeout mid body", request: { path: "/slow", timeoutMs: 150 }, responses: [{ data: "HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nhal", hold: true }] },
  { name: "garbage response", request: { path: "/g" }, responses: [{ data: "HELLO\r\n\r\n", end: true }] },
];

function listen() {
  return new Promise((resolve) => {
    const server = createServer();
    server.listen(0, "127.0.0.1", () => resolve(server));
  });
}

function headComplete(buffer) {
  const end = buffer.indexOf("\r\n\r\n");
  if (end < 0) return false;
  const head = buffer.subarray(0, end).toString("latin1");
  const length = /\r\ncontent-length:\s*(\d+)/i.exec(head);
  return buffer.length >= end + 4 + (length === null ? 0 : Number(length[1]));
}

async function runCase(spec) {
  const server = await listen();
  const port = server.address().port;
  const received = [];
  let next = 0;
  server.on("connection", (socket) => {
    const reply = spec.responses[next++] ?? { data: "", end: true };
    let buffer = Buffer.alloc(0);
    let answered = false;
    socket.on("error", () => {});
    socket.on("data", (chunk) => {
      buffer = Buffer.concat([buffer, chunk]);
      if (answered || !headComplete(buffer)) return;
      answered = true;
      received.push(buffer.toString("latin1"));
      const scripted = typeof reply === "string" || Buffer.isBuffer(reply) ? { data: reply } : reply;
      const data = Buffer.isBuffer(scripted.data)
        ? scripted.data
        : Buffer.from(scripted.data.replaceAll("{port}", String(port)), "latin1");
      if (scripted.hold) {
        socket.write(data);
        return;
      }
      socket.end(data);
    });
  });
  const request = spec.request;
  const jar = new CookieJar();
  if (request.jar !== undefined) jar.storeFrom(new URL(`http://127.0.0.1:${port}/`), request.jar);
  const body = request.body?.$base64 === undefined ? request.body : Buffer.from(request.body.$base64, "base64");
  const result = await invokeHttp({
    url: new URL(`http://127.0.0.1:${port}${request.path}`),
    method: request.method ?? "GET",
    headers: request.headers ?? [],
    body,
    timeoutMs: request.timeoutMs ?? 5000,
    jar,
    maxRedirects: request.maxRedirects,
    tlsCerts: emptyTlsCerts(),
  });
  server.close();
  for (const socket of server.connections ?? []) socket.destroy();
  const { durationMs, ...rest } = result;
  const text = JSON.stringify({ result: rest, received, jar: jar.toObject() }).replaceAll(String(port), "{port}");
  return {
    ...spec,
    responses: spec.responses.map((reply) => {
      const scripted = typeof reply === "string" || Buffer.isBuffer(reply) ? { data: reply } : reply;
      const data = Buffer.isBuffer(scripted.data) ? scripted.data : Buffer.from(scripted.data, "latin1");
      return { data: data.toString("base64"), end: scripted.end === true, hold: scripted.hold === true };
    }),
    ...JSON.parse(text),
  };
}

async function refused() {
  const server = await listen();
  const port = server.address().port;
  await new Promise((resolve) => server.close(resolve));
  const result = await invokeHttp({
    url: new URL(`http://127.0.0.1:${port}/`),
    method: "GET",
    headers: [],
    timeoutMs: 2000,
    tlsCerts: emptyTlsCerts(),
  });
  const { durationMs, ...rest } = result;
  return { name: "connection refused", refused: true, request: { path: "/" }, responses: [], ...JSON.parse(JSON.stringify({ result: rest, received: [] }).replaceAll(String(port), "{port}")) };
}

const recorded = [];
for (const spec of CASES) recorded.push(await runCase(spec));
recorded.push(await refused());
writeFileSync(OUT, JSON.stringify(recorded, null, 1) + "\n");
console.log(`recorded ${recorded.length} cases -> ${OUT.pathname}`);
// The keep-alive agent holds idle sockets; nothing else is left to wait for.
process.exit(0);
