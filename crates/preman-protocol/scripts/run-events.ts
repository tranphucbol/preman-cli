// Writes the run traffic the Rust protocol crate is checked against: every push a real run sends
// the window, as `host.ts` posts it, one JSON message per line. Run by hand after the event shape
// changes; the crate's tests then say whether the serde types still read and write it.
//   node --import ./rust/ts-source.mjs rust/desktop/protocol/scripts/run-events.ts
//
// Three runs: the HTTP fixture workspace against the test server (heads, bodies, console lines,
// tests, side requests, a 4xx), a gRPC request nobody answers (a transport failure with the
// trailers field), and an event stream from a server here that sends three frames and ends.
import { cpSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { BodyStore } from "@preman/core/api/bodies.js";
import type { RunEvent } from "@preman/core/api/events.js";
import { runSelection, type RunSelectionArgs } from "@preman/core/api/run.js";
import type { EnginePush } from "../../../../packages/desktop/src/engine/protocol.ts";
import { FIXTURE_HTTP_WS, FIXTURE_WS, HTTP_TOKEN, startHttpServer } from "../../../../test/helpers.ts";

const HERE = dirname(fileURLToPath(import.meta.url));
const OUT = join(HERE, "..", "fixtures", "run-events.jsonl");
const TIMEOUT_MS = 5_000;
const STREAM_FRAMES = ['{"delta":"Hel"}', '{"delta":"lo"}', "[DONE]"];

function args(dir: string, selector: string, extra: Partial<RunSelectionArgs>): RunSelectionArgs {
  return {
    dir,
    selector,
    env: undefined,
    url: undefined,
    tls: undefined,
    tlsCerts: {},
    certBaseDir: dir,
    timeoutMs: TIMEOUT_MS,
    runTimeoutMs: 0,
    scriptTimeoutMs: TIMEOUT_MS,
    iterationCount: undefined,
    iterationData: undefined,
    delayRequestMs: 0,
    vars: {},
    save: false,
    preferDescriptor: false,
    bail: false,
    workingDir: undefined,
    insecureFileRead: false,
    safeEval: false,
    ...extra,
  };
}

const lines: string[] = [];

async function run(runId: string, selection: RunSelectionArgs): Promise<void> {
  const post = (push: EnginePush): void => {
    lines.push(JSON.stringify(push));
  };
  const sink = { runId, emit: (event: RunEvent) => post({ push: "run-event", event }) };
  try {
    const result = await runSelection({ ...selection, sink, bodies: new BodyStore() });
    post({ push: "run-done", runId, warnings: result.warnings, cancelled: false });
  } catch (cause) {
    const error = cause as { message: string; details?: string[]; exitCode?: number };
    post({
      push: "run-done",
      runId,
      warnings: [],
      cancelled: false,
      error: { message: error.message, details: error.details ?? [], exitCode: (error.exitCode ?? 1) as 1 },
    });
  }
}

const http = await startHttpServer();
const stream = createServer((_req, res) => {
  res.writeHead(200, { "content-type": "text/event-stream" });
  for (const data of STREAM_FRAMES) res.write(`event: delta\ndata: ${data}\n\n`);
  res.end();
});
await new Promise<void>((resolve) => stream.listen(0, "127.0.0.1", resolve));
const address = stream.address();
const streamOrigin = typeof address === "object" && address !== null ? `http://127.0.0.1:${address.port}` : "";
const scratch = mkdtempSync(join(tmpdir(), "preman-run-events-"));
try {
  await run(
    "run-http",
    args(FIXTURE_HTTP_WS, "admin", { env: "QC", vars: { http_url: http.origin, token: HTTP_TOKEN } }),
  );
  await run("run-grpc", args(FIXTURE_WS, "Echo", { url: "127.0.0.1:1", timeoutMs: 500 }));
  // No `http_url`: the request cannot be built, and nothing reaches a wire.
  await run("run-build", args(FIXTURE_HTTP_WS, "admin/Profile", { env: "QC" }));
  // A selector naming nothing fails before core emits anything: `run-done` carries the error.
  await run("run-none", args(FIXTURE_HTTP_WS, "admin/Nothing Here", {}));
  cpSync(FIXTURE_HTTP_WS, scratch, { recursive: true });
  writeFileSync(
    join(scratch, "postman", "collections", "admin", "Stream.request.yaml"),
    `$kind: http-request\nurl: "${streamOrigin}/events"\nmethod: GET\n`,
  );
  await run("run-stream", args(scratch, "admin/Stream", {}));
} finally {
  rmSync(scratch, { recursive: true, force: true });
  stream.close();
  await http.close();
}
writeFileSync(OUT, `${lines.join("\n")}\n`);
