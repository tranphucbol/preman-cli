// Writes `tests/errors.jsonl`: what the original throws for every recorded function case that
// throws, message, details and exit code, because `rust-anything diff` compares only that a case
// threw. Run from the repository root after `record`:
//
//   PREMAN_NATIVE=off node --import ./rust/ts-source.mjs crates/preman-grpc/record/errors.mjs
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { PremanError } from "@preman/core/errors.js";
import * as original from "./original.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const CRATE = join(HERE, "..");

function revive(value) {
  if (Array.isArray(value)) return value.map(revive);
  if (value === null || typeof value !== "object") return value;
  const keys = Object.keys(value);
  if (keys.length === 1 && keys[0] === "$undefined") return undefined;
  if (keys.length === 1 && keys[0] === "$num") return Number(value.$num);
  if (keys.length === 1 && keys[0] === "$map") return new Map(value.$map.map(revive));
  if (keys.length === 1 && keys[0] === "$set") return new Set(value.$set.map(revive));
  return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, revive(v)]));
}

const encode = (_key, value) => (value === undefined ? { $undefined: true } : value);

const rows = [];
for (const line of readFileSync(join(CRATE, "cases.jsonl"), "utf8").split("\n")) {
  if (line.trim() === "") continue;
  const recorded = JSON.parse(line);
  if (recorded.fn === undefined || !("error" in recorded)) continue;
  try {
    original[recorded.fn](...revive(recorded.args));
    throw new Error(`${recorded.fn} did not throw again for ${line}`);
  } catch (error) {
    const preman = error instanceof PremanError;
    rows.push({
      fn: recorded.fn,
      args: recorded.args,
      error: {
        message: preman ? error.message : `${error.name}: ${error.message}`,
        preman,
        details: preman ? error.details : [],
        exitCode: preman ? error.exitCode : null,
      },
    });
  }
}

writeFileSync(join(CRATE, "tests", "errors.jsonl"), `${rows.map((row) => JSON.stringify(row, encode)).join("\n")}\n`);
console.log(`${rows.length} errors`);
