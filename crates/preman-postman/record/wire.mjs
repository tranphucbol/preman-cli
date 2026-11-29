// Records what the TypeScript proxy client and `harvestToken` put on the wire and what they make
// of the bytes a server sends back, as `tests/fixtures/wire.json`. `tests/wire.rs` replays every
// case against the Rust port with the same scripted server and asserts the same bytes and results.
//
//   PREMAN_NATIVE=off node --import ./rust/ts-source.mjs crates/preman-postman/record/wire.mjs
//
// A case is one call and, for each connection the server accepts, what it answers: raw HTTP bytes
// (`{port}` is the server's port), or `ws` to upgrade and send scripted frames once the client has
// sent its two requests. The server closes every HTTP connection after answering, so each hop is
// a new connection on both sides. What the server read is recorded: HTTP as latin1 text, a
// WebSocket as its handshake (`{key}` for the random key) and the frames' opcodes and texts.
import { createHash } from "node:crypto";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { brotliCompressSync, deflateRawSync, deflateSync, gzipSync, constants } from "node:zlib";
import { PremanError } from "@preman/core/errors.js";
import { postmanProxy } from "@preman/core/postman/proxy.js";
import { harvestToken } from "@preman/core/postman/session.js";

const OUT = new URL("../tests/fixtures/wire.json", import.meta.url);
const ACCEPT_GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

const raw = (head, body) => Buffer.concat([Buffer.from(head, "latin1"), Buffer.from(body)]);
const json = (status, value, extra = "") => {
  const body = typeof value === "string" ? value : JSON.stringify(value);
  return `HTTP/1.1 ${status}\r\nContent-Type: application/json\r\nContent-Length: ${Buffer.byteLength(body)}\r\n${extra}\r\n${body}`;
};
const encoded = (encoding, body) =>
  raw(
    `HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Encoding: ${encoding}\r\nContent-Length: ${body.length}\r\n\r\n`,
    body,
  );

/** A server frame: FIN set, unmasked. */
function frame(opcode, payload, { fin = true, rsv1 = false } = {}) {
  const data = Buffer.from(payload);
  const head = [(fin ? 0x80 : 0) | (rsv1 ? 0x40 : 0) | opcode];
  if (data.length < 126) head.push(data.length);
  else head.push(126, data.length >> 8, data.length & 0xff);
  return Buffer.concat([Buffer.from(head), data]).toString("base64");
}
const text = (value) => frame(1, typeof value === "string" ? value : JSON.stringify(value));
/** permessage-deflate: raw deflate flushed, without the trailing empty block. */
const deflated = (value) =>
  frame(1, deflateRawSync(JSON.stringify(value), { finishFlush: constants.Z_SYNC_FLUSH }).subarray(0, -4), {
    rsv1: true,
  });

const SESSION = { accessToken: "not-a-real-token", teamId: "77" };
const PROXY = "/ws/proxy";
const READ = { service: "collection", path: "/v3/collections/c1", entityType: "collection" };
const PAYLOAD = { data: { name: "Adapter", items: [{ id: "i", $kind: "http-request" }] } };

const PAGE = "https://desktop.postman.com/?teamId=42&x=1";
const target = (extra = {}) => ({
  type: "page",
  url: PAGE,
  webSocketDebuggerUrl: "ws://127.0.0.1:{port}/devtools/page/1",
  ...extra,
});
const list = (targets) => json("200 OK", targets);
const signedIn = (token = "tok-1") => ({ id: 2, result: { entries: [["other", "x"], ["access_token", token]] } });

