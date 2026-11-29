// Records what the TypeScript runSelection does for every scenario in fixtures/scenarios.json:
// the events it emits, a digest of its result, the error it throws, and the environment files it
// writes. The Rust replay (tests/replay.rs) runs the same scenarios against its own servers and
// compares after one shared normalisation, so this file stores raw values plus the context
// (origins, workspace paths) the normaliser needs.
//   PREMAN_NATIVE=off node --import ./rust/ts-source.mjs crates/preman-runner/record/run-selection.ts
import * as grpc from "@grpc/grpc-js";
import * as protoLoader from "@grpc/proto-loader";
import { cpSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { BodyStore } from "@preman/core/api/bodies.js";
import type { RunEvent } from "@preman/core/api/events.js";
import { runSelection, type RunSelectionArgs, type RunSelectionResult } from "@preman/core/api/run.js";
import { LOAD_OPTIONS } from "@preman/core/grpc/schema.js";
import type { GroupRunOutcome, RunOutcome } from "@preman/core/runner.js";
import {
  DATA_DIR,
  FIXTURE_HTTP_WS,
  FIXTURE_INCLUDE_DIR,
  FIXTURE_PROTO,
  FIXTURE_WS,
  startHttpServer,
} from "../../../test/helpers.ts";

const HERE = dirname(fileURLToPath(import.meta.url));
const FIXTURES = join(HERE, "..", "fixtures");
const OUT = join(FIXTURES, "run-selection.jsonl");
const TIMEOUT_MS = 5_000;
const STREAM_FRAMES = ['{"delta":"Hel"}', '{"delta":"lo"}', "[DONE]"];

interface Scenario {
  name: string;
  workspace: "ws" | "http-ws";
  clone?: boolean;
  aborted?: boolean;
  files?: Record<string, string>;
  args: Partial<RunSelectionArgs>;
}

interface EchoRequest {
  text?: string;
  amount?: string;
  trans_id?: string;
  mode?: string;
}

/** The handler from test/e2e.test.ts: `mode` picks the exit-code path. */
function echo(call: grpc.ServerUnaryCall<EchoRequest, unknown>, callback: grpc.sendUnaryData<unknown>): void {
  const body = call.request;
  const trailers = new grpc.Metadata();
  trailers.set("x-handled-by", "test-server");
  switch (body.mode) {
    case "TRANSPORT_FAIL":
      callback({ code: grpc.status.INTERNAL, details: "handler exploded", metadata: trailers });
      return;
    case "BUSINESS_FAIL":
      callback(null, { return_code: "INVALID_ARGUMENT", message: "amount is not allowed", trans_id: body.trans_id });
      return;
    default:
      callback(null, { return_code: "OK", message: "done", echoed: body.text, amount: body.amount, trans_id: body.trans_id });
  }
}

async function startGrpc(): Promise<{ authority: string; close: () => Promise<void> }> {
  const pkg = protoLoader.loadSync(FIXTURE_PROTO, { ...LOAD_OPTIONS, includeDirs: [FIXTURE_INCLUDE_DIR] });
  const service = pkg["test.echo.EchoService"] as grpc.ServiceDefinition;
  const server = new grpc.Server();
  server.addService(service, { Echo: echo, Ping: echo } as grpc.UntypedServiceImplementation);
  const port = await new Promise<number>((resolve, reject) => {
    server.bindAsync("127.0.0.1:0", grpc.ServerCredentials.createInsecure(), (error, bound) =>
      error ? reject(error) : resolve(bound),
    );
  });
  return {
    authority: `127.0.0.1:${port}`,
    close: () => new Promise<void>((resolve) => server.tryShutdown(() => resolve())),
  };
}

async function startStream(): Promise<{ origin: string; close: () => Promise<void> }> {
  const server = createServer((_req, res) => {
    res.writeHead(200, { "content-type": "text/event-stream" });
    for (const data of STREAM_FRAMES) res.write(`event: delta\ndata: ${data}\n\n`);
    res.end();
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const address = server.address();
  if (address === null || typeof address === "string") throw new Error("the stream server has no port");
  return {
    origin: `http://127.0.0.1:${address.port}`,
    close: () => new Promise<void>((resolve) => server.close(() => resolve())),
  };
}

function fill(value: unknown, context: Record<string, string>): unknown {
  if (typeof value === "string") return value.replace(/\{\{(\w+)\}\}/g, (whole, key: string) => context[key] ?? whole);
  if (Array.isArray(value)) return value.map((item) => fill(item, context));
  if (value !== null && typeof value === "object") {
    return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, fill(item, context)]));
  }
  return value;
}

