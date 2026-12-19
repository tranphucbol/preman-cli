// The SQL specs run against tests/fixtures/sql-ws, whose `shop` connection is the SQLite file the
// fixture commits (record 131): no server, no Docker. Each spec file gets its own copy, since a
// committed write changes the file.
import { cpSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
export const SQL_FIXTURE = resolve(HERE, "..", "..", "tests", "fixtures", "sql-ws");
const WORKSPACE_PREFIX = "preman-live-sql-";
const SPEC_PREFIX = "sql-";

/** Whether a worker's spec files are the SQL ones, which want the SQL workspace. */
export function wantsSql(specs: string[]): boolean {
  return specs.some((spec) => basename(spec).startsWith(SPEC_PREFIX));
}

/** A fresh copy of the SQL fixture workspace. */
export function sqlWorkspace(): string {
  const workspace = mkdtempSync(join(tmpdir(), WORKSPACE_PREFIX));
  cpSync(SQL_FIXTURE, workspace, { recursive: true });
  return workspace;
}