const CASES = [
  { name: "proxy read", call: { proxy: { session: SESSION, call: READ } }, responses: [json("200 OK", PAYLOAD)] },
  {
    name: "proxy read without team",
    call: { proxy: { session: { accessToken: "t" }, call: { service: "sync", path: "/workspace/w?populate=true" } } },
    responses: [json("200 OK", PAYLOAD)],
  },
  {
    name: "proxy explicit method",
    call: { proxy: { session: SESSION, call: { service: "workspaces", path: "/workspaces", method: "POST" } } },
    responses: [json("200 OK", [])],
  },
  { name: "proxy gzip", call: { proxy: { session: SESSION, call: READ } }, responses: [encoded("gzip", gzipSync(JSON.stringify(PAYLOAD)))] },
  { name: "proxy deflate", call: { proxy: { session: SESSION, call: READ } }, responses: [encoded("deflate", deflateSync(JSON.stringify(PAYLOAD)))] },
  { name: "proxy brotli", call: { proxy: { session: SESSION, call: READ } }, responses: [encoded("br", brotliCompressSync(JSON.stringify(PAYLOAD)))] },
  {
    name: "proxy chunked",
    call: { proxy: { session: SESSION, call: READ } },
    responses: ['HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\n{"a"\r\n3\r\n:1}\r\n0\r\n\r\n'],
  },
  {
    name: "proxy refusal by name",
    call: { proxy: { session: SESSION, call: READ } },
    responses: [json("404 Not Found", { error: { name: "invalidPathError", message: "collection may not read it" } })],
  },
  {
    name: "proxy refusal by code with 200",
    call: { proxy: { session: SESSION, call: READ } },
    responses: [json("200 OK", { error: { code: "RESOURCE_NOT_FOUND" } })],
  },
  {
    name: "proxy refusal unknown name",
    call: { proxy: { session: SESSION, call: READ } },
    responses: [json("400 Bad Request", { error: { name: "somethingElse", code: "X", message: "no" } })],
  },
  {
    name: "proxy error without name or code",
    call: { proxy: { session: SESSION, call: READ } },
    responses: [json("500 Internal Server Error", { error: { message: "boom" } })],
  },
  { name: "proxy unauthorised", call: { proxy: { session: SESSION, call: READ } }, responses: [json("401 Unauthorized", { message: "expired" })] },
  {
    name: "proxy html",
    call: { proxy: { session: SESSION, call: READ } },
    responses: ["HTTP/1.1 502 Bad Gateway\r\nContent-Type: text/html\r\nContent-Length: 22\r\n\r\n<html>bad gateway</ht>"],
  },
  { name: "proxy empty body", call: { proxy: { session: SESSION, call: READ } }, responses: ["HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"] },
  { name: "proxy no content", call: { proxy: { session: SESSION, call: READ } }, responses: ["HTTP/1.1 204 No Content\r\n\r\n"] },
  { name: "proxy trailing garbage", call: { proxy: { session: SESSION, call: READ } }, responses: [json("200 OK", '{"a":1} x')] },
  {
    name: "proxy redirect 307",
    call: { proxy: { session: SESSION, call: READ } },
    responses: ["HTTP/1.1 307 Temporary Redirect\r\nLocation: /ws/proxy2\r\nContent-Length: 0\r\n\r\n", json("200 OK", PAYLOAD)],
  },
  {
    name: "proxy redirect 303",
    call: { proxy: { session: SESSION, call: READ } },
    responses: ["HTTP/1.1 303 See Other\r\nLocation: http://127.0.0.1:{port}/elsewhere\r\nContent-Length: 0\r\n\r\n", json("200 OK", PAYLOAD)],
  },
  {
    name: "proxy truncated body",
    call: { proxy: { session: SESSION, call: READ } },
    responses: [{ data: 'HTTP/1.1 200 OK\r\nContent-Length: 20\r\n\r\n{"data"', end: true }],
  },
  { name: "proxy connection closed", call: { proxy: { session: SESSION, call: READ } }, responses: [{ data: "", end: true }] },
  { name: "proxy bad url", call: { proxy: { session: SESSION, call: READ, url: "not a url" } }, responses: [] },

  { name: "json list refused", call: { harvest: {} }, responses: [json("404 Not Found", "{}")] },
  { name: "json list not json", call: { harvest: {} }, responses: ["HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nnot json!"] },
  { name: "json list truncated", call: { harvest: {} }, responses: [{ data: 'HTTP/1.1 200 OK\r\nContent-Length: 20\r\n\r\n[{"type"', end: true }] },
  { name: "json list wrong shape", call: { harvest: {} }, responses: [list([{ type: 1, url: PAGE }])] },
  {
    name: "json list without window",
    call: { harvest: {} },
    responses: [list([target({ type: "service_worker" }), target({ url: "https://example.com" }), { type: "page", url: PAGE }])],
  },
  { name: "json list bad page url", call: { harvest: {} }, responses: [list([target({ url: "desktop.postman.com" })])] },
  { name: "json list bad debugger url", call: { harvest: {} }, responses: [list([target({ webSocketDebuggerUrl: "ftp://desktop.postman.com/x" })])] },
  {
    name: "signed in",
    call: { harvest: {} },
    responses: [list([target({ type: "other" }), target()]), { ws: { frames: [text({ id: 1, result: {} }), text(signedIn())] } }],
  },
  {
    name: "signed in without team",
    call: { harvest: {} },
    responses: [
      list([target({ url: "https://desktop.postman.com/workspace?teamId=" })]),
      { ws: { frames: [text(signedIn("tok-2"))] } },
    ],
  },
  {
    name: "noise before the reply",
    call: { harvest: {} },
    responses: [
      list([target()]),
      {
        ws: {
          frames: [
            frame(9, "ping"),
            text("not json"),
            frame(2, "binary"),
            text({ method: "DOMStorage.domStorageItemAdded", params: {} }),
            text({ id: "2" }),
            text({ id: 2, result: { entries: "no" } }),
            frame(1, JSON.stringify(signedIn("tok-3")).slice(0, 10), { fin: false }),
            frame(0, JSON.stringify(signedIn("tok-3")).slice(10)),
          ],
        },
      },
    ],
  },
  {
    name: "compressed reply",
    call: { harvest: {} },
    responses: [list([target()]), { ws: { extensions: true, frames: [deflated(signedIn("tok-4"))] } }],
  },
  {
    name: "storage refused",
    call: { harvest: {} },
    responses: [list([target()]), { ws: { frames: [text({ id: 2, error: { message: "no such origin" } })] } }],
  },
  {
    name: "nobody signed in",
    call: { harvest: {} },
    responses: [list([target()]), { ws: { frames: [text({ id: 2, result: { entries: [["access_token", ""]] } })] } }],
  },
  {
    name: "token entry without value",
    call: { harvest: {} },
    responses: [list([target()]), { ws: { frames: [text({ id: 2, result: { entries: [["access_token"]] } })] } }],
  },
  {
    name: "invalid opcode",
    call: { harvest: {} },
    responses: [list([target()]), { ws: { frames: [frame(3, "x")] } }],
  },
];

