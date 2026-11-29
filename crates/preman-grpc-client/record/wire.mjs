// Records what grpc-js puts on the wire and what `invokeUnary` settles with, one scripted HTTP/2
// server reply at a time. `tests/wire.rs` replays every reply from an h2 server and asserts the
// Rust client sent the same request and settled the same way.
//
//   PREMAN_NATIVE=off node --import ./rust/ts-source.mjs crates/preman-grpc-client/record/wire.mjs
//
// Volatile parts are normalized on both sides: the server port, the `grpc-timeout` amount and the
// deadline text after "Deadline exceeded after" (grpc-js appends resolver details there).
import { readFileSync, writeFileSync } from "node:fs";
import http2 from "node:http2";
import net from "node:net";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import zlib from "node:zlib";
import { invokeUnary } from "@preman/core/grpc/invoke.js";
import { resolveMethod } from "@preman/core/grpc/schema.js";
import { emptyTlsCerts } from "@preman/core/tls/certs.js";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO = join(HERE, "../../..");
const WS = join(REPO, "test/fixtures/ws");
const SSL = join(REPO, "test/fixtures/ssl");
const OUT = join(HERE, "../tests/fixtures/wire.json");
const DATE = "Sat, 28 Nov 2026 00:00:00 GMT";
const PROTO = "src/main/proto/echo/echo.proto";

const method = resolveMethod({
  requestFilePath: join(WS, "postman/collections/payment/Echo.request.yaml"),
  schemaLocation: join(WS, PROTO),
  methodDescriptor: undefined,
  methodPath: "test.echo.EchoService/Echo",
  includeDirsFor: () => [join(WS, "src/main/proto")],
}).definition;

const reply = (fields) => method.responseSerialize(fields).toString("hex");
const frame = (hex, flag = 0) => {
  const body = Buffer.from(hex, "hex");
  const head = Buffer.alloc(5);
  head[0] = flag;
  head.writeUInt32BE(body.length, 1);
  return Buffer.concat([head, body]).toString("hex");
};
const OK_REPLY = reply({ return_code: "OK", message: "pong", echoed: "hi", amount: "42", trans_id: "t-1" });
const headers = (extra = {}) => ({ ":status": 200, "content-type": "application/grpc", date: DATE, ...extra });
const ok = (extra = {}) => ({ "grpc-status": "0", ...extra });

