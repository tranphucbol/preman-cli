// The performance gate (`docs/performance.md`, Rust desktop): the in-page budgets the default suite
// already holds against the sample catalog, plus `perf/`, which starts apps of its own and times
// what only a whole process shows: spawn to first row, a 5000-request workspace, idle memory and
// what the app weighs on disk.
//
// Gated twice, like `test/renderer/perf.app.test.ts`: PREMAN_TAURI_APP=1 to launch anything and
// PREMAN_PERF=1 to run this, since it wants a release build (`cargo xtask perf` makes one and sets
// PREMAN_TAURI_BINARY to it) and launches the app a dozen times. A debug build's numbers say
// nothing about the shipped one.
import { configFor } from "./wdio.conf.js";

const PERF_ENABLED = process.env.PREMAN_PERF === "1";
const SAMPLE_ENV = "PREMAN_SAMPLE_CATALOG";
const DEFAULT_SAMPLE = "ws";

if (!PERF_ENABLED) {
  console.log("Tauri perf tests skipped: set PREMAN_PERF=1 (cargo xtask perf does).");
  process.exit(0);
}

export const config = configFor(["./specs/perf.e2e.ts", "./specs/editor-perf.e2e.ts", "./perf/**/*.e2e.ts"], () => ({
  [SAMPLE_ENV]: process.env[SAMPLE_ENV] ?? DEFAULT_SAMPLE,
}));
