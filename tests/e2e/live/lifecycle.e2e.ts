import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { expect } from "@wdio/globals";
import { remote } from "webdriverio";

import { BINARY, launch, PROFILE_ENV, throwawayProfile, type Launched } from "../launch.js";
import { prepare } from "../wdio.conf.js";
import { SHARED_ROOT_ENV, sharedProtoRoot, WORKSPACE_ENV, workspaceCopy } from "../wdio.live.conf.js";

// The main process's lifecycle and its app data, each test with apps of its own: the worker's app
// is left alone. A test quits an app the way ⌘Q does and starts another on the same profile, which
// is how a person sees what the app kept (ADR-004: Electron's app data, read in place).
const HERE = dirname(fileURLToPath(import.meta.url));
const ELECTRON_STATE = resolve(HERE, "..", "..", "..", "apps", "desktop", "tests", "fixtures", "electron-state.json");
const STATE_FILE = "state.json";
const ROW_SELECTOR = "[role=treeitem]";
const TAB_SELECTOR = "#tab-strip [role=tab]";
const FIXTURE_ROW_COUNT = 7;
// With `nested` folded its one request is not a row.
const FOLDED_ROW_COUNT = 6;
const ECHO_ID = "postman/collections/payment/Echo.request.yaml";
const PING_ID = "postman/collections/payment/Ping.request.yaml";
const NESTED_ID = "postman/collections/payment/nested";
const PING_METHOD = "test.echo.EchoService.Ping";
// The page writes the session 800 ms after the first change (DRAFT_PERSIST_DEBOUNCE_MS).
const PERSIST_TIMEOUT_MS = 5_000;
const EXIT_TIMEOUT_MS = 10_000;
const MOVED = { x: 120, y: 90, width: 1100, height: 760 };
const RECORDED_BOUNDS = { x: 153, y: 110, width: 1080, height: 700 };
const MENU_RETRY_MS = 500;
// HOST_RESPAWN_LIMIT in hosts.ts and hosts.rs.
const ENGINE_RESPAWN_LIMIT = 3;
const NOT_A_WORKSPACE = "That directory is not a Postman workspace";

type Browser = WebdriverIO.Browser;

interface App {
  launched: Launched;
  browser: Browser;
}

const running: App[] = [];

async function start(env: Record<string, string | undefined>, args: string[] = []): Promise<App> {
  // The worker's own app was given a workspace through the environment; these choose their own.
  const launched = await launch({
    env: { [WORKSPACE_ENV]: undefined, [SHARED_ROOT_ENV]: sharedProtoRoot(), ...env },
    args,
  });
  const browser = await remote({
    hostname: "127.0.0.1",
    port: launched.port,
    capabilities: {},
    logLevel: "warn",
    waitforTimeout: 10_000,
  });
  await prepare(browser, launched.child.pid);
  const app = { launched, browser };
  running.push(app);
  return app;
}

/** Quits the app as ⌘Q does, so it saves its window, and waits for the process to end. */
async function quit(app: App): Promise<void> {
  // Not awaited in the page: the app may be gone before its webdriver server answers.
  await app.browser
    .execute(() => {
      void (
        window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string) => Promise<unknown> } }
      ).__TAURI_INTERNALS__.invoke("e2e_quit");
    })
    .catch(() => undefined);
  await app.browser.deleteSession().catch(() => undefined);
  const deadline = Date.now() + EXIT_TIMEOUT_MS;
  while (app.launched.child.exitCode === null && Date.now() < deadline)
    await app.browser.pause(50).catch(() => sleep(50));
  expect(app.launched.child.exitCode).toBe(0);
  running.splice(running.indexOf(app), 1);
}

function sleep(ms: number): Promise<void> {
  return new Promise((done) => setTimeout(done, ms));
}

