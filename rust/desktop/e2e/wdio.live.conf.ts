// The same app against a real workspace: a throwaway copy of test/fixtures/ws, opened by the app's
// engine host through PREMAN_WORKSPACE. Every spec under `live/` writes to that copy and reads the
// bytes back from disk, so each spec file gets its own copy, with its own app and profile.
import { cpSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { configFor } from "./wdio.conf.js";

const HERE = dirname(fileURLToPath(import.meta.url));
export const FIXTURE = resolve(HERE, "..", "..", "..", "test", "fixtures", "ws");
export const WORKSPACE_ENV = "PREMAN_WORKSPACE";
const WORKSPACE_PREFIX = "preman-live-";
// The Manage protos overlay reads, and its writes would make, links under the shared proto root:
// a throwaway one, so the suite neither sees nor touches the machine's.
export const SHARED_ROOT_ENV = "PREMAN_SHARED_PROTO_ROOT";
const SHARED_ROOT_PREFIX = "preman-live-protos-";

/** A fresh copy of the fixture workspace. */
export function workspaceCopy(): string {
  const copy = mkdtempSync(join(tmpdir(), WORKSPACE_PREFIX));
  cpSync(FIXTURE, copy, { recursive: true });
  return copy;
}

export function sharedProtoRoot(): string {
  return mkdtempSync(join(tmpdir(), SHARED_ROOT_PREFIX));
}

// Read before the first worker starts: `configFor` then sets both for each spec file's worker.
const GIVEN_WORKSPACE = process.env[WORKSPACE_ENV];
const GIVEN_SHARED_ROOT = process.env[SHARED_ROOT_ENV];

export const config = configFor(["./live/**/*.e2e.ts"], () => ({
  [WORKSPACE_ENV]: GIVEN_WORKSPACE ?? workspaceCopy(),
  [SHARED_ROOT_ENV]: GIVEN_SHARED_ROOT ?? sharedProtoRoot(),
}));
