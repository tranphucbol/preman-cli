// The gRPC streaming specs run against the fake server in crates/preman-grpc-fake (plan 037),
// started as its own process for each spec file. Its authority goes into the requests the spec's
// copy of tests/fixtures/ws gains: one per StreamService method, beside the fixture's own.
import { spawn, type ChildProcess } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { freePort } from "./launch.js";

const HERE = dirname(fileURLToPath(import.meta.url));
const FIXTURE = resolve(HERE, "..", "..", "tests", "fixtures", "ws");
const FAKE_NAME = process.platform === "win32" ? "preman-grpc-fake.exe" : "preman-grpc-fake";
/** Built by `cargo xtask e2e build` beside the app. */
const FAKE_BINARY = process.env.PREMAN_GRPC_FAKE ?? resolve(HERE, "..", "..", "target", "debug", FAKE_NAME);
const WORKSPACE_PREFIX = "preman-live-grpc-";
const SPEC_PREFIX = "grpc-";
const RESOURCES_FILE = join(".postman", "resources.yaml");
const LAST_DECLARED = "    - ../src/main/proto/echo/common.proto\n";
const STREAM_SPEC = "    - ../src/main/proto/echo/streaming.proto\n";
const COLLECTION = join("postman", "collections", "payment");
const STREAM_PROTO = "../../../src/main/proto/echo/streaming.proto";
const STREAM_SERVICE = "test.echo.StreamService";
const READY = /listening on (\S+)/;
const START_TIMEOUT_MS = 30_000;
// After the fixture's own requests, in the order STREAM_REQUESTS lists them.
const FIRST_ORDER = 100;
const ORDER_STEP = 10;
/** The streaming requests a grpc spec's workspace has, by name, with what each sends. */
export const STREAM_REQUESTS = {
  Download: '{\n  "text": "tick"\n}',
  Upload: '[\n  { "text": "a" },\n  { "text": "b" }\n]',
  Chat: '{\n  "text": "hello"\n}',
} as const;
/** The fixture's seven rows, the three streaming requests after them. */
export const GRPC_ROW_COUNT = 10;
/** The fake's authority, for a spec that names it in a field. */
export const GRPC_AUTHORITY_ENV = "PREMAN_GRPC_AUTHORITY";
/** A second fake's authority, one that serves no reflection, for the reflection spec. */
export const REFUSING_AUTHORITY_ENV = "PREMAN_GRPC_REFUSING_AUTHORITY";
const REFLECTION_SPEC_PREFIX = "grpc-reflection";
const NO_REFLECTION = "--no-reflection";

const running: ChildProcess[] = [];
process.once("exit", () => {
  for (const server of running) server.kill();
});

/** Whether a worker's spec files are the gRPC streaming ones, which want the fake server. */
export function wantsGrpc(specs: string[]): boolean {
  return specs.some((spec) => basename(spec).startsWith(SPEC_PREFIX));
}

/** Whether a worker's spec files ask a server for its reflection, refusal included. */
export function wantsRefusal(specs: string[]): boolean {
  return specs.some((spec) => basename(spec).startsWith(REFLECTION_SPEC_PREFIX));
}

/** A fake gRPC server: its `host:port`. */
export async function fakeGrpc(extra: string[] = []): Promise<string> {
  const port = await freePort();
  const server = spawn(FAKE_BINARY, [...extra, String(port)], { stdio: ["ignore", "pipe", "pipe"] });
  running.push(server);
  return new Promise((resolveAuthority, reject) => {
    let output = "";
    const timer = setTimeout(
      () => reject(new Error(`the fake gRPC server never started:\n${output}`)),
      START_TIMEOUT_MS,
    );
    const read = (chunk: Buffer): void => {
      output += chunk.toString("utf8");
      const ready = READY.exec(output);
      if (ready) {
        clearTimeout(timer);
        resolveAuthority(ready[1]);
      }
    };
    server.stdout?.on("data", read);
    server.stderr?.on("data", read);
    server.once("error", (error) => {
      clearTimeout(timer);
      reject(error);
    });
  });
}

function request(name: string, authority: string, message: string, order: number): string {
  const content = message
    .split("\n")
    .map((line) => `    ${line}`)
    .join("\n");
  return [
    "$kind: grpc-request",
    `name: ${name}`,
    `url: "${authority}"`,
    `methodPath: ${STREAM_SERVICE}.${name}`,
    "message:",
    "  content: |-",
    content,
    "settings: {}",
    "schema:",
    "  source: file",
    `  location: ${STREAM_PROTO}`,
    `order: ${order}`,
    "",
  ].join("\n");
}

/**
 * A copy of the fixture workspace with streaming.proto declared and a request per stream method;
 * `refusing` starts a second server, one that serves no reflection.
 */
export async function grpcWorkspace(
  refusing = false,
): Promise<{ workspace: string; authority: string; refusingAuthority?: string }> {
  const workspace = mkdtempSync(join(tmpdir(), WORKSPACE_PREFIX));
  cpSync(FIXTURE, workspace, { recursive: true });
  const authority = await fakeGrpc();
  const refusingAuthority = refusing ? await fakeGrpc([NO_REFLECTION]) : undefined;
  const resources = join(workspace, RESOURCES_FILE);
  writeFileSync(resources, readFileSync(resources, "utf8").replace(LAST_DECLARED, LAST_DECLARED + STREAM_SPEC));
  Object.entries(STREAM_REQUESTS).forEach(([name, message], index) => {
    const file = join(workspace, COLLECTION, `${name}.request.yaml`);
    writeFileSync(file, request(name, authority, message, FIRST_ORDER + index * ORDER_STEP));
  });
  return { workspace, authority, refusingAuthority };
}
