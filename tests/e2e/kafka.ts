// The Kafka specs run against the fake broker in crates/preman-kafka-fake (record 124), started as
// its own process for each spec file: no Docker, no cluster. Its address replaces the fixture
// environment's `kafkaBrokers` in the spec's copy of tests/fixtures/kafka-ws.
import { spawn, type ChildProcess } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { freePort } from "./launch.js";

const HERE = dirname(fileURLToPath(import.meta.url));
export const KAFKA_FIXTURE = resolve(HERE, "..", "..", "tests", "fixtures", "kafka-ws");
const FAKE_NAME = process.platform === "win32" ? "preman-kafka-fake.exe" : "preman-kafka-fake";
/** Built by `cargo xtask e2e build` beside the app. */
const FAKE_BINARY = process.env.PREMAN_KAFKA_FAKE ?? resolve(HERE, "..", "..", "target", "debug", FAKE_NAME);
const WORKSPACE_PREFIX = "preman-live-kafka-";
const SPEC_PREFIX = "kafka-";
const TOPICS = ["orders:3", "payments.created:1"];
const ENVIRONMENT_FILE = join("postman", "environments", "local.environment.yaml");
const FIXTURE_BROKERS = "value: localhost:9092";
const READY = /fake Kafka broker on (\S+)/;
const START_TIMEOUT_MS = 30_000;
/** The address a spec reads to name the broker in a field. */
export const BROKERS_ENV = "PREMAN_KAFKA_BROKERS";

const running: ChildProcess[] = [];
process.once("exit", () => {
  for (const broker of running) broker.kill();
});

/** Whether a worker's spec files are the Kafka ones, which want the Kafka workspace. */
export function wantsKafka(specs: string[]): boolean {
  return specs.some((spec) => basename(spec).startsWith(SPEC_PREFIX));
}

/** A fake broker with the fixture's topics; `extra` adds arguments such as `login=user:password`. */
export async function fakeBroker(extra: string[] = []): Promise<string> {
  const port = await freePort();
  const broker = spawn(FAKE_BINARY, [String(port), ...TOPICS, ...extra], { stdio: ["ignore", "pipe", "pipe"] });
  running.push(broker);
  return new Promise((resolveAddress, reject) => {
    let output = "";
    const timer = setTimeout(() => reject(new Error(`the fake broker never started:\n${output}`)), START_TIMEOUT_MS);
    const read = (chunk: Buffer): void => {
      output += chunk.toString("utf8");
      const ready = READY.exec(output);
      if (ready) {
        clearTimeout(timer);
        resolveAddress(ready[1]);
      }
    };
    broker.stdout?.on("data", read);
    broker.stderr?.on("data", read);
    broker.once("error", (error) => {
      clearTimeout(timer);
      reject(error);
    });
  });
}

/** A copy of the Kafka fixture workspace whose `local` environment names a fresh fake broker. */
export async function kafkaWorkspace(): Promise<{ workspace: string; brokers: string }> {
  const workspace = mkdtempSync(join(tmpdir(), WORKSPACE_PREFIX));
  cpSync(KAFKA_FIXTURE, workspace, { recursive: true });
  const brokers = await fakeBroker();
  const environment = join(workspace, ENVIRONMENT_FILE);
  writeFileSync(environment, readFileSync(environment, "utf8").replace(FIXTURE_BROKERS, `value: ${brokers}`));
  return { workspace, brokers };
}