const SCENARIOS = [
  {
    name: "ok with metadata and trailers",
    message: { text: "hi", amount: "42", trans_id: "t-1", mode: "SUCCEED" },
    metadata: [
      { key: "X-One", value: "1" },
      { key: "x-one", value: "2" },
      { key: "authorization", value: "Bearer abc" },
      { key: "", value: "skipped" },
    ],
    respond: {
      headers: headers({ "x-handled-by": "test-server", "grpc-accept-encoding": "identity" }),
      data: [frame(OK_REPLY)],
      trailers: ok({ "x-trailer": "t", "x-bin-bin": "aGk=" }),
    },
  },
  {
    name: "business failure is still OK",
    message: { text: "x", mode: "BUSINESS_FAIL" },
    respond: { headers: headers(), data: [frame(reply({ return_code: "INVALID_ARGUMENT" }))], trailers: ok() },
  },
  {
    name: "handler exploded",
    message: { text: "x", mode: "TRANSPORT_FAIL" },
    respond: {
      headers: headers(),
      data: [],
      trailers: { "grpc-status": "13", "grpc-message": "handler exploded", "x-handled-by": "test-server" },
    },
  },
  {
    name: "trailers-only with an encoded message",
    message: {},
    respond: { headers: headers({ "grpc-status": "5", "grpc-message": "no%20such%20thing%3A%20%E2%9C%93" }), trailersOnly: true },
  },
  {
    name: "trailers-only with a malformed escape",
    message: {},
    respond: { headers: headers({ "grpc-status": "3", "grpc-message": "100%zz bad" }), trailersOnly: true },
  },
  {
    name: "trailers-only without grpc-status",
    message: {},
    respond: { headers: headers({ "x-why": "none" }), trailersOnly: true },
  },
  {
    name: "http 404 trailers-only",
    message: {},
    respond: { headers: headers({ ":status": 404 }), trailersOnly: true },
  },
  {
    name: "http 503 with a body and no status",
    message: {},
    respond: { headers: headers({ ":status": 503, "content-type": "text/plain" }), data: [], end: true },
  },
  {
    name: "ok without a message",
    message: {},
    respond: { headers: headers(), data: [], trailers: ok({ "x-trailer": "empty" }) },
  },
  {
    name: "two messages",
    message: {},
    timeoutMs: 400,
    respond: { headers: headers(), data: [frame(OK_REPLY), frame(OK_REPLY)], trailers: ok() },
  },
  {
    name: "message split across frames",
    message: {},
    respond: {
      headers: headers(),
      data: [frame(OK_REPLY).slice(0, 6), frame(OK_REPLY).slice(6, 20), frame(OK_REPLY).slice(20)],
      trailers: ok(),
    },
  },
  {
    name: "undecodable reply",
    message: {},
    respond: { headers: headers({ "x-meta": "kept" }), data: [frame("7f")], trailers: ok() },
  },
  {
    name: "binary and duplicate metadata",
    message: {},
    respond: {
      headers: headers({
        "x-custom-bin": "aGk=, aGVsbG8=",
        "grpc-thing-bin": "aGk=",
        "x-dup": ["a", "b"],
        "set-cookie": ["c=1", "d=2"],
      }),
      data: [frame(OK_REPLY)],
      trailers: ok({ "x-dup-trailer": ["1", "2"] }),
    },
  },
  {
    name: "ended without status",
    message: {},
    respond: { headers: headers(), data: [frame(OK_REPLY)], end: true },
  },
  { name: "reset internal error", message: {}, respond: { rst: 2 } },
  { name: "reset refused stream", message: {}, respond: { rst: 7 } },
  { name: "reset cancel", message: {}, respond: { rst: 8 } },
  { name: "reset enhance your calm", message: {}, respond: { rst: 11 } },
  { name: "reset inadequate security", message: {}, respond: { rst: 12 } },
  { name: "reset other code", message: {}, respond: { rst: 6 } },
  { name: "reset no error", message: {}, respond: { rst: 0 } },
  {
    name: "gzip message",
    message: {},
    respond: {
      headers: headers({ "grpc-encoding": "gzip" }),
      data: [frame(zlib.gzipSync(Buffer.from(OK_REPLY, "hex")).toString("hex"), 1)],
      trailers: ok(),
    },
  },
  {
    name: "deflate message",
    message: {},
    respond: {
      headers: headers({ "grpc-encoding": "deflate" }),
      data: [frame(zlib.deflateSync(Buffer.from(OK_REPLY, "hex")).toString("hex"), 1)],
      trailers: ok(),
    },
  },
  {
    name: "corrupt gzip message",
    message: {},
    respond: { headers: headers({ "grpc-encoding": "gzip" }), data: [frame("00010203", 1)], trailers: ok() },
  },
  {
    name: "compressed flag on identity",
    message: {},
    respond: { headers: headers(), data: [frame(OK_REPLY, 1)], trailers: ok() },
  },
  {
    name: "message over the limit",
    message: {},
    respond: { headers: headers(), data: ["0001000000"], trailers: ok() },
  },
  { name: "illegal metadata key", message: {}, metadata: [{ key: "bad key", value: "x" }], respond: "none" },
  { name: "binary metadata as text", message: {}, metadata: [{ key: "x-bin", value: "x" }], respond: "none" },
  { name: "illegal metadata value", message: {}, metadata: [{ key: "x-a", value: "caf\u00e9" }], respond: "none" },
  { name: "array message", message: [], respond: "none" },
  { name: "unserializable field", message: { amount: "1-2" }, respond: "none" },
  { name: "deadline", message: { text: "slow" }, timeoutMs: 300, respond: "none" },
  { name: "cancelled", message: { text: "slow" }, abortOnRequest: true, respond: "none" },
  { name: "already aborted", message: {}, abortAfterMs: 0, respond: "none" },
  { name: "connection refused", message: {}, respond: "refused" },
  {
    name: "tls with the CA",
    message: {},
    tls: { server: "server", ca: true },
    respond: { headers: headers(), data: [frame(OK_REPLY)], trailers: ok() },
  },
  {
    name: "tls insecure",
    message: {},
    tls: { server: "server", insecure: true },
    respond: { headers: headers(), data: [frame(OK_REPLY)], trailers: ok() },
  },
  { name: "tls untrusted", message: {}, tls: { server: "server" }, respond: "none" },
  { name: "tls wrong host", message: {}, tls: { server: "wrong-host", ca: true }, respond: "none" },
];

const pem = (name) => readFileSync(join(SSL, name));

function certsFor(tls) {
  const certs = emptyTlsCerts();
  if (tls?.ca) certs.extraCaCerts = pem("ca.crt");
  if (tls?.insecure) certs.insecure = true;
  return certs;
}