function listen() {
  return new Promise((resolve) => {
    const server = createServer();
    server.listen(0, "127.0.0.1", () => resolve(server));
  });
}

function headEnd(buffer) {
  const end = buffer.indexOf("\r\n\r\n");
  if (end < 0) return -1;
  const head = buffer.subarray(0, end).toString("latin1");
  const length = /\r\ncontent-length:\s*(\d+)/i.exec(head);
  const total = end + 4 + (length === null ? 0 : Number(length[1]));
  return buffer.length >= total ? total : -1;
}

/** Client frames: masked, unfragmented in practice. */
function readFrames(buffer, frames) {
  let offset = 0;
  while (buffer.length - offset >= 2) {
    const opcode = buffer[offset] & 0x0f;
    let length = buffer[offset + 1] & 0x7f;
    let at = offset + 2;
    if (length === 126) {
      if (buffer.length < at + 2) break;
      length = buffer.readUInt16BE(at);
      at += 2;
    }
    if (buffer.length < at + 4 + length) break;
    const mask = buffer.subarray(at, at + 4);
    const payload = Buffer.from(buffer.subarray(at + 4, at + 4 + length)).map((b, i) => b ^ mask[i % 4]);
    frames.push({ opcode, text: Buffer.from(payload).toString("utf8") });
    offset = at + 4 + length;
  }
  return buffer.subarray(offset);
}

