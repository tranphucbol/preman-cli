import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync, rmSync, statSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";

import { expect } from "@wdio/globals";
import { remote } from "webdriverio";

import { writeBigWorkspace } from "../../support/big-workspace.js";
import { launch, type Launched } from "../launch.js";
import { prepare } from "../wdio.conf.js";
import { SHARED_ROOT_ENV, sharedProtoRoot, WORKSPACE_ENV, workspaceCopy } from "../wdio.live.conf.js";

// What only a whole process shows, each case with apps of its own: the worker's app is left alone.
// Electron's `perf.app.test.ts` times from its main process's `timeOrigin`; a Tauri app has no
// JavaScript before its page, so here the clock starts at spawn and so also pays for the process,
// the webview and the engine host coming up. That makes the launch rows stricter than Electron's.
const HERE = dirname(fileURLToPath(import.meta.url));
const PAGE_ROOT = resolve(HERE, "..", "..", "..", "target", "dx", "preman-web", "release", "web", "public");
const LOCALHOST = "127.0.0.1";
const SESSION_WAIT_MS = 10_000;
const FIRST_ROW_TIMEOUT_MS = 20_000;
/** As in the Electron suite: the first launch pays for the disk cache, the next ones are timed. */
const DISCARDED_LAUNCHES = 1;
const TIMED_LAUNCHES = 3;

/**
 * `docs/performance.md`'s cold start row reads 800, from Electron's `timeOrigin`. From spawn this
 * app measures 867-1250 ms on an M4 (release build, warm disk), 867-879 as the best of three:
 * about 270 until the page's `timeOrigin` and 630-700 in the page. The gate is set over that, so
 * it catches a regression and does not claim the row; the page's own share is held to the 800.
 */
const LAUNCH_BUDGET_MS = 1_200;
const PAGE_BUDGET_MS = 800;
const BIG_REQUESTS = 5_000;
/** The 5000-request open row. Measured 1480-1810 ms from spawn. */
const BIG_LAUNCH_BUDGET_MS = 4_000;

/**
 * Resident pages, counted once per process as Electron's `workingSetSize` is, so the shared WebKit
 * framework is charged to each of its processes. Measured 188-267 MB in five processes on an M4
 * (shell 91-130, engine host 10-13, WebKit content 55-79, GPU 22-30, networking 9-14), against
 * Electron's ~370. The gate is set over the worst of those, as the Electron one is, and catches
 * what that one does: a leak, or a process nobody meant to start.
 */
const IDLE_RSS_BUDGET_MB = 350;
const IDLE_SETTLE_MS = 3_000;
const KB_PER_MB = 1024;
/**
 * WKWebView's helpers are XPC services launchd starts, not children of the app. WebKitGTK's are
 * children, and WebView2's are not visible to `ps`, so Windows is not measured.
 */
const WEBKIT_HELPER = /com\.apple\.WebKit\./;
const MEASURES_MEMORY = process.platform !== "win32";

/**
 * The page the app embeds, wasm first: it is what the webview compiles before anything shows.
 * 4.5 MiB sat 9.5% over the wasm with the editors' suggestions, 4,308,299 B through `wasm-opt`,
 * and 5.5 MiB sits 4.6% over the whole page with the mock server's pane, 5,514,263 B: the first
 * quarter MiB at least 4% over each when it was drawn (decisions 106, 111, 121 and 124).
 */
const WASM_BUDGET_BYTES = 4_718_592;
const PAGE_BUDGET_BYTES = 5_767_168;

interface Started {
  launched: Launched;
  session: WebdriverIO.Browser;
  spawnedAt: number;
}

interface Process {
  pid: number;
  ppid: number;
  rssKb: number;
  command: string;
}

const PS_LINE = /^\s*(\d+)\s+(\d+)\s+(\d+)\s+(.*)$/;

function processes(): Process[] {
  const out = execFileSync("ps", ["-axo", "pid=,ppid=,rss=,comm="], { encoding: "utf8" });
  return out.split("\n").flatMap((line) => {
    const match = PS_LINE.exec(line);
    if (match === null) return [];
    return [{ pid: Number(match[1]), ppid: Number(match[2]), rssKb: Number(match[3]), command: match[4] }];
  });
}

function webkitHelpers(): Set<number> {
  return new Set(processes().flatMap((p) => (WEBKIT_HELPER.test(p.command) ? [p.pid] : [])));
}

/** The app, everything it spawned, and the WebKit helpers that were not running before it. */
function appRssMb(root: number, helpersBefore: Set<number>): { total: number; processes: Process[] } {
  const all = processes();
  const mine = new Set([root]);
  for (let grew = true; grew;) {
    grew = false;
    for (const p of all)
      if (!mine.has(p.pid) && mine.has(p.ppid)) {
        mine.add(p.pid);
        grew = true;
      }
  }
  const counted = all.filter((p) => mine.has(p.pid) || (WEBKIT_HELPER.test(p.command) && !helpersBefore.has(p.pid)));
  return { total: counted.reduce((sum, p) => sum + p.rssKb, 0) / KB_PER_MB, processes: counted };
}

