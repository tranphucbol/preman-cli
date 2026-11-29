// The TypeScript side of `examples/bench.rs`: the same calls on the same fixtures, best of five.
// Run: PREMAN_NATIVE=off node --no-warnings --experimental-transform-types --import ./rust/ts-source.mjs crates/preman-api/record/bench.mjs
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { copySelection } from "@preman/core/api/command.js";
import { planImport } from "@preman/core/api/import.js";
import { describeWorkspace } from "@preman/core/api/inspect.js";
import { lintWorkspace } from "@preman/core/api/lint.js";
import { ProtoCache } from "@preman/core/api/protos.js";

const REPO = resolve(import.meta.dirname, "../../..");
const WS = `${REPO}/test/fixtures/ws`;
const HTTP_WS = `${REPO}/test/fixtures/http-ws`;
const ROUNDS = 5;
/** Every pasted text the import recording plans, curl and grpcurl alike. */
const TEXTS = readFileSync(resolve(import.meta.dirname, "../tests/recorded/import.jsonl"), "utf8")
  .split("\n")
  .filter(Boolean)
  .map((line) => JSON.parse(line).call)
  .filter((call) => call.fn === "planImport")
  .map((call) => call.args[1]);

function bench(name, iterations, fn) {
  for (let i = 0; i < iterations; i++) fn();
  let best = Infinity;
  for (let round = 0; round < ROUNDS; round++) {
    const start = process.hrtime.bigint();
    for (let i = 0; i < iterations; i++) fn();
    best = Math.min(best, Number(process.hrtime.bigint() - start) / iterations);
  }
  console.log(`${name.padEnd(28)} ${(best / 1000).toFixed(1).padStart(10)} µs`);
}

bench("lintWorkspace(ws)", 200, () => lintWorkspace(WS));
bench("describeWorkspace(ws)", 200, () => describeWorkspace(WS));
bench(`planImport(x${TEXTS.length})`, 20, () => {
  for (const text of TEXTS) {
    try {
      planImport({ root: WS, text });
    } catch {
      // refusals are part of the workload
    }
  }
});
bench("copySelection(admin/Login)", 200, () => copySelection({
    dir: HTTP_WS,
    selector: "admin/Login",
    env: "QC",
    tlsCerts: {},
    certBaseDir: HTTP_WS,
    vars: { http_url: "http://127.0.0.1:8080", token: "tok-123" },
    insecureFileRead: false,
  }));
bench("ProtoCache.index (cold)", 20, () => new ProtoCache(WS).index());
