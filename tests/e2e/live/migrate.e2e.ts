import { existsSync, mkdtempSync, readdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";

import { expect } from "@wdio/globals";
import { remote } from "webdriverio";

import {
  POSTMAN_NOT_RUNNING_DIR,
  startProxyServer,
  WORKSPACE_ID,
  type ProxyTestServer,
} from "../../support/postman-cloud.js";
import { launch, PROFILE_ENV, throwawayProfile, type Launched } from "../launch.js";
import { prepare } from "../wdio.conf.js";
import { SHARED_ROOT_ENV, sharedProtoRoot, WORKSPACE_ENV } from "../wdio.live.conf.js";

// File > Migrate from Postman…, each test with an app of its own: the migration's two seams are
// read at launch. PREMAN_E2E_POSTMAN_APP_DATA stands in for Postman's directory, and
// PREMAN_E2E_POSTMAN_PROXY skips the token harvest for the captured proxy in tests/support.
const APP_DATA_ENV = "PREMAN_E2E_POSTMAN_APP_DATA";
const PROXY_ENV = "PREMAN_E2E_POSTMAN_PROXY";
const MIGRATE_MENU = "migrate-postman";
const NOT_RUNNING = "Postman Desktop does not appear to be running";
const ROW_SELECTOR = "[role=treeitem]";
const MENU_RETRY_MS = 500;
const SKIPPED = "Adapter/Legacy/Legacy Socket";
// postman.fetch.test.ts asserts the same counts from the TypeScript migration.
const COUNT_LINES = ["2 collections", "1 folder", "1 environment", "1 gRPC request", "2 HTTP requests"];
const RATE_LIMITED_READS = 2;
const RATE_LIMIT_POLL_MS = 50;
const RATE_LIMITED_NOTICE = "Postman is limiting how fast this workspace can be read";
// The fixture workspace: two collections and the five items under them.
const COLLECTION_READS = 7;
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;

type Browser = WebdriverIO.Browser;

interface App {
  launched: Launched;
  browser: Browser;
}

const running: App[] = [];
let proxy: ProxyTestServer | undefined;

async function start(env: Record<string, string | undefined>): Promise<Browser> {
  const launched = await launch({
    env: {
      [WORKSPACE_ENV]: undefined,
      [SHARED_ROOT_ENV]: sharedProtoRoot(),
      [PROFILE_ENV]: throwawayProfile(),
      ...env,
    },
  });
  const browser = await remote({
    hostname: "127.0.0.1",
    port: launched.port,
    capabilities: {},
    logLevel: "warn",
    waitforTimeout: 10_000,
  });
  await prepare(browser, launched.child.pid);
  running.push({ launched, browser });
  return browser;
}

async function invoke(browser: Browser, command: string, args: Record<string, unknown> = {}): Promise<void> {
  await browser.executeAsync(
    (name: string, payload: Record<string, unknown>, done: (value: unknown) => void) => {
      const internals = (
        window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string, a: unknown) => Promise<unknown> } }
      ).__TAURI_INTERNALS__;
      internals.invoke(name, payload).then(done, () => done(null));
    },
    command,
    args,
  );
}

async function openMigrate(browser: Browser): Promise<void> {
  // The page listens for the menu once it has mounted, which can be after the first click lands.
  await browser.waitUntil(
    async () => {
      await invoke(browser, "e2e_menu", { id: MIGRATE_MENU });
      return browser.$("#migrate-pane").isExisting();
    },
    { interval: MENU_RETRY_MS, timeoutMsg: "the page never answered the menu" },
  );
}

