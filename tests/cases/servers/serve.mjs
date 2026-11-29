// The fixture servers every recorded `preman run` talks to, on the fixed ports in `ports.mjs`.
//
// Deterministic: the answers depend only on the request. Every request that reaches a server is
// logged; `ensure.mjs` (the recording's `--db-reset`) clears the log before each case and
// `dump.mjs` (its `--db-dump`) prints it after, so a case records the bytes that reached the
// wire next to what preman printed. The handlers mirror `test/e2e.test.ts`, `test/helpers.ts`
// and `test/tls-e2e.test.ts`, with the certificates from `tests/fixtures/ssl/`.
//
// Started on demand by `ensure.mjs`, detached, and exits after IDLE_EXIT_MS without a reset or a
// dump, or when `ensure.mjs` asks for a different version of this file.
import * as grpc from "@grpc/grpc-js";
import * as protoLoader from "@grpc/proto-loader";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { createServer as createHttpServer } from "node:http";
import { createServer as createHttpsServer } from "node:https";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { brotliCompressSync, deflateSync, gzipSync } from "node:zlib";
import { PORTS } from "./ports.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "../../..");
const SSL = join(repo, "tests/fixtures/ssl");
const PROTO_ROOT = join(repo, "tests/fixtures/ws/src/main/proto");
export const VERSION = createHash("sha256")
  .update(readFileSync(fileURLToPath(import.meta.url)))
  .update(readFileSync(join(here, "ports.mjs")))
  .digest("hex")
  .slice(0, 16);
const IDLE_EXIT_MS = 15 * 60 * 1000;
const HANG_MS = 5_000;
const pem = (name) => readFileSync(join(SSL, name));

/** What reached the servers since the last reset, in arrival order. */
let log = [];
let idle;
function touch() {
  clearTimeout(idle);
  idle = setTimeout(() => process.exit(0), IDLE_EXIT_MS);
  idle.unref?.();
}

function headerLines(rawHeaders) {
  const pairs = [];
  for (let i = 0; i < rawHeaders.length; i += 2) pairs.push([rawHeaders[i].toLowerCase(), rawHeaders[i + 1]]);
  // Stable sort: duplicates keep the order they were sent in.
  pairs.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
  return pairs.map(([k, v]) => `  ${k}: ${v}`);
}

function bodyLine(buffer) {
  if (buffer.length === 0) return "  body: (empty)";
  const text = buffer.toString("utf8");
  if (Buffer.from(text, "utf8").equals(buffer)) return `  body: ${JSON.stringify(text)}`;
  return `  body (base64, ${buffer.length} bytes): ${buffer.toString("base64")}`;
}

// ---------------------------------------------------------------------------------------------
// gRPC

const LOAD_OPTIONS = { keepCase: true, longs: String, enums: String, defaults: false, oneofs: true };
const pkg = protoLoader.loadSync(join(PROTO_ROOT, "echo/echo.proto"), { ...LOAD_OPTIONS, includeDirs: [PROTO_ROOT] });
const echoService = pkg["test.echo.EchoService"];
const streamPkg = protoLoader.loadSync(join(PROTO_ROOT, "echo/streaming.proto"), {
  ...LOAD_OPTIONS,
  includeDirs: [PROTO_ROOT],
});
const streamService = streamPkg["test.echo.StreamService"];

function metadataLines(metadata) {
  const map = metadata.getMap();
  return Object.keys(map)
    .filter((key) => key !== "grpc-timeout")
    .sort()
    .flatMap((key) => metadata.get(key).map((value) => `  ${key}: ${Buffer.isBuffer(value) ? value.toString("base64") : value}`));
}

function grpcHandlers(label) {
  const unary = (method) => (call, callback) => {
    const body = call.request;
    log.push([`GRPC ${label} ${method}`, ...metadataLines(call.metadata), `  message: ${JSON.stringify(body)}`].join("\n"));
    const initial = new grpc.Metadata();
    initial.set("x-initial", "fixture");
    call.sendMetadata(initial);
    const trailers = new grpc.Metadata();
    trailers.set("x-handled-by", "fixture-server");
    const answer = () => {
      switch (body.mode) {
        case "TRANSPORT_FAIL":
          callback({ code: grpc.status.INTERNAL, details: "handler exploded", metadata: trailers });
          return;
        case "BUSINESS_FAIL":
          callback(null, { return_code: "INVALID_ARGUMENT", message: "amount is not allowed", trans_id: body.trans_id }, trailers);
          return;
        default:
          callback(
            null,
            { return_code: "OK", message: "done", echoed: body.text, amount: body.amount, trans_id: body.trans_id },
            trailers,
          );
      }
    };
    const sleep = Number(call.metadata.get("x-sleep-ms")[0] ?? 0);
    if (sleep > 0) setTimeout(answer, sleep);
    else answer();
  };
  return { Echo: unary("Echo"), Ping: unary("Ping") };
}