function selectionArgs(dir: string, extra: Partial<RunSelectionArgs>): RunSelectionArgs {
  return {
    dir,
    selector: undefined,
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

// The digest keeps what a front end reads from a result. tests/replay.rs builds the same shape.
function digestOutcome(outcome: RunOutcome | undefined): unknown {
  if (outcome === undefined) return null;
  const base = {
    protocol: outcome.protocol,
    path: outcome.entry.path,
    exitCode: outcome.exitCode,
    warnings: outcome.warnings,
    consoleLines: outcome.consoleLines,
    tests: outcome.tests,
    sideRequests: outcome.sideRequests.map((side) => ({
      method: side.method,
      url: side.url,
      statusCode: side.statusCode,
      ok: side.ok,
      message: side.message,
    })),
    savedVars: outcome.savedVars,
    savedTo: outcome.savedTo ?? null,
  };
  if (outcome.protocol === "grpc") {
    return {
      ...base,
      methodPath: outcome.methodPath,
      target: outcome.target,
      schemaSource: outcome.schemaSource,
      sentMessage: outcome.sentMessage,
      metadata: outcome.metadata,
      returnCode: outcome.returnCode ?? null,
      invoke: {
        ok: outcome.invoke.ok,
        code: outcome.invoke.code,
        codeName: outcome.invoke.codeName,
        message: outcome.invoke.message,
        response: outcome.invoke.response ?? null,
        metadata: outcome.invoke.metadata,
        trailers: outcome.invoke.trailers,
        warnings: outcome.invoke.warnings,
      },
    };
  }
  return {
    ...base,
    target: outcome.target,
    invoke: {
      ok: outcome.invoke.ok,
      statusCode: outcome.invoke.statusCode,
      statusMessage: outcome.invoke.statusMessage,
      message: outcome.invoke.message,
      method: outcome.invoke.method,
      url: outcome.invoke.url,
      finalUrl: outcome.invoke.finalUrl,
      requestBody: outcome.invoke.requestBody ?? null,
      body: outcome.invoke.body,
      setCookies: outcome.invoke.setCookies,
      redirects: outcome.invoke.redirects.length,
      cutShort: outcome.invoke.cutShort ?? null,
      warnings: outcome.invoke.warnings,
    },
  };
}

function digestGroup(group: GroupRunOutcome | undefined): unknown {
  if (group === undefined) return null;
  return {
    groupPath: group.groupPath,
    items: group.items.map((item) => ({
      path: item.entry.path,
      iteration: item.iteration,
      status: item.status,
      error: item.error ?? null,
      outcome: digestOutcome(item.outcome),
    })),
    bailed: group.bailed,
    bailReason: group.bailReason ?? null,
    iterations: group.iterations,
    savedVars: group.savedVars,
    savedTo: group.savedTo ?? null,
    tests: group.tests,
    exitCode: group.exitCode,
  };
}

function digest(result: RunSelectionResult): unknown {
  return {
    exitCode: result.exitCode,
    warnings: result.warnings,
    outcome: digestOutcome(result.outcome),
    group: digestGroup(result.group),
  };
}

function environmentFiles(root: string): Record<string, string> {
  const dir = join(root, "postman/environments");
  const files: Record<string, string> = {};
  for (const name of readdirSync(dir).sort()) files[relative(root, join(dir, name))] = readFileSync(join(dir, name), "utf8");
  return files;
}

const scenarios = JSON.parse(readFileSync(join(FIXTURES, "scenarios.json"), "utf8")) as Scenario[];
const http = await startHttpServer();
const stream = await startStream();
const grpcServer = await startGrpc();
const servers = { http: http.origin, stream: stream.origin, grpc: grpcServer.authority, data: DATA_DIR };

const lines: string[] = [];
for (const scenario of scenarios) {
  const source = scenario.workspace === "ws" ? FIXTURE_WS : FIXTURE_HTTP_WS;
  const root = scenario.clone === true ? mkdtempSync(join(tmpdir(), "preman-runner-")) : source;
  if (scenario.clone === true) cpSync(source, root, { recursive: true });
  const context = { ...servers, ws: root };
  for (const [path, text] of Object.entries(scenario.files ?? {})) {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), fill(text, context) as string);
  }
  const events: RunEvent[] = [];
  const controller = new AbortController();
  if (scenario.aborted === true) controller.abort();
  const args = selectionArgs(root, fill(scenario.args, context) as Partial<RunSelectionArgs>);
  let result: unknown = null;
  let error: unknown = null;
  try {
    const outcome = await runSelection({
      ...args,
      sink: { runId: scenario.name, emit: (event) => events.push(event) },
      bodies: new BodyStore(),
      signal: controller.signal,
    });
    result = digest(outcome);
  } catch (cause) {
    const thrown = cause as { message: string; details?: string[]; exitCode?: number };
    error = { message: thrown.message, details: thrown.details ?? [], exitCode: thrown.exitCode ?? 1 };
  }
  const files = scenario.clone === true ? environmentFiles(root) : {};
  lines.push(JSON.stringify({ name: scenario.name, context, events, result, error, files }));
  if (scenario.clone === true) rmSync(root, { recursive: true, force: true });
}

await http.close();
await stream.close();
await grpcServer.close();
writeFileSync(OUT, `${lines.join("\n")}\n`);
console.log(`wrote ${lines.length} scenarios to ${relative(process.cwd(), OUT)}`);
