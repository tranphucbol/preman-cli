// Bundles the frontend half of `@wdio/tauri-plugin` into one classic script. The `e2e` build of the
// shell injects it as an initialization script (`apps/desktop/src/window.rs`), so the page itself never
// imports test code and a release build never carries it.
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";

const HERE = dirname(fileURLToPath(import.meta.url));

export default defineConfig({
  root: HERE,
  logLevel: "warn",
  build: {
    target: "safari17",
    outDir: resolve(HERE, "../../apps/desktop/e2e/generated"),
    emptyOutDir: true,
    minify: false,
    lib: {
      entry: resolve(HERE, "node_modules/@wdio/tauri-plugin/dist-js/index.js"),
      name: "WdioTauriPlugin",
      formats: ["iife"],
      fileName: () => "wdio-plugin.js",
    },
  },
});