function streamHandlers(label) {
  const note = (method, call) => log.push([`GRPC ${label} ${method}`, ...metadataLines(call.metadata)].join("\n"));
  return {
    Chat: (call) => {
      note("Chat", call);
      call.on("data", (m) => call.write({ text: `echo ${m.text}` }));
      call.on("end", () => call.end());
    },
    Upload: (call, callback) => {
      note("Upload", call);
      const seen = [];
      call.on("data", (m) => seen.push(m.text));
      call.on("end", () => callback(null, { text: seen.join(",") }));
    },
    Download: (call) => {
      note("Download", call);
      for (const text of ["one", "two", "three"]) call.write({ text });
      call.end();
    },
  };
}

function bindGrpc(port, credentials, label) {
  const server = new grpc.Server();
  server.addService(echoService, grpcHandlers(label));
  server.addService(streamService, streamHandlers(label));
  return new Promise((done, fail) =>
    server.bindAsync(`localhost:${port}`, credentials, (error) => (error ? fail(error) : done(server))),
  );
}

// ---------------------------------------------------------------------------------------------
// HTTP

const HTTP_TOKEN = "jwt-123";
const HTTP_COOKIE = "sid";
const HTTP_COOKIE_VALUE = "session-abc";

function readBody(req) {
  return new Promise((done, fail) => {
    const chunks = [];
    req.on("data", (chunk) => chunks.push(chunk));
    req.on("end", () => done(Buffer.concat(chunks)));
    req.on("error", fail);
  });
}

function sendJson(res, status, payload, headers = {}) {
  res.writeHead(status, { "content-type": "application/json", ...headers });
  res.end(JSON.stringify(payload));
}

function route(req, res, bodyBuffer, label) {
  const url = new URL(req.url ?? "/", "http://127.0.0.1");
  const body = bodyBuffer.toString("utf8");
  const cookies = req.headers.cookie ?? "";
  const path = url.pathname;
  const query = Object.fromEntries(url.searchParams);

  if (label !== "http") {
    const peer = req.socket.getPeerCertificate?.()?.subject?.CN ?? null;
    sendJson(res, 200, { return_code: "OK", peer, path });
    return;
  }
  if (path === "/login") {
    sendJson(
      res,
      200,
      { reason_code: "SUCCESSFUL", data: { token: HTTP_TOKEN } },
      { "set-cookie": [`${HTTP_COOKIE}=; Path=/legacy; Max-Age=0`, `${HTTP_COOKIE}=${HTTP_COOKIE_VALUE}; Path=/; HttpOnly`] },
    );
    return;
  }
  if (path === "/profile") {
    if (req.headers.authorization !== `Bearer ${HTTP_TOKEN}`) {
      sendJson(res, 401, { return_code: "UNAUTHENTICATED", message: "bad token" });
      return;
    }
    sendJson(res, 200, { return_code: "OK", query, cookie: cookies, body });
    return;
  }
  if (path === "/boom") return sendJson(res, 401, { return_code: "UNAUTHENTICATED", message: "denied" });
  if (path === "/echo") return sendJson(res, 200, { method: req.method, query, body, cookie: cookies });
  if (path === "/redirect-echo") {
    res.writeHead(303, { location: "/echo?redirected=true" });
    return res.end();
  }
  if (path === "/redirect-preserve") {
    res.writeHead(307, { location: "/echo?redirected=true" });
    return res.end();
  }
  if (path === "/gzip") {
    res.writeHead(200, { "content-type": "application/json", "content-encoding": "gzip" });
    return res.end(gzipSync(Buffer.from(JSON.stringify({ return_code: "OK", squeezed: true }))));
  }
  if (path === "/deflate") {
    res.writeHead(200, { "content-type": "application/json", "content-encoding": "deflate" });
    return res.end(deflateSync(Buffer.from(JSON.stringify({ return_code: "OK", deflated: true }))));
  }
  if (path === "/br") {
    res.writeHead(200, { "content-type": "application/json", "content-encoding": "br" });
    return res.end(brotliCompressSync(Buffer.from(JSON.stringify({ return_code: "OK", brotli: true }))));
  }
  if (path.startsWith("/loop")) {
    res.writeHead(302, { location: `/loop${path.length}` });
    return res.end();
  }
  if (path.startsWith("/status/")) {
    const status = Number(path.slice("/status/".length));
    return sendJson(res, status, { return_code: status < 300 ? "OK" : "FAILED", status });
  }
  if (path === "/empty") {
    res.writeHead(204);
    return res.end();
  }
  if (path === "/text") {
    res.writeHead(200, { "content-type": "text/plain; charset=utf-8" });
    return res.end("plain text héllo ✓ 🚀\nsecond line\n");
  }
  if (path === "/latin1") {
    res.writeHead(200, { "content-type": "text/plain; charset=iso-8859-1" });
    return res.end(Buffer.from([0x63, 0x61, 0x66, 0xe9, 0x0a]));
  }
  if (path === "/html") {
    res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
    return res.end("<!doctype html><html><head><title>Fixture</title></head><body><h1 id='t'>Hello</h1></body></html>");
  }
  if (path === "/xml") {
    res.writeHead(200, { "content-type": "application/xml" });
    return res.end('<?xml version="1.0"?><receipt id="7"><amount currency="VND">1000</amount></receipt>');
  }
  if (path === "/binary") {
    res.writeHead(200, { "content-type": "application/octet-stream" });
    return res.end(Buffer.from([0, 1, 2, 3, 254, 255, 0x89, 0x50, 0x4e, 0x47]));
  }
  if (path === "/large") {
    const items = Array.from({ length: 400 }, (_, i) => ({ id: i, name: `item-${i}`, tags: ["a", "b"] }));
    return sendJson(res, 200, { return_code: "OK", items });
  }
  if (path === "/headers") {
    res.writeHead(200, [
      ["content-type", "application/json"],
      ["x-multi", "one"],
      ["x-multi", "two"],
      ["set-cookie", "a=1; Path=/"],
      ["set-cookie", "b=2; Path=/; HttpOnly"],
      ["x-unicode", "caf%C3%A9"],
    ]);
    return res.end(JSON.stringify({ return_code: "OK" }));
  }
  if (path === "/json-bigint") {
    res.writeHead(200, { "content-type": "application/json" });
    return res.end('{"return_code":"OK","big":9007199254740993,"float":1e-7,"neg":-0,"nested":{"z":1,"a":[1.50,2]}}');
  }
  if (path === "/not-json") {
    res.writeHead(200, { "content-type": "application/json" });
    return res.end("{not json");
  }
  if (path === "/sse") {
    res.writeHead(200, { "content-type": "text/event-stream", "cache-control": "no-cache" });
    res.write("event: greeting\ndata: hello\n\n");
    res.write("id: 2\ndata: {\"n\":2}\n\n");
    res.write(": a comment\ndata: line one\ndata: line two\n\n");
    return res.end();
  }
  if (path === "/slow") {
    const ms = Number(url.searchParams.get("ms") ?? 1000);
    setTimeout(() => sendJson(res, 200, { return_code: "OK", slept: ms }), ms);
    return;
  }
  if (path === "/hang") {
    setTimeout(() => res.destroy(), HANG_MS);
    return;
  }
  if (path === "/reset-connection") {
    req.socket.destroy();
    return;
  }
  sendJson(res, 404, { return_code: "NOT_FOUND", message: `no route for ${path}` });
}

