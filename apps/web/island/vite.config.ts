/**
 * Builds the two things the Dioxus page loads beside its wasm: `editor.js`, the CodeMirror island
 * as one classic script that sets `window.PremanEditor`, and `shell.css`, `app.css` compiled by
 * Tailwind over the Rust sources.
 *
 * Run by `cargo xtask web` with the repository's own Vite. CodeMirror, Lezer, React and Tailwind
 * are this package's own dependencies; the Electron renderer imports the same modules from here
 * until E4 retires it, and the lockfile gives both the very same copies.
 */
import { resolve } from "node:path";
import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vite";

const WEB_ROOT = import.meta.dirname;
/** `dx` copies `apps/web/public/` to the root of the page, where `Dioxus.toml` links both files. */
const OUT_DIR = resolve(WEB_ROOT, "../public");
/** Tauri's macOS floor is 14.5 (ADR-018), whose WKWebView is Safari 17.5. */
const TARGET = "safari17";

export default defineConfig({
  root: WEB_ROOT,
  plugins: [tailwindcss()],
  // A library build leaves `process.env` alone, and React reads it to pick its build.
  define: { "process.env.NODE_ENV": JSON.stringify("production") },
  build: {
    target: TARGET,
    outDir: OUT_DIR,
    emptyOutDir: true,
    lib: {
      entry: resolve(WEB_ROOT, "src/main.ts"),
      name: "PremanEditor",
      formats: ["iife"],
      fileName: () => "editor.js",
      cssFileName: "shell",
    },
  },
  logLevel: "warn",
});
