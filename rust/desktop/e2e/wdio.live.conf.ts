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

// The worker re-imports this file and inherits the launcher's variable, so there is one copy.
if (process.env[WORKSPACE_ENV] === undefined) {
  const copy = mkdtempSync(join(tmpdir(), WORKSPACE_PREFIX));
  cpSync(FIXTURE, copy, { recursive: true });
  process.env[WORKSPACE_ENV] = copy;
}

export const config: WebdriverIO.Config = { ...sample, specs: ["./live/**/*.e2e.ts"] };
