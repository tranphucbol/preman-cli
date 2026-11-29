/**
 * Builds the Rust ports under `crates/` into `crates/<crate>/prebuilt/<platform>-<arch>/`.
 *
 *   bun run native                               # this machine
 *   bun run native --target x86_64-apple-darwin  # another one, via `rustup target add` first
 *
 * Each output directory is self-contained — the generated `index.cjs` and the `.node` it requires —
 * because that pair is what `src/native/load.ts` loads from source and what `vite.native.ts` copies
 * beside a bundle. Run by hand and by the release workflow, never by `bun run build`: a build that
 * needed Rust would shut out every contributor without it, and the TypeScript answers the same.
 */
import { spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync } from "node:fs";
import { join, resolve } from "node:path";

const REPO_ROOT = resolve(import.meta.dirname, "..", "..", "..");
const CRATES_DIR = join(REPO_ROOT, "crates");
/** The one Cargo workspace's output (ADR-066 in `rust/DECISIONS.md`). */
const TARGET_DIR = join(REPO_ROOT, "target");
/** Every crate a core module loads with `loadNative`, and the library name Cargo builds it as. */
const CRATES: Record<string, string> = {
  "preman-read-request-header": "read_request_header_rs",
};
const ENTRY_FILE = "index.cjs";
const PREBUILT_DIR = "prebuilt";
const TARGET_FLAG = "--target";
/** Rust's triples, in Node's `${process.platform}-${process.arch}` names that `load.ts` looks for. */
const PLATFORM_BY_TRIPLE: Record<string, string> = {
  "aarch64-apple-darwin": "darwin-arm64",
  "x86_64-apple-darwin": "darwin-x64",
  "aarch64-unknown-linux-gnu": "linux-arm64",
  "x86_64-unknown-linux-gnu": "linux-x64",
  "aarch64-pc-windows-msvc": "win32-arm64",
  "x86_64-pc-windows-msvc": "win32-x64",
};
/** What Cargo names a `cdylib` on each platform; Node only loads it once it ends in `.node`. */
const LIBRARY_FILE: Record<string, (lib: string) => string> = {
  darwin: (lib) => `lib${lib}.dylib`,
  linux: (lib) => `lib${lib}.so`,
  win32: (lib) => `${lib}.dll`,
};

function fail(message: string): never {
  console.error(`native: ${message}`);
  process.exit(1);
}

function targetTriple(argv: readonly string[]): string | undefined {
  const at = argv.indexOf(TARGET_FLAG);
  if (at === -1) return undefined;
  const triple = argv[at + 1];
  if (triple === undefined) fail(`${TARGET_FLAG} needs a Rust target triple`);
  return triple;
}

const triple = targetTriple(process.argv.slice(2));
const platformKey = triple === undefined ? `${process.platform}-${process.arch}` : PLATFORM_BY_TRIPLE[triple];
if (platformKey === undefined) {
  fail(`no platform name for ${triple}; add it to PLATFORM_BY_TRIPLE (${Object.keys(PLATFORM_BY_TRIPLE).join(", ")})`);
}
const libraryFile = LIBRARY_FILE[platformKey.split("-")[0] ?? ""];
if (libraryFile === undefined) fail(`cannot name the library Cargo builds for ${platformKey}`);

for (const [crate, lib] of Object.entries(CRATES)) {
  const crateDir = join(CRATES_DIR, crate);
  const cargoArgs = ["build", "--release", "--manifest-path", join(REPO_ROOT, "Cargo.toml"), "-p", crate];
  if (triple !== undefined) cargoArgs.push(TARGET_FLAG, triple);

  const cargo = spawnSync("cargo", cargoArgs, { stdio: "inherit" });
  if (cargo.error !== undefined) fail(`cargo did not start (${cargo.error.message}); install Rust with rustup`);
  if (cargo.status !== 0) fail(`cargo build failed for ${crate}`);

  const built = join(TARGET_DIR, ...(triple === undefined ? [] : [triple]), "release", libraryFile(lib));
  if (!existsSync(built)) fail(`cargo reported success but ${built} is missing`);

  const outDir = join(crateDir, PREBUILT_DIR, platformKey);
  mkdirSync(outDir, { recursive: true });
  copyFileSync(join(crateDir, ENTRY_FILE), join(outDir, ENTRY_FILE));
  copyFileSync(built, join(outDir, `${lib}.node`));
  console.log(`native: ${crate} -> ${outDir}`);
}
