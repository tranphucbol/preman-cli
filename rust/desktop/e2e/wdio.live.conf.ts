// The same app against a real workspace: a throwaway copy of test/fixtures/ws, opened by core-api-rs's
// engine host through PREMAN_WORKSPACE. Every spec under `live/` writes to that copy and reads the
// bytes back from disk, so this suite never shares an app with the sample-catalog specs.
import { cpSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { config as sample } from "./wdio.conf.js";

const HERE = dirname(fileURLToPath(import.meta.url));
const FIXTURE = resolve(HERE, "..", "..", "..", "test", "fixtures", "ws");
const WORKSPACE_ENV = "PREMAN_WORKSPACE";
const WORKSPACE_PREFIX = "preman-live-";
// The Manage protos overlay reads, and its writes would make, links under the shared proto root:
// a throwaway one, so the suite neither sees nor touches the machine's.
const SHARED_ROOT_ENV = "PREMAN_SHARED_PROTO_ROOT";
const SHARED_ROOT_PREFIX = "preman-live-protos-";

// The worker re-imports this file and inherits the launcher's variables, so there is one copy.
if (process.env[WORKSPACE_ENV] === undefined) {
  const copy = mkdtempSync(join(tmpdir(), WORKSPACE_PREFIX));
  cpSync(FIXTURE, copy, { recursive: true });
  process.env[WORKSPACE_ENV] = copy;
}
if (process.env[SHARED_ROOT_ENV] === undefined) {
  process.env[SHARED_ROOT_ENV] = mkdtempSync(join(tmpdir(), SHARED_ROOT_PREFIX));
}

export const config: WebdriverIO.Config = { ...sample, specs: ["./live/**/*.e2e.ts"] };