function respond(stream, script) {
  if (script.rst !== undefined && script.headers === undefined) {
    stream.close(script.rst);
    return;
  }
  if (script.trailersOnly) {
    stream.respond(script.headers, { endStream: true });
    return;
  }
  stream.respond(script.headers, { waitForTrailers: script.trailers !== undefined });
  if (script.trailers !== undefined) stream.on("wantTrailers", () => stream.sendTrailers(script.trailers));
  const chunks = script.data ?? [];
  const writeAll = (i) => {
    if (i === chunks.length) {
      if (script.rst !== undefined) stream.close(script.rst);
      else stream.end();
      return;
    }
    stream.write(Buffer.from(chunks[i], "hex"), () => setTimeout(() => writeAll(i + 1), 5));
  };
  writeAll(0);
}

function startServer(scenario, onRequest) {
  const seen = [];
  const handler = (stream, requestHeaders, _flags, rawHeaders) => {
    const pairs = [];
    for (let i = 0; i < rawHeaders.length; i += 2) pairs.push([rawHeaders[i], rawHeaders[i + 1]]);
    const body = [];
    const record = { headers: pairs, body: "" };
    seen.push(record);
    stream.on("data", (chunk) => body.push(chunk));
    stream.on("error", () => {});
    stream.on("end", () => {
      record.body = Buffer.concat(body).toString("hex");
      onRequest();
      if (scenario.respond !== "none") respond(stream, scenario.respond);
    });
  };
  const server = scenario.tls
    ? http2.createSecureServer({
        key: pem(`${scenario.tls.server}.key`),
        cert: pem(`${scenario.tls.server}.crt`),
        ALPNProtocols: ["h2"],
      })
    : http2.createServer();
  const sessions = new Set();
  server.on("session", (session) => {
    sessions.add(session);
    session.on("close", () => sessions.delete(session));
  });
  server.on("stream", handler);
  return new Promise((ready) => {
    server.listen(0, "127.0.0.1", () => {
      const stop = () =>
        new Promise((done) => {
          for (const session of sessions) session.destroy();
          server.close(() => done());
        });
      ready({ port: server.address().port, seen, stop });
    });
  });
}

function freePort() {
  return new Promise((ready) => {
    const probe = net.createServer();
    probe.listen(0, "127.0.0.1", () => {
      const { port } = probe.address();
      probe.close(() => ready(port));
    });
  });
}

function normalize(text, port) {
  return text
    .replaceAll(`:${port}`, ":{port}")
    .replace(/Deadline exceeded after [^"\n]*/, "Deadline exceeded after {elapsed}");
}

async function run(scenario) {
  const refused = scenario.respond === "refused";
  const controller = new AbortController();
  const onRequest = () => {
    if (scenario.abortOnRequest) controller.abort();
  };
  const server = refused ? undefined : await startServer(scenario, onRequest);
  const port = server?.port ?? (await freePort());
  const host = scenario.tls ? "localhost" : "127.0.0.1";
  if (scenario.abortAfterMs === 0) controller.abort();
  else if (scenario.abortAfterMs !== undefined) setTimeout(() => controller.abort(), scenario.abortAfterMs);
  let result;
  try {
    const settled = await invokeUnary({
      target: { authority: `${host}:${port}`, tls: scenario.tls !== undefined, source: "--url" },
      method,
      message: scenario.message,
      metadata: scenario.metadata,
      timeoutMs: scenario.timeoutMs ?? 5000,
      tlsCerts: certsFor(scenario.tls),
      signal: scenario.abortAfterMs === undefined && !scenario.abortOnRequest ? undefined : controller.signal,
    });
    const { durationMs: _durationMs, ...rest } = settled;
    result = JSON.parse(normalize(JSON.stringify(rest), port));
  } catch (error) {
    result = { rejected: error instanceof Error ? error.message : String(error) };
  }
  // Give a request that settled early (deadline, cancel) time to finish reaching the server.
  await new Promise((done) => setTimeout(done, 50));
  const requests = (server?.seen ?? []).map((request) => ({
    headers: request.headers.map(([key, value]) => [key, normalize(value, port)]),
    body: request.body,
  }));
  await server?.stop();
  return { ...scenario, requests, result };
}

const cases = [];
for (const scenario of SCENARIOS) {
  cases.push(await run(scenario));
}
writeFileSync(OUT, `${JSON.stringify({ proto: PROTO, cases }, null, 2)}\n`);
console.log(`wrote ${cases.length} cases to ${OUT}`);
process.exit(0);
