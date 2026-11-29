/**
 * The island's token pattern is the engine's, character for character.
 *
 * The island may not reach the engine, so it carries a copy; this reads the Rust constant out of
 * its source and holds the two equal, which is what a shared import would have guaranteed.
 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "bun:test";

import { VARIABLE_TOKEN_SOURCE } from "../src/model/tokenSource.js";

const INTERPOLATE_RS = resolve(import.meta.dir, "../../../../crates/preman-vars/src/interpolate.rs");
const RUST_TOKEN_SOURCE = /pub const TOKEN_SOURCE: &str = r"(.*)";/;

describe("VARIABLE_TOKEN_SOURCE", () => {
  it("givenTheEnginePattern_whenCompared_thenTheIslandCopyIsIdentical", () => {
    const match = RUST_TOKEN_SOURCE.exec(readFileSync(INTERPOLATE_RS, "utf8"));
    expect(match?.[1]).toBe(VARIABLE_TOKEN_SOURCE);
  });
});