async function invoke<T>(browser: Browser, command: string, args: Record<string, unknown> = {}): Promise<T | null> {
  const value: unknown = await browser.executeAsync(
    (name: string, payload: Record<string, unknown>, done: (value: unknown) => void) => {
      const internals = (
        window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string, a: unknown) => Promise<unknown> } }
      ).__TAURI_INTERNALS__;
      internals.invoke(name, payload).then(done, () => done(null));
    },
    command,
    args,
  );
  return value as T | null;
}

async function waitForTree(browser: Browser, count = FIXTURE_ROW_COUNT): Promise<void> {
  await browser.waitUntil(async () => (await browser.$$(ROW_SELECTOR).length) === count, {
    timeoutMsg: `the tree never showed ${count} rows`,
  });
}

async function tabs(browser: Browser): Promise<{ ids: string[]; active: string | null }> {
  return browser.execute((selector: string) => {
    const all = [...document.querySelectorAll<HTMLElement>(selector)];
    const id = (tab: HTMLElement): string => tab.dataset.nodeId ?? tab.getAttribute("title") ?? "";
    const active = all.find((tab) => tab.getAttribute("aria-selected") === "true");
    return { ids: all.map(id), active: active ? id(active) : null };
  }, TAB_SELECTOR);
}

async function openRow(browser: Browser, id: string): Promise<void> {
  await browser.$(`${ROW_SELECTOR}[data-node-id="${id}"]`).click();
  await expect(browser.$("#request-editor")).toHaveAttribute("data-node", id);
}

/** The engine host processes serving `root`: `preman --engine-host <root>` (ADR-016). */
function enginePids(root: string): number[] {
  try {
    return execFileSync("pgrep", ["-f", `engine-host ${root}`], { encoding: "utf8" })
      .split("\n")
      .filter(Boolean)
      .map(Number);
  } catch {
    return [];
  }
}

const SIDEBAR_HANDLE = "[role=separator][aria-label='Resize the sidebar']";
// The default 22% and two keyboard steps of 5%; the step is a share of the row, so the share is
// exact up to the row's rounding to whole pixels.
const WIDENED_SIDEBAR = 0.32;
const SHARE_SLACK = 0.01;

function readState(profile: string): Record<string, unknown> {
  return JSON.parse(readFileSync(join(profile, STATE_FILE), "utf8")) as Record<string, unknown>;
}

interface StoredWorkspace {
  root: string;
  activeNodeId: string | null;
  collapsedIds: string[];
  tabs: { nodeId: string; subTab: string | null }[];
  drafts: { nodeId: string; edits: unknown[]; text: string | null }[];
  activeEnvironment?: string | null;
}

function storedWorkspace(profile: string, root: string): StoredWorkspace | undefined {
  const workspaces = (readState(profile).workspaces ?? []) as StoredWorkspace[];
  return workspaces.find((workspace) => workspace.root === root);
}