function httpHandler(label) {
  return (req, res) => {
    void readBody(req).then((bodyBuffer) => {
      const entry = [`HTTP ${label} ${req.method} ${req.url}`, ...headerLines(req.rawHeaders), bodyLine(bodyBuffer)];
      if (label !== "http") entry.push(`  peer: ${req.socket.getPeerCertificate?.()?.subject?.CN ?? "(none)"}`);
      log.push(entry.join("\n"));
      route(req, res, bodyBuffer, label);
    });
  };
}

/** One listener per loopback family, so `localhost` reaches the server whichever address wins. */
function listenBoth(make, port) {
  const hosts = ["127.0.0.1", "::1"];
  return Promise.all(
    hosts.map(
      (host) =>
        new Promise((done, fail) => {
          const server = make();
          server.once("error", (error) => (host === "::1" && error.code === "EADDRNOTAVAIL" ? done(null) : fail(error)));
          server.listen(port, host, () => done(server));
        }),
    ),
  );
}

// ---------------------------------------------------------------------------------------------
// Fake Postman Desktop debugging endpoint, for `preman migrate`. Never hands out a token, so a
// recording can never reach Postman's cloud.

const WS_GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

function wsFrame(text) {
  const payload = Buffer.from(text);
  const header =
    payload.length < 126
      ? Buffer.from([0x81, payload.length])
      : Buffer.from([0x81, 126, payload.length >> 8, payload.length & 0xff]);
  return Buffer.concat([header, payload]);
}

function wsFrames(buffer) {
  const out = [];
  let offset = 0;
  while (offset + 2 <= buffer.length) {
    const opcode = buffer[offset] & 0x0f;
    let length = buffer[offset + 1] & 0x7f;
    let at = offset + 2;
    if (length === 126) {
      length = buffer.readUInt16BE(at);
      at += 2;
    }
    const mask = buffer.subarray(at, at + 4);
    at += 4;
    const data = Buffer.from(buffer.subarray(at, at + length));
    for (let i = 0; i < data.length; i++) data[i] ^= mask[i % 4];
    out.push({ opcode, text: data.toString("utf8") });
    offset = at + length;
  }
  return out;
}

