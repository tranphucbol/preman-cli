// Writes the catalogs the Rust protocol crate is checked against: what `buildCatalog` returns for
// the committed fixture workspace and for a small generated one. Run by hand after the catalog
// shape changes; the crate's tests then say whether the serde types still read and write it.
//   node --import ./rust/ts-source.mjs crates/preman-protocol/scripts/fixtures.ts
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { parse } from "yaml";
import { buildCatalog } from "@preman/core/api/catalog.js";
import { writeBigWorkspace } from "../../../tests/support/big-workspace.ts";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPOSITORY = join(HERE, "..", "..", "..", "..");
const OUT = join(HERE, "..", "fixtures");
/** Absolute paths differ per machine and per temp directory; the crate substitutes them back. */
const ROOT_PLACEHOLDER = "/workspace";
/** Small enough to commit, big enough to have every level and both protocols. */
const BIG_SAMPLE_REQUESTS = 120;

async function snapshot(root: string, name: string): Promise<void> {
  const catalog = await buildCatalog(root);
  const text = JSON.stringify(catalog).split(root).join(ROOT_PLACEHOLDER);
  writeFileSync(join(OUT, name), `${text}\n`);
}

/**
 * Every request of a workspace as `read-node` answers it (`host.ts`'s `readNode`): the file's
 * text and `yaml`'s parse of it. One `NodeDocument` per line; the shell serves them as the sample
 * requests the editor opens.
 */
async function documents(root: string, name: string): Promise<void> {
  const catalog = await buildCatalog(root);
  const lines = catalog.nodes
    .filter((node) => node.kind === "request")
    .map((node) => {
      const text = readFileSync(node.file, "utf8");
      const document = { nodeId: node.id, file: node.file, kind: "request", text, data: parse(text) as unknown };
      return JSON.stringify(document).split(root).join(ROOT_PLACEHOLDER);
    });
  writeFileSync(join(OUT, name), `${lines.join("\n")}\n`);
}

await snapshot(join(REPOSITORY, "tests", "fixtures", "ws"), "ws.catalog.json");
await snapshot(join(REPOSITORY, "tests", "fixtures", "http-ws"), "http-ws.catalog.json");
await documents(join(REPOSITORY, "tests", "fixtures", "ws"), "ws.documents.jsonl");
await documents(join(REPOSITORY, "tests", "fixtures", "http-ws"), "http-ws.documents.jsonl");
const big = writeBigWorkspace(BIG_SAMPLE_REQUESTS);
try {
  await snapshot(big.root, "big.catalog.json");
} finally {
  big.cleanup();
}