describe("the app's lifecycle and the data it keeps", () => {
  afterEach(async () => {
    for (const app of running.splice(0)) {
      await app.browser.deleteSession().catch(() => undefined);
      await app.launched.stop();
    }
  });

  it("givenTabsADraftAFoldAndAMovedWindow_whenQuitAndRelaunched_thenAllComeBack", async () => {
    const profile = throwawayProfile();
    const workspace = workspaceCopy();
    const first = await start({ [PROFILE_ENV]: profile, [WORKSPACE_ENV]: workspace });
    const { browser } = first;
    await waitForTree(browser);
    await openRow(browser, PING_ID);
    await openRow(browser, ECHO_ID);
    await expect(browser.$("#request-method-path")).toHaveValue("test.echo.EchoService.Echo");
    await browser.$("#request-method-path").setValue(PING_METHOD);
    await browser.$("#request-authority").click();
    await expect(browser.$("#request-editor")).toHaveAttribute("data-dirty", "true");
    await browser.$("#request-tab-scripts").click();
    await browser.$(`${ROW_SELECTOR}[data-node-id="${NESTED_ID}"]`).click();
    await browser.keys("ArrowLeft");
    await expect(browser.$(`${ROW_SELECTOR}[data-node-id="${NESTED_ID}"]`)).toHaveAttribute("aria-expanded", "false");
    await invoke(browser, "e2e_set_bounds", MOVED);
    // Two steps of the sidebar's divider, from the keyboard as `react-resizable-panels` takes it.
    await browser.execute((selector: string) => {
      document.querySelector<HTMLElement>(selector)?.focus();
    }, SIDEBAR_HANDLE);
    await browser.keys(["ArrowRight", "ArrowRight"]);

    await browser.waitUntil(
      () => {
        const saved = storedWorkspace(profile, workspace);
        const layout = readState(profile).layout as { sidebar?: number } | undefined;
        return (
          (saved?.drafts.length ?? 0) === 1 &&
          (saved?.collapsedIds.length ?? 0) === 1 &&
          Math.abs((layout?.sidebar ?? 0) - WIDENED_SIDEBAR) < SHARE_SLACK
        );
      },
      {
        timeout: PERSIST_TIMEOUT_MS,
        timeoutMsg: `the session was never written: ${JSON.stringify(storedWorkspace(profile, workspace))}`,
      },
    );
    await quit(first);

    const state = readState(profile);
    expect(state.window).toEqual(MOVED);
    expect(state.activeRoot).toBe(workspace);
    const saved = storedWorkspace(profile, workspace);
    expect(saved?.tabs.map((tab) => tab.nodeId)).toEqual([PING_ID, ECHO_ID]);
    expect(saved?.tabs[1]?.subTab).toBe("scripts");
    expect(saved?.activeNodeId).toBe(ECHO_ID);
    expect(saved?.collapsedIds).toEqual([NESTED_ID]);
    expect(saved?.drafts).toEqual([
      { nodeId: ECHO_ID, edits: [{ path: ["methodPath"], value: PING_METHOD }], text: null },
    ]);

    // No workspace on the command line: the app reopens the last one, as Electron does.
    const second = await start({ [PROFILE_ENV]: profile });
    const again = second.browser;
    await waitForTree(again, FOLDED_ROW_COUNT);
    await again.waitUntil(async () => (await tabs(again)).ids.length === 2, { timeoutMsg: "the tabs never came back" });
    expect(await tabs(again)).toEqual({ ids: [PING_ID, ECHO_ID], active: ECHO_ID });
    await expect(again.$("#request-editor")).toHaveAttribute("data-node", ECHO_ID);
    await expect(again.$("#request-method-path")).toHaveValue(PING_METHOD);
    await expect(again.$("#request-editor")).toHaveAttribute("data-dirty", "true");
    await expect(again.$("#request-tab-scripts")).toHaveAttribute("aria-selected", "true");
    await expect(again.$(`${ROW_SELECTOR}[data-node-id="${NESTED_ID}"]`)).toHaveAttribute("aria-expanded", "false");
    await expect(again.$("#workspace-picker")).toHaveText(expect.stringContaining(basename(workspace)));
    expect(await invoke(again, "e2e_bounds")).toEqual(MOVED);
    const share = Number(await again.$("#sidebar").getAttribute("data-share"));
    expect(Math.abs(share - WIDENED_SIDEBAR)).toBeLessThan(SHARE_SLACK);
  });

  it("givenAnElectronProfile_whenLaunched_thenItsWorkspacesSessionAndWindowAreRead", async () => {
    // The recorded Electron profile, with its two roots pointed at copies of the fixture and the
    // first one's nodes renamed to the fixture's: everything else is the file Electron wrote.
    const profile = throwawayProfile();
    const payments = workspaceCopy();
    const other = workspaceCopy();
    const recorded = readFileSync(ELECTRON_STATE, "utf8")
      .replaceAll("/Users/someone/work/payments", payments)
      .replaceAll("/Users/someone/work/preman-ws", other)
      .replaceAll("/Users/someone/.preman/protos", sharedProtoRoot())
      .replaceAll("postman/collections/Payments HTTP/Health Check.request.yaml", ECHO_ID)
      .replaceAll("postman/collections/Payments HTTP/List Roles.request.yaml", PING_ID)
      .replaceAll("postman/collections/Payments HTTP/00 System", NESTED_ID)
      .replace('"body",\n                "content"', '"methodPath"')
      .replace('"value": "{\\n  \\"domain\\": \\"payment\\"\\n}"', `"value": "${PING_METHOD}"`);
    // Only the window is changed: the recorded 1447x900 does not fit a 1512x982 laptop panel, and
    // macOS pulls an oversized window back on screen, so the bounds read back would be the OS's.
    const profileState = JSON.parse(recorded) as { window: typeof RECORDED_BOUNDS };
    profileState.window = RECORDED_BOUNDS;
    writeFileSync(join(profile, STATE_FILE), JSON.stringify(profileState, null, 2));

    const { browser } = await start({ [PROFILE_ENV]: profile });
    await waitForTree(browser, FOLDED_ROW_COUNT);
    await browser.waitUntil(async () => (await tabs(browser)).ids.length === 2, {
      timeoutMsg: "the tabs never came back",
    });
    expect(await tabs(browser)).toEqual({ ids: [ECHO_ID, PING_ID], active: PING_ID });
    await expect(browser.$("#environment-select")).toHaveValue("LOCAL");
    await expect(browser.$(`${ROW_SELECTOR}[data-node-id="${NESTED_ID}"]`)).toHaveAttribute("aria-expanded", "false");
    await expect(browser.$("#request-tab-body")).toHaveAttribute("aria-selected", "true");
    await browser.$(`${TAB_SELECTOR}[data-node-id="${ECHO_ID}"]`).click();
    await expect(browser.$("#request-method-path")).toHaveValue(PING_METHOD);
    await expect(browser.$("#request-editor")).toHaveAttribute("data-dirty", "true");
    expect(await invoke(browser, "e2e_bounds")).toEqual(RECORDED_BOUNDS);

    // The picker lists both, newest first, and switching reads the other's session.
    await browser.$("#workspace-picker").click();
    // The menu renders a frame after the click; reading it at once can find it empty.
    const menuNames = () =>
      browser.execute(() =>
        [...document.querySelectorAll("[role=menuitem]")].map((item) => (item.textContent ?? "").trim()),
      );
    await browser.waitUntil(async () => (await menuNames()).length >= 2, {
      timeoutMsg: "the workspace menu never listed both workspaces",
    });
    const names = await menuNames();
    expect(names.slice(0, 2)).toEqual([basename(payments), basename(other)]);
    for (const item of await browser.$$("[role=menuitem]")) {
      if ((await item.getText()).startsWith(basename(other))) {
        await item.click();
        break;
      }
    }
    await expect(browser.$("#workspace-picker")).toHaveText(expect.stringContaining(basename(other)));
    await waitForTree(browser);

    // Settings Electron wrote and the shell does not read are written back as they were.
    const state = readState(profile);
    expect(state.lastUpdateCheckAt).toBe(1795849168818);
    expect(state.preferences).toMatchObject({
      autoCheckUpdates: true,
      themeId: "catppuccin-dark",
      background: "#302d41",
    });
    expect(state.activeRoot).toBe(other);
  });

  it("givenARunningApp_whenLaunchedAgainWithAnotherWorkspace_thenTheFirstOpensItAndTheSecondExits", async () => {
    const profile = throwawayProfile();
    const first = await start({ [PROFILE_ENV]: profile, [WORKSPACE_ENV]: workspaceCopy() });
    await waitForTree(first.browser);
    const other = workspaceCopy();

    const second = spawn(BINARY, [other], {
      env: { ...process.env, [PROFILE_ENV]: profile, [WORKSPACE_ENV]: "" },
      stdio: "ignore",
    });
    const code = await new Promise<number | null>((done) => second.once("exit", done));
    expect(code).toBe(0);
    await expect(first.browser.$("#workspace-picker")).toHaveText(expect.stringContaining(basename(other)));
    await waitForTree(first.browser);
    expect(readState(profile).activeRoot).toBe(other);
  });

  it("givenADirectoryThatIsNotAWorkspace_whenLaunchedWithIt_thenTheAppSaysSoAndOpensNothing", async () => {
    const stray = mkdtempSync(join(tmpdir(), "preman-not-a-workspace-"));
    const { browser } = await start({ [PROFILE_ENV]: throwawayProfile() }, [stray]);
    await browser.waitUntil(async () => ((await invoke<string[][]>(browser, "e2e_messages")) ?? []).length > 0, {
      timeoutMsg: "the refusal was never shown",
    });
    expect(await invoke(browser, "e2e_messages")).toEqual([
      [NOT_A_WORKSPACE, `Expected .postman/resources.yaml or postman/collections inside:\n${stray}`],
    ]);
    await expect(browser.$("#workspace-picker")).toHaveText(expect.stringContaining("No workspace"));
  });

  it("givenTheCreateMenuItem_whenANameIsGiven_thenTheWorkspaceIsMadeUnderHomeAndOpened", async () => {
    const home = mkdtempSync(join(tmpdir(), "preman-home-"));
    const { browser } = await start({ [PROFILE_ENV]: throwawayProfile(), HOME: home });
    // A menu event sent before the page listens is lost, as Electron's would be: send until heard.
    await browser.waitUntil(
      async () => {
        await invoke(browser, "e2e_menu", { id: "create-workspace" });
        return browser.$("#ask-dialog").isDisplayed();
      },
      { interval: MENU_RETRY_MS, timeoutMsg: "the page never answered the menu" },
    );
    await browser.$("#ask-name").setValue("a/b");
    await browser.$("#ask-submit").click();
    await expect(browser.$("#ask-name-refusal")).toHaveText(
      "A workspace name must be a single directory name: no slashes, no control characters, and not . or ..",
    );
    await browser.$("#ask-name").setValue("orders");
    await browser.$("#ask-submit").click();
    const root = join(home, ".local", "share", "preman", "workspace", "orders");
    await expect(browser.$("#workspace-picker")).toHaveText(expect.stringContaining("orders"));
    expect(existsSync(join(root, "postman", "collections"))).toBe(true);
  });

  it("givenTheMenuBar_whenRead_thenItHasElectronsMenusAndItems", async () => {
    const { browser } = await start({ [PROFILE_ENV]: throwawayProfile() });
    const menus = (await invoke<[string, string[]][]>(browser, "e2e_menu_items")) ?? [];
    const file = menus.find(([title]) => title === "File")?.[1];
    expect(file?.slice(0, 6)).toEqual([
      "New Request…",
      "Open Workspace…",
      "Create New Workspace…",
      "Migrate from Postman…",
      "Import from cURL or grpcurl…",
      "Copy as cURL or grpcurl",
    ]);
    expect(file).toEqual(expect.arrayContaining(["Close Tab", "Force Close Tab"]));
    expect(menus.map(([title]) => title).slice(-4)).toEqual(["File", "Edit", "View", "Window"]);
    const view = menus.find(([title]) => title === "View")?.[1] ?? [];
    expect(view).toEqual(expect.arrayContaining(["Reload", "Force Reload", "Actual Size", "Zoom In", "Zoom Out"]));
    if (process.platform === "darwin") {
      const app = menus[0]?.[1] ?? [];
      expect(app).toContain("Check for Updates…");
      expect(app).toContain("Settings…");
    }
  });

  it("givenOpenWorkspaceFromTheMenu_whenAFolderIsPicked_thenItOpens", async () => {
    const workspace = workspaceCopy();
    const { browser } = await start({ [PROFILE_ENV]: throwawayProfile() });
    await invoke(browser, "e2e_answer_dialog", { answer: [workspace] });
    await invoke(browser, "e2e_menu", { id: "open-workspace" });
    await expect(browser.$("#workspace-picker")).toHaveText(expect.stringContaining(basename(workspace)));
    await waitForTree(browser);
  });

  it("givenTheCloseTabMenu_whenNoTabIsOpen_thenTheWindowStaysOpen", async () => {
    const { browser } = await start({ [PROFILE_ENV]: throwawayProfile() });
    await invoke(browser, "e2e_menu", { id: "close-tab" });
    await expect(browser.$("#workspace-picker")).toBeExisting();
    await invoke(browser, "e2e_menu", { id: "force-close-tab" });
    await expect(browser.$("#workspace-picker")).toBeExisting();
  });

  it("givenAnEngineThatDies_whenItRestarts_thenTheWindowResumesAndTheFourthDeathIsReported", async () => {
    const workspace = workspaceCopy();
    const { browser } = await start({ [PROFILE_ENV]: throwawayProfile(), [WORKSPACE_ENV]: workspace });
    await waitForTree(browser);
    await openRow(browser, ECHO_ID);
    for (let death = 1; death <= ENGINE_RESPAWN_LIMIT + 1; death += 1) {
      const before = enginePids(workspace);
      expect(before).toHaveLength(1);
      process.kill(before[0] ?? 0, "SIGKILL");
      if (death > ENGINE_RESPAWN_LIMIT) break;
      await browser.waitUntil(
        () => {
          const now = enginePids(workspace);
          return now.length === 1 && now[0] !== before[0];
        },
        { timeoutMsg: `the engine was not restarted after death ${death}` },
      );
      // The window opens the workspace again on the new engine, with the tab it had.
      await browser.waitUntil(async () => !(await browser.$("#host-failure-alert").isExisting()), {
        timeoutMsg: "the window never resumed",
      });
      await waitForTree(browser);
      await expect(browser.$("#request-editor")).toHaveAttribute("data-node", ECHO_ID);
    }
    await expect(browser.$("#host-failure-alert")).toHaveText(
      expect.stringContaining(`the engine for ${workspace} stopped ${ENGINE_RESPAWN_LIMIT + 1} times`),
    );
    // The engine's state floats in the corner with its Reopen and no close (record 097).
    await expect(browser.$("#host-failure-alert [role=alert]").$("button=Reopen")).toBeDisplayed();
    const shots = process.env.PREMAN_SCREENSHOT_DIR;
    if (shots) {
      mkdirSync(shots, { recursive: true });
      // The picture is of the alert at rest, not mid-arrival.
      await browser.waitUntil(() =>
        browser.execute(() =>
          [...document.querySelectorAll("#host-failure-alert *")].every(
            (element) => element.getAnimations().length === 0,
          ),
        ),
      );
      await browser.saveScreenshot(join(shots, "host-failure-alert.png"));
    }
    expect(enginePids(workspace)).toEqual([]);
  });

  it("givenALaunch_whenTheLogIsRead_thenItHasTheStartAndTheEngineInTheProfilesLogFile", async () => {
    const profile = throwawayProfile();
    const workspace = workspaceCopy();
    const { browser } = await start({ [PROFILE_ENV]: profile, [WORKSPACE_ENV]: workspace });
    await waitForTree(browser);
    const info = await invoke<{ logFile: string; directory: string; appVersion: string }>(browser, "diagnostics");
    // A throwaway profile keeps its log beside it, never in ~/Library/Logs/preman.
    expect(info?.directory).toBe(join(profile, "logs"));
    expect(info?.logFile).toBe(join(profile, "logs", "preman.log"));
    const records = (await invoke<{ level: string; text: string }[]>(browser, "read_log")) ?? [];
    const texts = records.map((record) => record.text);
    expect(texts[0]).toMatch(/^preman starting: /);
    expect(texts).toContain(`${engineService(workspace)}: engine host started for ${workspace}`);
    expect(readFileSync(info?.logFile ?? "", "utf8")).toMatch(
      /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z INFO {2}preman starting: /,
    );
  });
});

/** `serviceName` in hosts.ts: the engine's name in the log. */
function engineService(root: string): string {
  return `preman-engine-${basename(root).replace(/[^A-Za-z0-9_-]+/g, "-")}`;
}
