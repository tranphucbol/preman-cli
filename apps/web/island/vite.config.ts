/**
 * Builds the two things the Dioxus page loads beside its wasm: `editor.js`, the CodeMirror island
 * as one classic script that sets `window.PremanEditor`, and `shell.css`, `app.css` compiled by
 * Tailwind over the Rust sources.
 *
 * Run by the repository's own Vite (`node_modules/.bin/vite build -c rust/desktop/web/vite.config.ts`).
 * CodeMirror, Lezer and Tailwind are dependencies of `@preman/desktop` and are resolved from there,
 * so the island and the Electron renderer bundle the very same modules.
 */
import { createRequire } from "node:module";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { defineConfig, type PluginOption } from "vite";

const WEB_ROOT = import.meta.dirname;
const REPO_ROOT = resolve(WEB_ROOT, "../../..");
const DESKTOP_ROOT = resolve(REPO_ROOT, "packages/desktop");
/** Where the island's own bare imports are resolved from, so they find `@preman/desktop`'s copies. */
const DESKTOP_IMPORTER = resolve(DESKTOP_ROOT, "src/renderer/main.tsx");
const DESKTOP_PACKAGES = /^(@codemirror\/|@lezer\/|react$|react-dom(\/|$))/;
/** `dx` copies `ui/public/` to the root of the page, where `Dioxus.toml` links both files. */
const OUT_DIR = resolve(WEB_ROOT, "../ui/public");
/** Tauri's macOS floor is 14.5 (ADR-018), whose WKWebView is Safari 17.5. */
const TARGET = "safari17";

const requireFromDesktop = createRequire(resolve(DESKTOP_ROOT, "package.json"));
const tailwindEntry = requireFromDesktop.resolve("@tailwindcss/vite");
const { default: tailwindcss } = (await import(pathToFileURL(tailwindEntry).href)) as {
  default: () => PluginOption;
};

export default defineConfig({
  root: WEB_ROOT,
  plugins: [
    {
      name: "preman-desktop-packages",
      enforce: "pre",
      resolveId(source, importer, options) {
        if (importer === undefined || !importer.startsWith(WEB_ROOT) || !DESKTOP_PACKAGES.test(source)) return null;
        return this.resolve(source, DESKTOP_IMPORTER, { ...options, skipSelf: true });
      },
    },
    tailwindcss(),
  ],
  resolve: {
    alias: [
      { find: /^@preman\/desktop\/(.*)$/, replacement: `${resolve(DESKTOP_ROOT, "src")}/$1` },
      { find: /^@preman\/core\/(.*)$/, replacement: `${resolve(REPO_ROOT, "packages/core/src")}/$1` },
    ],
  },
  // A library build leaves `process.env` alone, and React reads it to pick its build.
  define: { "process.env.NODE_ENV": JSON.stringify("production") },
  build: {
    target: TARGET,
    outDir: OUT_DIR,
    emptyOutDir: true,
    lib: {
      entry: resolve(WEB_ROOT, "island/main.ts"),
      name: "PremanEditor",
      formats: ["iife"],
      fileName: () => "editor.js",
      cssFileName: "shell",
    },
  },
  logLevel: "warn",
});
