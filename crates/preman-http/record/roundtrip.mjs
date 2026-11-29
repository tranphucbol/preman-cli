// Sequential round trips through the TypeScript invokeHttp, then through the Rust example against
// the same server. From the repo root:
//   PREMAN_NATIVE=off node --import ./rust/ts-source.mjs crates/preman-http/record/roundtrip.mjs [count]
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { createServer } from "node:http";
import { dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { invokeHttp } from "../../../packages/core/src/http/invoke.ts";
import { emptyTlsCerts } from "../../../packages/core/src/tls/certs.ts";

const count = Number(process.argv[2] ?? 2000);
const crate = dirname(dirname(fileURLToPath(import.meta.url)));
const server = createServer((_req, res) => res.end("pong"));
await new Promise((done) => server.listen(0, "127.0.0.1", done));
const { port } = server.address();
const url = new URL(`http://127.0.0.1:${port}/ping`);

const started = performance.now();
for (let i = 0; i < count; i += 1) {
  const result = await invokeHttp({ url, method: "GET", headers: [], timeoutMs: 5000, tlsCerts: emptyTlsCerts() });
  if (!result.ok) throw new Error(result.message);
}
const elapsed = performance.now() - started;
console.log(`node: ${count} round trips in ${elapsed.toFixed(0)}ms (${((elapsed * 1e3) / count).toFixed(1)}us each)`);

// Asynchronous: the server above answers on this same event loop.
const { stdout } = await promisify(execFile)(
  "cargo",
  ["run", "--quiet", "--release", "--example", "roundtrip", "--", String(port), String(count)],
  { cwd: crate, encoding: "utf8" },
);
process.stdout.write(stdout);
server.close();
server.closeAllConnections();
