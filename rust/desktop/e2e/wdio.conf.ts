// Drives the built Tauri shell through the WebDriver server `tauri-plugin-wdio-webdriver` embeds in
// it (ADR-019). The binary must be built with `--features e2e`; a release build has no such port.
//
// Gated like the Electron app tests: nothing launches unless PREMAN_TAURI_APP=1, which the root
// `tauri:test` script sets after building the app.
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const APP_TESTS_ENABLED = process.env.PREMAN_TAURI_APP === "1";
const HERE = dirname(fileURLToPath(import.meta.url));
const BINARY_NAME = process.platform === "win32" ? "preman.exe" : "preman";
const DEFAULT_BINARY = resolve(HERE, "..", "target", "debug", BINARY_NAME);
const PROFILE_ENV = "PREMAN_PROFILE_DIR";
const PROFILE_PREFIX = "preman-tauri-";
const SAMPLE_ENV = "PREMAN_SAMPLE_CATALOG";
const DEFAULT_SAMPLE = "ws";
const LAUNCH_TIMEOUT_MS = 60_000;
const SPEC_TIMEOUT_MS = 60_000;
const HIDDEN_PAGE_CSS = "*, *::before, *::after { transition: none !important; }";

if (!APP_TESTS_ENABLED) {
  console.log("Tauri app tests skipped: set PREMAN_TAURI_APP=1 (bun run tauri:test does).");
  process.exit(0);
}

// The worker re-imports this file, so only the launcher makes the throwaway profile; the app the
// service spawns inherits the variable and never reads or writes the user's own state.
process.env[PROFILE_ENV] ??= mkdtempSync(join(tmpdir(), PROFILE_PREFIX));
// The shell has no engine yet: it shows the catalog of the committed fixture workspace, and a spec
// switches to another sample with the e2e-only `e2e_load_sample` command.
process.env[SAMPLE_ENV] ??= DEFAULT_SAMPLE;

export const config: WebdriverIO.Config = {
  runner: "local",
  specs: ["./specs/**/*.e2e.ts"],
  maxInstances: 1,
  capabilities: [
    {
      browserName: "tauri",
      "tauri:options": {
        application: process.env.PREMAN_TAURI_BINARY ?? DEFAULT_BINARY,
      },
    } as WebdriverIO.Capabilities,
  ],
  services: [["@wdio/tauri-service", { driverProvider: "embedded", startTimeout: LAUNCH_TIMEOUT_MS }]],
  framework: "mocha",
  mochaOpts: { ui: "bdd", timeout: SPEC_TIMEOUT_MS },
  reporters: ["spec"],
  logLevel: "warn",
  waitforTimeout: 10_000,
  // A hidden page (a locked screen, an occluded window) runs no transitions, so every menu and
  // dialog would stay at its `@starting-style` opacity of 0 and WebDriver would call it not
  // displayed. Only then, and only motion is switched off: what ends on screen is unchanged.
  before: async () => {
    await browser.execute((css: string) => {
      if (document.visibilityState !== "hidden") return;
      const style = document.createElement("style");
      style.dataset.e2eHidden = "";
      style.textContent = css;
      document.head.append(style);
    }, HIDDEN_PAGE_CSS);
  },
};
