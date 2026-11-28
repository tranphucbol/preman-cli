// Starts the e2e build of the app with its embedded WebDriver server, as @wdio/tauri-service's
// embedded provider does, but one app per spec file and each with a throwaway profile: the service
// spawns a single app for the whole run, so whatever one spec chose (an environment, a tab, a
// window size) was still there for the next. `test/app/harness.ts` gives every Electron launch its
// own profile for the same reason.
import { spawn, type ChildProcess } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const BINARY_NAME = process.platform === "win32" ? "preman.exe" : "preman";
/** The `--features e2e` build; a release build has no WebDriver port. */
export const BINARY = process.env.PREMAN_TAURI_BINARY ?? resolve(HERE, "..", "target", "debug", BINARY_NAME);
export const PROFILE_ENV = "PREMAN_PROFILE_DIR";
const PROFILE_PREFIX = "preman-tauri-";
const PORT_ENV = "TAURI_WEBDRIVER_PORT";
const EMBEDDED_ENV = "WDIO_EMBEDDED_SERVER";
const LOCALHOST = "127.0.0.1";
const POLL_MS = 100;
const STATUS_TIMEOUT_MS = 2_000;
const LAUNCH_TIMEOUT_MS = 60_000;
const STOP_GRACE_MS = 5_000;
/** The last lines the app wrote, shown when it fails to start. */
const OUTPUT_LINES = 40;

export interface LaunchOptions {
  binary?: string;
  /** Added to this process's environment, `undefined` removing one; a profile is made when it names none. */
  env?: Record<string, string | undefined>;
  args?: string[];
}

export interface Launched {
  port: number;
  profile: string;
  child: ChildProcess;
  /** What the app wrote to stdout and stderr, newest last. */
  output: () => string[];
  stop: () => Promise<void>;
}

/** A fresh, empty app data directory. */
export function throwawayProfile(): string {
  return mkdtempSync(join(tmpdir(), PROFILE_PREFIX));
}

export async function freePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const server = createServer();
    server.once("error", reject);
    server.listen(0, LOCALHOST, () => {
      const address = server.address();
      const port = typeof address === "object" && address !== null ? address.port : 0;
      server.close(() => resolve(port));
    });
  });
}

async function ready(port: number): Promise<boolean> {
  try {
    const response = await fetch(`http://${LOCALHOST}:${port}/status`, {
      signal: AbortSignal.timeout(STATUS_TIMEOUT_MS),
    });
    if (!response.ok) return false;
    const body = (await response.json()) as { value?: { ready?: boolean } };
    return body.value?.ready === true;
  } catch {
    return false;
  }
}

export async function launch(options: LaunchOptions): Promise<Launched> {
  const port = await freePort();
  const profile = options.env?.[PROFILE_ENV] ?? throwawayProfile();
  const env: Record<string, string | undefined> = {
    ...process.env,
    ...options.env,
    [PROFILE_ENV]: profile,
    [PORT_ENV]: String(port),
    [EMBEDDED_ENV]: "true",
  };
  for (const [key, value] of Object.entries(env)) if (value === undefined) delete env[key];
  const child = spawn(options.binary ?? BINARY, options.args ?? [], {
    env,
    stdio: ["ignore", "pipe", "pipe"],
  });
  const lines: string[] = [];
  const keep = (chunk: Buffer): void => {
    lines.push(...chunk.toString("utf8").split(/\r?\n/).filter(Boolean));
    lines.splice(0, Math.max(0, lines.length - OUTPUT_LINES));
  };
  child.stdout?.on("data", keep);
  child.stderr?.on("data", keep);
  const exited = new Promise<void>((resolve) => child.once("exit", () => resolve()));
  const stop = async (): Promise<void> => {
    if (child.exitCode !== null || child.signalCode !== null) return;
    child.kill("SIGTERM");
    const settled = await Promise.race([exited.then(() => true), sleep(STOP_GRACE_MS).then(() => false)]);
    if (!settled) {
      child.kill("SIGKILL");
      await exited;
    }
  };
  const deadline = Date.now() + LAUNCH_TIMEOUT_MS;
  while (!(await ready(port))) {
    if (child.exitCode !== null || child.signalCode !== null || Date.now() > deadline) {
      await stop();
      const why = child.exitCode === null ? `not ready within ${LAUNCH_TIMEOUT_MS} ms` : `exited ${child.exitCode}`;
      throw new Error(`the app on port ${port} ${why}:\n${lines.join("\n")}`);
    }
    await sleep(POLL_MS);
  }
  return { port, profile, child, output: () => [...lines], stop };
}
