import { existsSync } from "node:fs";
import { createRequire } from "node:module";
import { arch, platform } from "node:os";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { PremanError } from "@preman/core/errors.js";

/** `off` keeps every unit in TypeScript; `require` makes a unit that cannot load an error. */
export const NATIVE_ENV = "PREMAN_NATIVE";
const MODE_OFF = "off";
const MODE_REQUIRE = "require";
/** The JS side `rust-anything` generates for a crate: argument and result codecs around the `.node`. */
const ENTRY_FILE = "index.cjs";
/** Where `packages/core/scripts/native.ts` writes a build, one directory per platform. */
const PREBUILT_DIR = "prebuilt";
/** Where `packages/core/vite.native.ts` copies those builds beside a bundle. */
const BUNDLED_DIR = "native";
const CRATES_DIR = "crates";
/** Node's own names, which is what the build script and the Vite plugin name directories after. */
const PLATFORM_KEY = `${platform()}-${arch()}`;

/**
 * Where a crate's build sits relative to *this module*, in each context that runs it — the same
 * arrangement as `bundledProtoRoot`. Source (`src/native/load.ts`) climbs to the repository root;
 * both bundles are one flat file with `native/` emitted beside them.
 */
function candidatePaths(crate: string): string[] {
  const here = dirname(fileURLToPath(import.meta.url));
  return [
    resolve(here, "..", "..", "..", "..", CRATES_DIR, crate, PREBUILT_DIR, PLATFORM_KEY, ENTRY_FILE),
    resolve(here, BUNDLED_DIR, crate, PLATFORM_KEY, ENTRY_FILE),
  ];
}

/** One line per crate a process asked for, for a log that has to say which code answered. */
const outcomes = new Map<string, string>();

function causeOf(cause: unknown): string {
  return cause instanceof Error ? cause.message : String(cause);
}

/**
 * A Rust port of a core function, or `undefined` when this process should run the TypeScript.
 *
 * Optional by design (ADR 062): a contributor without a Rust toolchain, a platform no release
 * built for, and a libc the build does not match all get the TypeScript the port was recorded
 * against, which answers the same. A build that exists but fails to load is reported, not
 * swallowed — through {@link describeNative}, and as an error under `PREMAN_NATIVE=require`.
 */
export function loadNative<T>(crate: string): T | undefined {
  const mode = process.env[NATIVE_ENV];
  if (mode === MODE_OFF) {
    outcomes.set(crate, `${crate}: TypeScript (${NATIVE_ENV}=${MODE_OFF})`);
    return undefined;
  }

  const failures: string[] = [];
  for (const path of candidatePaths(crate)) {
    if (!existsSync(path)) continue;
    try {
      const loaded = createRequire(path)(path) as T;
      outcomes.set(crate, `${crate}: Rust (${path})`);
      return loaded;
    } catch (cause) {
      failures.push(`${path}: ${causeOf(cause)}`);
    }
  }

  const reason = failures.length > 0 ? failures.join("; ") : `no build for ${PLATFORM_KEY}`;
  if (mode === MODE_REQUIRE) {
    throw new PremanError(`the Rust build of ${crate} did not load`, {
      details: [
        ...(failures.length > 0 ? failures : candidatePaths(crate).map((path) => `not found: ${path}`)),
        `build it with \`bun run native\`, or unset ${NATIVE_ENV} to run the TypeScript`,
      ],
    });
  }
  outcomes.set(crate, `${crate}: TypeScript (${reason})`);
  return undefined;
}

/** Which code answers for each Rust port this process has loaded or declined, one line each. */
export function describeNative(): string[] {
  return [...outcomes.values()];
}