function serveWebSocket(socket, head, script, record) {
  const key = /\r\nsec-websocket-key: *([^\r]*)/i.exec(head)?.[1] ?? "";
  record.head = head.replace(key, "{key}");
  const accept = createHash("sha1").update(key + ACCEPT_GUID).digest("base64");
  const extensions = script.extensions ? "Sec-WebSocket-Extensions: permessage-deflate\r\n" : "";
  socket.write(
    `HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n${extensions}\r\n`,
  );
  let pending = Buffer.alloc(0);
  let sent = false;
  return (chunk) => {
    pending = readFrames(Buffer.concat([pending, chunk]), record.frames);
    if (!sent && record.frames.filter((f) => f.opcode === 1).length >= 2) {
      sent = true;
      for (const data of script.frames) socket.write(Buffer.from(data, "base64"));
    }
    if (record.frames.some((f) => f.opcode === 8)) socket.end(Buffer.from([0x88, 0]));
  };
}

/** `{port}` filled in, and a `Content-Length` it changed the body under recounted. */
function located(data, port) {
  const filled = data.replaceAll("{port}", String(port));
  if (filled === data) return data;
  const end = filled.indexOf("\r\n\r\n");
  const length = filled.length - end - 4;
  return filled.slice(0, end).replace(/(\r\ncontent-length: *)\d+/i, `$1${length}`) + filled.slice(end);
}

async function runCase(spec) {
  const server = await listen();
  const port = server.address().port;
  const received = [];
  const sockets = new Set();
  let next = 0;
  server.on("connection", (socket) => {
    sockets.add(socket);
    const reply = spec.responses[next++] ?? { data: "", end: true };
    let buffer = Buffer.alloc(0);
    let onData;
    socket.on("error", () => {});
    socket.on("data", (chunk) => {
      if (onData !== undefined) return onData(chunk);
      buffer = Buffer.concat([buffer, chunk]);
      const end = headEnd(buffer);
      if (end < 0) return;
      const head = buffer.subarray(0, end).toString("latin1");
      if (reply.ws !== undefined) {
        const record = { head: "", frames: [] };
        received.push(record);
        onData = serveWebSocket(socket, head, reply.ws, record);
        if (buffer.length > end) onData(buffer.subarray(end));
        return;
      }
      received.push(head);
      onData = () => {};
      const scripted = typeof reply === "string" || Buffer.isBuffer(reply) ? { data: reply } : reply;
      socket.end(Buffer.isBuffer(scripted.data) ? scripted.data : Buffer.from(located(scripted.data, port), "latin1"));
    });
  });

  let result;
  const dir = mkdtempSync(join(tmpdir(), "preman-wire-"));
  try {
    let value;
    if (spec.call.proxy !== undefined) {
      const { session, call, url } = spec.call.proxy;
      value = await postmanProxy(session, url ?? `http://127.0.0.1:${port}${PROXY}`)(call);
    } else {
      writeFileSync(join(dir, "DevToolsActivePort"), `${port}\n/devtools/browser/x\n`);
      value = await harvestToken(dir);
    }
    result = { ok: value };
  } catch (error) {
    result =
      error instanceof PremanError
        ? { error: { preman: true, message: error.message, details: error.details, exitCode: error.exitCode } }
        : { error: { preman: false, message: error.message } };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
  // Let the closing handshake reach the server before the recording is read.
  await new Promise((resolve) => setTimeout(resolve, 100));
  for (const socket of sockets) socket.destroy();
  server.close();
  const placed = (value) => JSON.parse(JSON.stringify(value ?? null).replaceAll(String(port), "{port}"));
  const responses = spec.responses.map((reply) => {
    if (reply.ws !== undefined) return reply;
    const data = typeof reply === "string" || Buffer.isBuffer(reply) ? reply : reply.data;
    return { data: (Buffer.isBuffer(data) ? data : Buffer.from(data, "latin1")).toString("base64") };
  });
  return { name: spec.name, call: spec.call, responses, received: placed(received), result: placed(result) };
}

const recorded = [];
for (const spec of CASES) recorded.push(await runCase(spec));
writeFileSync(OUT, JSON.stringify(recorded, null, 1) + "\n");
console.log(`wrote ${recorded.length} cases to ${OUT.pathname}`);
