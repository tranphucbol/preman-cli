// The same app against a real workspace: a throwaway copy of tests/fixtures/ws, opened by the app's
// engine host through PREMAN_WORKSPACE. A `kafka-` spec gets tests/fixtures/kafka-ws instead, its
// brokers pointed at a fake broker started for it (kafka.ts); a `grpc-` spec gets a copy with
// requests on a fake gRPC server (grpc.ts); a `sql-` spec gets tests/fixtures/sql-ws (sql.ts). Every spec under `live/` writes to that copy and reads the
// bytes back from disk, so each spec file gets its own copy, with its own app and profile.
import { cpSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { GRPC_AUTHORITY_ENV, REFUSING_AUTHORITY_ENV, grpcWorkspace, wantsGrpc, wantsRefusal } from "./grpc.js";
import { BROKERS_ENV, kafkaWorkspace, wantsKafka } from "./kafka.js";
import { sqlWorkspace, wantsSql } from "./sql.js";
import { configFor } from "./wdio.conf.js";

const HERE = dirname(fileURLToPath(import.meta.url));
export const FIXTURE = resolve(HERE, "..", "..", "tests", "fixtures", "ws");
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

export const config = configFor(["./live/**/*.e2e.ts"], async (specs): Promise<Record<string, string>> => {
  const shared = { [SHARED_ROOT_ENV]: GIVEN_SHARED_ROOT ?? sharedProtoRoot() };
  if (wantsKafka(specs)) {
    const { workspace, brokers } = await kafkaWorkspace();
    return { ...shared, [WORKSPACE_ENV]: workspace, [BROKERS_ENV]: brokers };
  }
  if (wantsSql(specs)) return { ...shared, [WORKSPACE_ENV]: sqlWorkspace() };
  if (wantsGrpc(specs)) {
    const { workspace, authority, refusingAuthority } = await grpcWorkspace(wantsRefusal(specs));
    const refusing: Record<string, string> = refusingAuthority ? { [REFUSING_AUTHORITY_ENV]: refusingAuthority } : {};
    return { ...shared, [WORKSPACE_ENV]: workspace, [GRPC_AUTHORITY_ENV]: authority, ...refusing };
  }
  return { ...shared, [WORKSPACE_ENV]: GIVEN_WORKSPACE ?? workspaceCopy() };
});