describe("migrating a Postman workspace from the window", () => {
  afterEach(async () => {
    for (const app of running.splice(0)) {
      await app.browser.deleteSession().catch(() => undefined);
      await app.launched.stop();
    }
    await proxy?.close();
    proxy = undefined;
  });

  it("givenPostmanIsNotRunning_whenMigrateIsChosen_thenThePaneSaysWhatToDo", async () => {
    const browser = await start({ [APP_DATA_ENV]: POSTMAN_NOT_RUNNING_DIR });
    await openMigrate(browser);
    await expect(browser.$("#migrate-failure")).toHaveText(expect.stringContaining(NOT_RUNNING));
    await browser.$("button=Close").click();
    await expect(browser.$("#migrate-pane")).not.toExist();
  });

  it("givenTheDestinationDialogIsCancelled_whenMigrating_thenTheChoiceComesBack", async () => {
    proxy = await startProxyServer();
    const browser = await start({ [PROXY_ENV]: proxy.url });
    await openMigrate(browser);
    await browser.$(`[data-workspace-id="${WORKSPACE_ID}"]`).click();
    await invoke(browser, "e2e_answer_dialog", { answer: [] });
    await browser.$("#migrate-choose").click();
    await expect(browser.$("#migrate-choose")).toBeExisting();
    await expect(browser.$(`[data-workspace-id="${WORKSPACE_ID}"] input`)).toBeSelected();
    // Listing is the only call: nothing was read for a migration that never started.
    expect(proxy.requests.map((request) => request.path)).toEqual(["/workspaces"]);
  });

  it("givenTheCapturedProxy_whenAWorkspaceIsMigrated_thenTheReportCountsItAndTheWorkspaceOpens", async () => {
    proxy = await startProxyServer();
    const browser = await start({ [PROXY_ENV]: proxy.url });
    await openMigrate(browser);
    await browser.$(`[data-workspace-id="${WORKSPACE_ID}"]`).click();
    const target = join(mkdtempSync(join(tmpdir(), "preman-migrate-")), "work");
    await invoke(browser, "e2e_answer_dialog", { answer: [target] });
    await browser.$("#migrate-choose").click();

    await expect(browser.$("#migrate-report")).toHaveText(expect.stringContaining(target));
    await expect(browser.$("#migrate-report")).toHaveText(expect.stringContaining("Work"));
    expect(await browser.$$("#migrate-counts li").map((item) => item.getText())).toEqual(COUNT_LINES);
    await expect(browser.$("#migrate-skipped")).toHaveText(expect.stringContaining(SKIPPED));
    expect(existsSync(join(target, ".postman", "resources.yaml"))).toBe(true);
    expect(readdirSync(join(target, "postman", "collections"))).toContain("gRpc - Exchange");
    expect(existsSync(join(target, "postman", "environments", "staging.environment.yaml"))).toBe(true);
    // Every read went to the fake proxy with the seam's token, never to Postman.
    expect(new Set(proxy.requests.map((request) => request.token))).toEqual(new Set(["e2e-token"]));

    // The migrated workspace is the one open behind the report.
    await expect(browser.$("#workspace-picker")).toHaveText(expect.stringContaining(basename(target)));
    await browser.waitUntil(async () => (await browser.$$(ROW_SELECTOR).length) > 0, {
      timeoutMsg: "the migrated workspace never showed its tree",
    });
    await browser.$("#migrate-done").click();
    await expect(browser.$("#migrate-pane")).not.toExist();
  });

  it("givenThePostmanProxyRateLimits_whenMigrating_thenThePaneSaysSoAndTheMigrationFinishes", async () => {
    proxy = await startProxyServer({ rateLimitedReads: RATE_LIMITED_READS });
    const browser = await start({ [PROXY_ENV]: proxy.url });
    await openMigrate(browser);
    await browser.$(`[data-workspace-id="${WORKSPACE_ID}"]`).click();
    const target = join(mkdtempSync(join(tmpdir(), "preman-migrate-")), "work");
    await invoke(browser, "e2e_answer_dialog", { answer: [target] });
    await browser.$("#migrate-choose").click();

    // The first wait is a second, so the notice is up long enough to be seen.
    await browser.waitUntil(async () => browser.$("#migrate-rate-limited").isExisting(), {
      interval: RATE_LIMIT_POLL_MS,
      timeoutMsg: "the pane never said Postman was rate limiting",
    });
    await expect(browser.$("#migrate-rate-limited")).toHaveText(expect.stringContaining(RATE_LIMITED_NOTICE));
    if (SCREENSHOT_DIR !== undefined) {
      await browser.saveScreenshot(join(SCREENSHOT_DIR, "migrate-rate-limited.png"));
    }

    await expect(browser.$("#migrate-report")).toHaveText(expect.stringContaining(target));
    expect(await browser.$$("#migrate-counts li").map((item) => item.getText())).toEqual(COUNT_LINES);
    // Each refused read was sent again.
    const collectionReads = proxy.requests.filter((request) => request.service === "collection").length;
    expect(collectionReads).toBe(COLLECTION_READS + RATE_LIMITED_READS);
  });
});
