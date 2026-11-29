import { existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import { join, resolve } from "node:path";
import type { Plugin } from "vite";

const CRATES_ROOT = resolve(import.meta.dirname, "..", "..", "crates");
const PREBUILT_DIR = "prebuilt";
/** The directory beside the bundle that `src/native/load.ts` looks in. */
const BUNDLED_DIR = "native";
const PLUGIN_NAME = "preman-native-ports";
/** Emitted names are POSIX regardless of host; `load.ts` joins them back per-platform. */
const POSIX_SEP = "/";

function directoriesIn(dir: string): string[] {
  if (!existsSync(dir)) return [];
  return readdirSync(dir).filter((entry) => statSync(join(dir, entry)).isDirectory());
}

/**
 * Copies every Rust port built by `scripts/native.ts` beside the bundle it is building, as
 * `native/<crate>/<platform>-<arch>/`.
 *
 * A `.node` is a shared library, so like the vendored protos it cannot be inlined. Every platform
 * that was built is copied: the release workflow gathers one build per platform before the npm
 * bundle, so one package answers every machine. A build with none copies nothing and the bundle
 * runs the TypeScript, which is the whole fallback (ADR 062).
 */
export function nativePorts(): Plugin {
  return {
    name: PLUGIN_NAME,
    generateBundle() {
      for (const crate of directoriesIn(CRATES_ROOT)) {
        const prebuilt = join(CRATES_ROOT, crate, PREBUILT_DIR);
        for (const platform of directoriesIn(prebuilt)) {
          for (const file of readdirSync(join(prebuilt, platform))) {
            this.emitFile({
              type: "asset",
              fileName: [BUNDLED_DIR, crate, platform, file].join(POSIX_SEP),
              source: readFileSync(join(prebuilt, platform, file)),
            });
          }
        }
      }
    },
  };
}
