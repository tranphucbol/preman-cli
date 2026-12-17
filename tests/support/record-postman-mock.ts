/**
 * Records what Postman's own code mock runtime answers, so `crates/preman-mock-js/tests/parity.rs`
 * can hold preman's answers to the same calls (record 126). It runs the worker Postman Desktop
 * forks for a local code mock, under Postman's Electron as Node, on `tests/fixtures/mocks/parity`,
 * sends each case below and writes one line per answer.
 *
 * Run it by hand when Postman changes its runtime, never in a suite:
 *
 *   ELECTRON_RUN_AS_NODE=1 /Applications/Postman.app/Contents/MacOS/Postman \
 *     tests/support/record-postman-mock.ts
 *
 * It writes `crates/preman-mock-js/tests/parity/postman-<version>.jsonl`, reads nothing of
 * Postman's profile and leaves nothing running. The fixture's manifest is written as JSON, which
 * is YAML too, so this script reads it without a YAML parser.
 */
import { fork } from "node:child_process";
import { readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { createServer } from "node:net";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

interface Scenario {
  name: string;
  path: string;
  default?: boolean;
  conditions?: Record<string, unknown>;
}

interface Case {
  name: string;
  method: string;
  path: string;
  headers?: Record<string, string>;
  body?: string;
}

interface WorkerMessage {
  id?: number;
  type?: string;
  [key: string]: unknown;
}

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = resolve(HERE, "../..");
const FIXTURE = join(ROOT, "tests/fixtures/mocks/parity");
const OUT_DIR = join(ROOT, "crates/preman-mock-js/tests/parity");
const WORKER = "mock-server-runtime/http-server-worker.js";
const START_TIMEOUT_MS = 15_000;
const START_ID = 1;
const SHUTDOWN_ID = 2;
const JSON_TYPE = { "content-type": "application/json" };
/** Headers that say how the answer travelled rather than what it was. */
const TRANSPORT_HEADERS = new Set(["date", "connection", "keep-alive", "content-length", "transfer-encoding"]);

const CASES: Case[] = [
  { name: "query", method: "GET", path: "/echo?a=1&b=2&a=3", headers: { "x-case": "query" } },
  { name: "json body", method: "POST", path: "/echo", headers: JSON_TYPE, body: '{"n":1,"list":[true,null]}' },
  { name: "text body", method: "POST", path: "/echo", headers: { "content-type": "text/plain" }, body: "plain words" },
  {
    name: "form body",
    method: "POST",
    path: "/echo",
    headers: { "content-type": "application/x-www-form-urlencoded" },
    body: "a=1&b=two",
  },
  { name: "bad json body", method: "POST", path: "/echo", headers: JSON_TYPE, body: "{not json" },
  { name: "no body", method: "DELETE", path: "/echo" },
  { name: "data events", method: "POST", path: "/stream", headers: { "content-type": "text/plain" }, body: "héllo" },
  { name: "status and header", method: "GET", path: "/status/418" },
  { name: "chunks", method: "GET", path: "/chunks" },
  { name: "throws", method: "GET", path: "/boom" },
  { name: "rejects", method: "GET", path: "/async-boom" },
  { name: "timer", method: "GET", path: "/later" },
  { name: "not found", method: "GET", path: "/nowhere" },
  { name: "scenario slow", method: "GET", path: "/echo", headers: { "x-mock-scenario": "slow" } },
  { name: "scenario error", method: "GET", path: "/echo", headers: { "x-mock-scenario": "down" } },
  { name: "scenario error 418", method: "GET", path: "/echo", headers: { "x-mock-scenario": "teapot" } },
  { name: "unknown scenario", method: "GET", path: "/echo", headers: { "x-mock-scenario": "nope" } },
];

function freePort(): Promise<number> {
  return new Promise((done, fail) => {
    const server = createServer();
    server.once("error", fail);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      const port = typeof address === "object" && address ? address.port : 0;
      server.close(() => done(port));
    });
  });
}

function postmanVersion(resources: string): string {
  const manifest = JSON.parse(readFileSync(join(resources, "app.asar/package.json"), "utf8")) as { version: string };
  return manifest.version;
}

function scenarios(): Scenario[] {
  const manifest = JSON.parse(readFileSync(join(FIXTURE, "config.yaml"), "utf8")) as { scenarios: Scenario[] };
  return manifest.scenarios.map((scenario) => ({ ...scenario, path: join(FIXTURE, scenario.path) }));
}

async function main(): Promise<void> {
  const resources = (process as unknown as { resourcesPath?: string }).resourcesPath;
  if (!resources) {
    throw new Error("run this under Postman's Electron: ELECTRON_RUN_AS_NODE=1 <Postman.app>/Contents/MacOS/Postman");
  }
  const version = postmanVersion(resources);
  const port = await freePort();
  const worker = fork(join(resources, "app.asar", WORKER), [], {
    stdio: ["pipe", "pipe", "pipe", "ipc"],
    execArgv: [],
  });
  worker.stdout?.resume();
  worker.stderr?.resume();
  const replies = new Map<number, (message: WorkerMessage) => void>();
  worker.on("message", (message: WorkerMessage) => {
    if (typeof message.id === "number") {
      replies.get(message.id)?.(message);
    }
  });
  const ask = (id: number, type: string, payload: unknown): Promise<WorkerMessage> =>
    new Promise((done, fail) => {
      const timer = setTimeout(() => fail(new Error(`the worker did not answer ${type}`)), START_TIMEOUT_MS);
      replies.set(id, (message) => {
        clearTimeout(timer);
        done(message);
      });
      worker.send({ id, type, payload });
    });

  try {
    const started = await ask(START_ID, "start", {
      handlerPath: join(FIXTURE, "default.js"),
      port,
      scenarios: scenarios(),
      honorHeader: true,
      enableSession: false,
    });
    const told = JSON.stringify(started);
    if (!told.includes(`${port}`)) {
      throw new Error(`the worker did not start: ${told}`);
    }
    const lines: string[] = [];
    for (const each of CASES) {
      const response = await fetch(`http://127.0.0.1:${port}${each.path}`, {
        method: each.method,
        headers: each.headers,
        body: each.body,
      });
      const headers: Record<string, string> = {};
      response.headers.forEach((value, key) => {
        if (!TRANSPORT_HEADERS.has(key)) {
          headers[key] = value;
        }
      });
      lines.push(
        JSON.stringify({
          case: each.name,
          method: each.method,
          path: each.path,
          headers: each.headers ?? {},
          body: each.body ?? null,
          status: response.status,
          responseHeaders: headers,
          responseBody: await response.text(),
        }),
      );
    }
    mkdirSync(OUT_DIR, { recursive: true });
    const out = join(OUT_DIR, `postman-${version}.jsonl`);
    writeFileSync(out, `${lines.join("\n")}\n`);
    console.log(`${CASES.length} answers of Postman ${version} written to ${out}`);
  } finally {
    worker.send({ id: SHUTDOWN_ID, type: "shutdown" });
    setTimeout(() => worker.kill(), 500).unref();
  }
}

main().catch((error: unknown) => {
  console.error(error);
  process.exitCode = 1;
});
