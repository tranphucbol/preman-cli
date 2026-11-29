// Writes `tests/errors.jsonl`: the error text of every recorded case that throws. `rust-anything
// diff` compares that a case throws, not what it says, and preman's own messages and details must
// stay byte for byte (RULES.md), so `tests/errors.rs` replays these against the port.
//
//   node --import ./rust/ts-source.mjs crates/preman-workspace/record/errors.mjs
//
// Cases are replayed in `cases.jsonl` order, together with every case that writes, so the scratch
// files and links a failing case expects are there. Paths inside the crate are written as
// `<crate>`, so the file reads the same from any checkout.
import { readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import * as atomic from "@preman/core/workspace/atomic.js";
import * as collections from "@preman/core/workspace/collections.js";
import * as config from "@preman/core/workspace/config.js";
import * as definitions from "@preman/core/workspace/definitions.js";
import * as discover from "@preman/core/workspace/discover.js";
import * as environments from "@preman/core/workspace/environments.js";
import * as links from "@preman/core/workspace/links.js";
import * as paths from "@preman/core/workspace/paths.js";
import * as requestFile from "@preman/core/workspace/request-file.js";
import { PremanError } from "@preman/core/errors.js";

const HERE = dirname(fileURLToPath(import.meta.url));
const CRATE = resolve(HERE, "..");
const WRITES = new Set(["writeFileAtomic", "writeSharedLink", "saveEnvironmentValues"]);
const MODULES = [atomic, collections, config, definitions, discover, environments, links, paths, requestFile];

function revive(_key, value) {
  if (value && typeof value === "object" && !Array.isArray(value)) {
    if (value.$undefined === true) return undefined;
    if (typeof value.$num === "string") return Number(value.$num);
  }
  return value;
}

function lookup(name) {
  for (const module of MODULES) if (typeof module[name] === "function") return module[name];
  throw new Error(`no export ${name}`);
}

const portable = (text) => text.split(CRATE).join("<crate>");

const out = [];
for (const line of readFileSync(join(CRATE, "cases.jsonl"), "utf8").split("\n")) {
  if (!line.trim()) continue;
  const recorded = JSON.parse(line);
  if (!("error" in recorded) && !WRITES.has(recorded.fn)) continue;
  const args = JSON.parse(JSON.stringify(recorded.args), revive);
  let error;
  try {
    lookup(recorded.fn)(...args);
  } catch (caught) {
    error = caught;
  }
  const argsText = portable(JSON.stringify(recorded.args));
  if (error === undefined) {
    out.push(JSON.stringify({ fn: recorded.fn, args: JSON.parse(argsText) }));
    continue;
  }
  const preman = error instanceof PremanError;
  out.push(
    JSON.stringify({
      fn: recorded.fn,
      args: JSON.parse(argsText),
      error: {
        message: portable(String(error.message)),
        preman,
        details: preman ? error.details.map(portable) : [],
        exitCode: preman ? error.exitCode : null,
      },
    }),
  );
}

mkdirSync(join(CRATE, "tests"), { recursive: true });
writeFileSync(join(CRATE, "tests", "errors.jsonl"), out.join("\n") + "\n");
console.log(`${out.length} cases, ${out.filter((l) => l.includes('"error"')).length} errors`);
