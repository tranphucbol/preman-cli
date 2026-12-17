// Drives the built Tauri shell through the WebDriver server `tauri-plugin-wdio-webdriver` embeds in
// it (ADR-019). The binary must be built with `--features e2e`; a release build has no such port.
//
// Gated like the Electron app tests: nothing launches unless PREMAN_TAURI_APP=1, which the root
// `cargo xtask e2e` sets after building the app.
//
// Every spec file gets its own app and its own throwaway profile (`launch.ts`), started before its
// worker and stopped after it, so no spec sees what another one chose. In the headless box
// (record 098) several run at once, one per virtual display.
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { APP_PID_ENV, launch, PROFILE_ENV, throwawayProfile, type Launched } from "./launch.js";
import { toFront } from "./front.js";

const APP_TESTS_ENABLED = process.env.PREMAN_TAURI_APP === "1";
/** Set by the headless box (tests/e2e/docker), which runs one virtual display per worker. */
const HEADLESS = process.env.PREMAN_E2E_HEADLESS === "1";
const WORKERS_ENV = "PREMAN_E2E_WORKERS";
// On a desktop the apps would share one screen and fight over focus, so one at a time.
const WORKERS = HEADLESS ? Math.max(1, Number(process.env[WORKERS_ENV]) || 1) : 1;
const RUN_DIR_ENV = "PREMAN_E2E_RUN_DIR";
const RUN_DIR_PREFIX = "preman-e2e-run-";
// Made once by the launcher; the workers inherit the variable and read from the same directory.
const RUN_DIR = (process.env[RUN_DIR_ENV] ??= mkdtempSync(join(tmpdir(), RUN_DIR_PREFIX)));
const SAMPLE_ENV = "PREMAN_SAMPLE_CATALOG";
const DEFAULT_SAMPLE = "ws";
const SPEC_TIMEOUT_MS = 60_000;
const HIDDEN_PAGE_CSS = "*, *::before, *::after { transition: none !important; }";
const LOCALHOST = "127.0.0.1";

if (!APP_TESTS_ENABLED) {
  console.log("Tauri app tests skipped: set PREMAN_TAURI_APP=1 (cargo xtask e2e does).");
  process.exit(0);
}

/** The variables one spec file's app starts with, made fresh for each from the files it runs. */
export type AppEnvironment = (specs: string[]) => Record<string, string> | Promise<Record<string, string>>;

// The shell without a workspace shows the catalog of the committed fixture workspace, and a spec
// switches to another sample with the e2e-only `e2e_load_sample` command.
const sampleEnvironment: AppEnvironment = () => ({ [SAMPLE_ENV]: process.env[SAMPLE_ENV] ?? DEFAULT_SAMPLE });

/**
 * Waits for the page, brings its window to the front, then keeps menus and dialogs from hanging at
 * opacity 0 while it is hidden.
 */
export async function prepare(session: WebdriverIO.Browser, pid?: number): Promise<void> {
  await session.waitUntil(async () => (await session.execute(() => document.readyState)) === "complete", {
    timeoutMsg: "the page never loaded",
  });
  // A window launched from a terminal opens behind it, and the last spec's window may have been
  // covered mid-run; every spec starts with its own app in front (ADR-006, 2026-11-29).
  await toFront(session, pid);
  // A hidden page (a locked screen, an occluded window) runs no transitions, so every menu and
  // dialog would stay at its `@starting-style` opacity of 0 and WebDriver would call it not
  // displayed. Only then, and only motion is switched off: what ends on screen is unchanged.
  // The page can be hidden at any moment, not only at the start: under load another app's
  // window covers this one mid-spec, and a response that fades in then never finishes.
  await session.execute((css: string) => {
    const style = document.createElement("style");
    style.dataset.e2eHidden = "";
    style.textContent = css;
    document.head.append(style);
    const follow = (): void => {
      style.disabled = document.visibilityState !== "hidden";
    };
    follow();
    document.addEventListener("visibilitychange", follow);
  }, HIDDEN_PAGE_CSS);
}

/** The variables `onWorkerStart` gave one spec file's app, where its worker reads them. */
function handoff(cid: string): string {
  return join(RUN_DIR, `${cid}.json`);
}

/** Writes into one spec file's fresh profile before its app starts and reads it. */
export type ProfileSeed = (profile: string) => void;

export function configFor(specs: string[], environment: AppEnvironment, seed?: ProfileSeed): WebdriverIO.Config {
  const apps = new Map<string, Launched>();
  const displays = new Map<string, number>();
  const freeDisplays = Array.from({ length: WORKERS }, (_, index) => index + 1);
  return {
    runner: "local",
    specs,
    maxInstances: WORKERS,
    // The embedded server takes no browser name; the port is filled in per worker.
    capabilities: [{}],
    framework: "mocha",
    mochaOpts: { ui: "bdd", timeout: SPEC_TIMEOUT_MS },
    reporters: ["spec"],
    logLevel: "warn",
    waitforTimeout: 10_000,
    onWorkerStart: async (cid, capabilities, workerSpecs) => {
      const profile = throwawayProfile();
      seed?.(profile);
      const env: Record<string, string> = { ...(await environment(workerSpecs)), [PROFILE_ENV]: profile };
      // In the headless box each app draws on its own display (record 098), so focus and keys
      // never cross between the apps running at once.
      const display = HEADLESS ? freeDisplays.shift() : undefined;
      if (display !== undefined) {
        displays.set(cid, display);
        env.DISPLAY = `:${display}`;
      }
      const app = await launch({ env });
      apps.set(cid, app);
      if (app.child.pid !== undefined) env[APP_PID_ENV] = String(app.child.pid);
      // Workers start concurrently and each is forked with this process's environment as it is
      // then, so the spec's variables travel in a file its worker reads in `beforeSession`.
      writeFileSync(handoff(cid), JSON.stringify(env));
      const target = capabilities as WebdriverIO.Capabilities & { hostname?: string; port?: number };
      target.hostname = LOCALHOST;
      target.port = app.port;
    },
    onWorkerEnd: async (cid) => {
      await apps.get(cid)?.stop();
      apps.delete(cid);
      const display = displays.get(cid);
      if (display !== undefined) freeDisplays.push(display);
      displays.delete(cid);
    },
    // Runs in the worker before it loads the spec file, so the spec reads the same profile and
    // workspace its app was given.
    beforeSession: (_config, _capabilities, _specs, cid) => {
      Object.assign(process.env, JSON.parse(readFileSync(handoff(cid), "utf8")) as Record<string, string>);
    },
    before: async () => {
      await prepare(browser);
    },
  };
}

export const config = configFor(["./specs/**/*.e2e.ts"], sampleEnvironment);
