// The recording's `--db-reset`: make sure the fixture servers of this version are up, then
// clear what they have seen, so the case's `--db-dump` shows only its own requests.
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { openSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { PORTS } from "./ports.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const VERSION = createHash("sha256")
  .update(readFileSync(join(here, "serve.mjs")))
  .update(readFileSync(join(here, "ports.mjs")))
  .digest("hex")
  .slice(0, 16);
const START_TIMEOUT_MS = 15_000;
const POLL_MS = 50;

async function reset() {
  try {
    const response = await fetch(`http://127.0.0.1:${PORTS.control}/reset?v=${VERSION}`, { method: "POST" });
    if (response.status === 409) return "stale";
    return response.ok ? "ok" : "down";
  } catch {
    return "down";
  }
}

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

let state = await reset();
if (state !== "ok") {
  // A stale server exits on its own once it has answered 409; wait for its ports to free up.
  if (state === "stale") await sleep(300);
  const out = openSync(join(tmpdir(), "preman-fixture-servers.log"), "a");
  const child = spawn(process.execPath, [join(here, "serve.mjs")], { detached: true, stdio: ["ignore", out, out] });
  child.unref();
  const deadline = Date.now() + START_TIMEOUT_MS;
  while ((state = await reset()) !== "ok") {
    if (Date.now() > deadline) {
      process.stderr.write(`fixture servers did not start; see ${join(tmpdir(), "preman-fixture-servers.log")}\n`);
      process.exit(1);
    }
    await sleep(POLL_MS);
  }
}