function cdpServer(port, mode) {
  const server = createHttpServer((req, res) => {
    log.push(`CDP ${mode} ${req.method} ${req.url}`);
    if (mode === "status500") return sendJson(res, 500, { error: "boom" });
    if (mode === "noWindow") return sendJson(res, 200, [{ type: "service_worker", url: "https://desktop.postman.com/sw.js" }]);
    sendJson(res, 200, [
      { type: "worker", url: "https://desktop.postman.com/worker.js" },
      {
        type: "page",
        url: "https://desktop.postman.com/?userId=1&teamId=42&region=us",
        webSocketDebuggerUrl: `ws://127.0.0.1:${port}/devtools/page/fixture`,
      },
    ]);
  });
  server.on("upgrade", (req, socket) => {
    const accept = createHash("sha1").update(`${req.headers["sec-websocket-key"]}${WS_GUID}`).digest("base64");
    socket.write(
      `HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`,
    );
    socket.on("data", (chunk) => {
      for (const frame of wsFrames(chunk)) {
        if (frame.opcode === 8) {
          socket.end(Buffer.from([0x88, 0]));
          return;
        }
        if (frame.opcode !== 1) continue;
        const message = JSON.parse(frame.text);
        log.push(`CDP ${mode} ws ${frame.text}`);
        if (message.id !== 2) {
          socket.write(wsFrame(JSON.stringify({ id: message.id, result: {} })));
        } else if (mode === "refused") {
          socket.write(wsFrame(JSON.stringify({ id: 2, error: { code: -32000, message: "DOMStorage is not enabled" } })));
        } else {
          socket.write(wsFrame(JSON.stringify({ id: 2, result: { entries: [["theme", "dark"]] } })));
        }
      }
    });
    socket.on("error", () => {});
  });
  return new Promise((done, fail) => {
    server.once("error", fail);
    server.listen(port, "127.0.0.1", () => done(server));
  });
}

// ---------------------------------------------------------------------------------------------
// Control

function control() {
  const server = createHttpServer((req, res) => {
    touch();
    const url = new URL(req.url ?? "/", "http://127.0.0.1");
    if (url.searchParams.get("v") !== null && url.searchParams.get("v") !== VERSION) {
      res.writeHead(409);
      res.end("stale");
      setTimeout(() => process.exit(0), 50);
      return;
    }
    if (url.pathname === "/reset") {
      log = [];
      res.writeHead(200);
      return res.end("ok");
    }
    if (url.pathname === "/dump") {
      res.writeHead(200, { "content-type": "text/plain; charset=utf-8" });
      return res.end(log.length === 0 ? "(nothing reached the servers)\n" : `${log.join("\n")}\n`);
    }
    res.writeHead(404);
    res.end();
  });
  return new Promise((done, fail) => {
    server.once("error", fail);
    server.listen(PORTS.control, "127.0.0.1", () => done(server));
  });
}

const tls = (certName) => ({ cert: pem(`${certName}.crt`), key: pem(`${certName}.key`) });
const mutual = { ca: pem("ca.crt"), requestCert: true, rejectUnauthorized: true };

await Promise.all([
  bindGrpc(PORTS.grpc, grpc.ServerCredentials.createInsecure(), "plain"),
  bindGrpc(
    PORTS.grpcTls,
    grpc.ServerCredentials.createSsl(null, [{ private_key: pem("server.key"), cert_chain: pem("server.crt") }], false),
    "tls",
  ),
  bindGrpc(
    PORTS.grpcMtls,
    grpc.ServerCredentials.createSsl(pem("ca.crt"), [{ private_key: pem("server.key"), cert_chain: pem("server.crt") }], true),
    "mtls",
  ),
  bindGrpc(
    PORTS.grpcWrongHost,
    grpc.ServerCredentials.createSsl(null, [{ private_key: pem("wrong-host.key"), cert_chain: pem("wrong-host.crt") }], false),
    "wrong-host",
  ),
  listenBoth(() => createHttpServer(httpHandler("http")), PORTS.http),
  listenBoth(() => createHttpsServer(tls("server"), httpHandler("https")), PORTS.https),
  listenBoth(() => createHttpsServer({ ...tls("server"), ...mutual }, httpHandler("https-mtls")), PORTS.httpsMtls),
  listenBoth(() => createHttpsServer(tls("wrong-host"), httpHandler("https-wrong-host")), PORTS.httpsWrongHost),
  cdpServer(PORTS.cdpNoWindow, "noWindow"),
  cdpServer(PORTS.cdpStatus500, "status500"),
  cdpServer(PORTS.cdpSignedOut, "signedOut"),
  cdpServer(PORTS.cdpRefused, "refused"),
]);
await control();
touch();
process.stdout.write(`ready ${VERSION}\n`);
