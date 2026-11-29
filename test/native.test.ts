/**
 * The Rust ports and their loader (ADR 062).
 *
 * `rust-anything diff` proves the port against cases recorded from the TypeScript; this file proves
 * the seam around it — that every caller gets the same header and the same error class through
 * `readHeader` as through the TypeScript, and that a missing build degrades instead of failing.
 * The comparison is skipped when this checkout has no build (`bun run native`), which is the
 * fallback working as intended rather than a gap: then `readHeader` is the TypeScript.
 */
import { readdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PremanError } from "@preman/core/errors.js";
import { describeNative, loadNative, NATIVE_ENV } from "@preman/core/native/load.js";
import { readHeader, readRequestHeader } from "@preman/core/workspace/collections.js";
import { FIXTURE_HTTP_WS, FIXTURE_WS, FIXTURES_DIR } from "./helpers.js";

const REQUEST_SUFFIX = ".request.yaml";
/** The port's own corpus: invalid YAML, duplicate keys, tags, aliases, BOMs, bytes that are not UTF-8. */
const PORT_FIXTURES = resolve(FIXTURES_DIR, "..", "..", "crates", "preman-read-request-header", "fixtures");
const MISSING_CRATE = "no-such-port-rs";
const portLoaded = readHeader !== readRequestHeader;

function requestFiles(dir: string): string[] {
  return readdirSync(dir, { recursive: true, encoding: "utf8" })
    .filter((path) => path.endsWith(REQUEST_SUFFIX))
    .map((path) => join(dir, path));
}

function outcome(read: (path: string) => unknown, path: string): { value?: unknown; error?: unknown } {
  try {
    return { value: read(path) };
  } catch (error) {
    return { error };
  }
}

describe("loadNative", () => {
  const previous = process.env[NATIVE_ENV];
  afterEach(() => {
    if (previous === undefined) delete process.env[NATIVE_ENV];
    else process.env[NATIVE_ENV] = previous;
  });

  it("givenNativeOff_whenLoading_thenTypeScriptAndSaysWhy", () => {
    process.env[NATIVE_ENV] = "off";
    expect(loadNative(MISSING_CRATE)).toBeUndefined();
    expect(describeNative()).toContain(`${MISSING_CRATE}: TypeScript (${NATIVE_ENV}=off)`);
  });

  it("givenNoBuild_whenLoading_thenTypeScriptAndSaysWhy", () => {
    delete process.env[NATIVE_ENV];
    expect(loadNative(MISSING_CRATE)).toBeUndefined();
    expect(describeNative().find((line) => line.startsWith(`${MISSING_CRATE}:`))).toMatch(/TypeScript \(no build for/);
  });

  it("givenNoBuild_whenRequired_thenPremanErrorNamesWhereItLooked", () => {
    process.env[NATIVE_ENV] = "require";
    let thrown: unknown;
    try {
      loadNative(MISSING_CRATE);
    } catch (error) {
      thrown = error;
    }
    expect(thrown).toBeInstanceOf(PremanError);
    const details = (thrown as PremanError).details;
    expect(details.filter((line) => line.startsWith("not found:"))).toHaveLength(2);
    expect(details.at(-1)).toContain("bun run native");
  });
});

describe.skipIf(!portLoaded)("readHeader through the Rust port", () => {
  const files = [...requestFiles(FIXTURE_WS), ...requestFiles(FIXTURE_HTTP_WS), ...requestFiles(PORT_FIXTURES)];

  it("givenEveryFixture_whenRead_thenSameHeaderOrSameErrorClassAsTypeScript", () => {
    // The TypeScript reports unresolved tags through `process.emitWarning`; the port has no such channel.
    vi.spyOn(process, "emitWarning").mockImplementation(() => undefined);
    expect(files.length).toBeGreaterThan(50);
    for (const file of files) {
      const expected = outcome(readRequestHeader, file);
      const actual = outcome(readHeader, file);
      if (expected.error === undefined) {
        expect(actual, file).toEqual(expected);
      } else {
        expect(actual.error, file).toBeInstanceOf(PremanError);
      }
    }
  });

  it("givenMissingFile_whenRead_thenSamePremanErrorMessage", () => {
    const missing = join(FIXTURE_WS, "missing.request.yaml");
    const expected = outcome(readRequestHeader, missing).error as PremanError;
    const actual = outcome(readHeader, missing).error;
    expect(actual).toBeInstanceOf(PremanError);
    expect((actual as PremanError).message).toBe(expected.message);
    expect((actual as PremanError).exitCode).toBe(expected.exitCode);
  });
});