async function start(workspace: string): Promise<Started> {
  const spawnedAt = Date.now();
  const launched = await launch({
    env: { [WORKSPACE_ENV]: workspace, [SHARED_ROOT_ENV]: sharedProtoRoot() },
  });
  const session = await remote({
    hostname: LOCALHOST,
    port: launched.port,
    capabilities: {},
    logLevel: "warn",
    waitforTimeout: SESSION_WAIT_MS,
  });
  await prepare(session);
  return { launched, session, spawnedAt };
}

async function stop(app: Started): Promise<void> {
  await app.session.deleteSession().catch(() => undefined);
  await app.launched.stop();
}

/** Spawn to the frame that painted the first row, and the page's share of it. */
async function firstRow(app: Started): Promise<{ total: number; page: number; nodes: number }> {
  await app.session.waitUntil(() => app.session.execute(() => "firstRowMs" in document.documentElement.dataset), {
    timeout: FIRST_ROW_TIMEOUT_MS,
    timeoutMsg: "the first row never painted",
  });
  const read = await app.session.execute(() => ({
    origin: performance.timeOrigin,
    firstRow: Number(document.documentElement.dataset.firstRowMs),
    nodes: Number(document.documentElement.dataset.catalogNodes),
  }));
  return { total: read.origin + read.firstRow - app.spawnedAt, page: read.firstRow, nodes: read.nodes };
}

interface Launch {
  total: number;
  page: number;
}

async function bestLaunch(workspace: string, nodes?: number): Promise<Launch> {
  const launches: Launch[] = [];
  for (let i = 0; i < DISCARDED_LAUNCHES + TIMED_LAUNCHES; i += 1) {
    const app = await start(workspace);
    try {
      const row = await firstRow(app);
      if (nodes !== undefined) expect(row.nodes).toBe(nodes);
      console.log(`launch ${i}: ${Math.round(row.total)} ms from spawn, ${Math.round(row.page)} ms of it the page`);
      if (i >= DISCARDED_LAUNCHES) launches.push(row);
    } finally {
      await stop(app);
    }
  }
  return {
    total: Math.min(...launches.map((l) => l.total)),
    page: Math.min(...launches.map((l) => l.page)),
  };
}

function sizeOf(directory: string, pattern: RegExp): { raw: number; gzip: number } {
  let raw = 0;
  let gzip = 0;
  for (const entry of readdirSync(directory, { recursive: true, encoding: "utf8" })) {
    const path = join(directory, entry);
    if (!pattern.test(entry) || !statSync(path).isFile()) continue;
    const bytes = readFileSync(path);
    raw += bytes.length;
    gzip += gzipSync(bytes).length;
  }
  return { raw, gzip };
}

describe("launch and weight", function () {
  this.timeout(180_000);

  it("givenTheFixtureWorkspace_whenLaunched_thenTheFirstRowPaintsWithinTheBudget", async () => {
    const workspace = workspaceCopy();
    try {
      const best = await bestLaunch(workspace);
      expect(best.total).toBeLessThan(LAUNCH_BUDGET_MS);
      expect(best.page).toBeLessThan(PAGE_BUDGET_MS);
    } finally {
      rmSync(workspace, { recursive: true, force: true });
    }
  });

  it("givenFiveThousandRequests_whenLaunched_thenTheFirstRowPaintsWithinTheBudget", async () => {
    const big = writeBigWorkspace(BIG_REQUESTS);
    try {
      expect((await bestLaunch(big.root, big.nodes)).total).toBeLessThan(BIG_LAUNCH_BUDGET_MS);
    } finally {
      big.cleanup();
    }
  });

  it("givenOneWorkspaceOpen_whenIdle_thenEveryProcessOfTheAppTogetherStaysUnderTheBudget", async function () {
    if (!MEASURES_MEMORY) this.skip();
    const workspace = workspaceCopy();
    const helpersBefore = webkitHelpers();
    const app = await start(workspace);
    try {
      await firstRow(app);
      await app.session.pause(IDLE_SETTLE_MS);
      const pid = app.launched.child.pid;
      if (pid === undefined) throw new Error("the app has no pid");
      const rss = appRssMb(pid, helpersBefore);
      for (const p of rss.processes) console.log(`${Math.round(p.rssKb / KB_PER_MB)} MB ${p.command}`);
      console.log(`idle total ${Math.round(rss.total)} MB in ${rss.processes.length} processes`);
      expect(rss.total).toBeLessThan(IDLE_RSS_BUDGET_MB);
    } finally {
      await stop(app);
      rmSync(workspace, { recursive: true, force: true });
    }
  });

  it("givenTheEmbeddedPage_whenWeighed_thenTheWasmAndTheWholePageStayUnderTheirBudgets", () => {
    const wasm = sizeOf(PAGE_ROOT, /\.wasm$/);
    const page = sizeOf(PAGE_ROOT, /\.(wasm|js|css|html)$/);
    console.log(`wasm ${wasm.raw} B (${wasm.gzip} gzip), page ${page.raw} B (${page.gzip} gzip)`);
    expect(wasm.raw).toBeGreaterThan(0);
    expect(wasm.raw).toBeLessThan(WASM_BUDGET_BYTES);
    expect(page.raw).toBeLessThan(PAGE_BUDGET_BYTES);
  });
});
