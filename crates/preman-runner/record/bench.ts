// runSelection timed in TypeScript and in Rust against the same Node test server, per-run medians.
//   (cd crates/preman-runner && cargo build --release --example bench)
//   PREMAN_NATIVE=off node --import ./rust/ts-source.mjs crates/preman-runner/record/bench.ts [rounds]
import { execFile } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { runSelection, type RunSelectionArgs } from "@preman/core/api/run.js";
import { FIXTURE_HTTP_WS, HTTP_TOKEN, startHttpServer } from "../../../test/helpers.ts";

const HERE = dirname(fileURLToPath(import.meta.url));
const BENCH = join(HERE, "..", "target", "release", "examples", "bench");
const TIMEOUT_MS = 5_000;
const DEFAULT_ROUNDS = 30;
const MS_PER_NS = 1e-6;

const rounds = Number(process.argv[2] ?? DEFAULT_ROUNDS);
const http = await startHttpServer();

function args(selector: string): RunSelectionArgs {
  return {
    dir: FIXTURE_HTTP_WS,
    selector,
    env: "QC",
    url: undefined,
    tls: undefined,
    tlsCerts: {},
    certBaseDir: FIXTURE_HTTP_WS,
    timeoutMs: TIMEOUT_MS,
    runTimeoutMs: 0,
    scriptTimeoutMs: TIMEOUT_MS,
    iterationCount: undefined,
    iterationData: undefined,
    delayRequestMs: 0,
    vars: { http_url: http.origin, token: HTTP_TOKEN },
    save: false,
    preferDescriptor: false,
    bail: false,
    workingDir: undefined,
    insecureFileRead: false,
    safeEval: false,
  };
}

async function time(selector: string): Promise<number> {
  const samples: number[] = [];
  for (let round = 0; round < rounds; round += 1) {
    const started = process.hrtime.bigint();
    await runSelection(args(selector));
    samples.push(Number(process.hrtime.bigint() - started) * MS_PER_NS);
  }
  samples.sort((a, b) => a - b);
  return samples[Math.floor(samples.length / 2)]!;
}

try {
  const ts = { single: await time("admin/Profile"), group: await time("admin") };
  // The Rust side dials this process's server, so it must not block this event loop.
  const output = await new Promise<string>((resolve, reject) => {
    execFile(BENCH, [FIXTURE_HTTP_WS, http.origin, String(rounds)], (error, stdout) =>
      error ? reject(error) : resolve(stdout),
    );
  });
  const rust = JSON.parse(output) as { single: number; group: number; warmSingle: number; warmGroup: number };
  console.log(JSON.stringify({ rounds, ts, rust }));
} finally {
  await http.close();
}
