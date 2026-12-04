import { execFileSync } from "node:child_process";
import {
  chmodSync,
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { expect } from "@wdio/globals";
import { remote } from "webdriverio";

import { launch, type Launched } from "../launch.js";
import { prepare } from "../wdio.conf.js";

// The command-line preman the app carries (record 101), end to end: Settings → Command line
// installs it, a terminal can run it, a newer app brings it up to date and Remove takes it away.
// The e2e build reads its stand-ins from the environment (`apps/desktop/src/cli.rs`): the CLI to
// carry, the folder it goes into, the folder the link goes into and the PATH a terminal starts
// with. A release build carries the real CLI and has none of them.
//
// Each test starts an app of its own: the one that brings the copy up to date must start after
// the older copy is in place.
const BUNDLED_ENV = "PREMAN_CLI_BUNDLED";
const HOME_ENV = "PREMAN_CLI_HOME";
const LINK_DIR_ENV = "PREMAN_CLI_LINK_DIR";
const SEARCH_PATH_ENV = "PREMAN_CLI_SEARCH_PATH";
const LOCALHOST = "127.0.0.1";
const OLD = "0.1.0";
const NEW = "99.0.0";
const PROTO = join("vendor", "google-protos", "google", "type", "money.proto");
// Windows puts the folder on the user's Path in the registry, which a spec must not touch.
const SUPPORTED = process.platform !== "win32";
// The app brings the copy up to date on a thread of its own, after its window is up.
const REFRESH_TIMEOUT_MS = 10_000;

type Browser = WebdriverIO.Browser;

interface App {
  launched: Launched;
  browser: Browser;
}

interface Folders {
  /** The CLI the app carries. */
  carried: string;
  home: string;
  bin: string;
  /** Where the link is: what a terminal runs. */
  command: string;
}

const running: App[] = [];

/** A CLI that only says its version, the way `preman --version` does. */
function cliScript(version: string): string {
  return `#!/bin/sh\necho ${version}\n`;
}

function folders(version: string): Folders {
  const root = mkdtempSync(join(tmpdir(), "preman-cli-"));
  const carried = join(root, "carried-preman");
  writeFileSync(carried, cliScript(version));
  const bin = join(root, "bin dir");
  mkdirSync(bin);
  return { carried, home: join(root, "data", "cli"), bin, command: join(bin, "preman") };
}

async function start(folders: Folders, searchPath: string): Promise<App> {
  const launched = await launch({
    env: {
      [BUNDLED_ENV]: folders.carried,
      [HOME_ENV]: folders.home,
      [LINK_DIR_ENV]: folders.bin,
      [SEARCH_PATH_ENV]: searchPath,
    },
  });
  const browser = await remote({
    hostname: LOCALHOST,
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

async function openCommandLine(browser: Browser): Promise<void> {
  await browser.$("#open-settings").click();
  await browser.$("#settings-tab-cli").click();
  await browser.$("#cli-status").waitForDisplayed();
}

async function installed(browser: Browser, expected: boolean): Promise<void> {
  await browser.waitUntil(
    async () => (await browser.$("#cli-status").getAttribute("data-installed")) === String(expected),
    {
      timeoutMsg: `#cli-status never said installed=${expected}`,
    },
  );
}

function run(command: string): string {
  return execFileSync(command, ["--version"], { encoding: "utf8" }).trim();
}

describe("the command-line preman", function () {
  before(function () {
    if (!SUPPORTED) this.skip();
  });

  afterEach(async () => {
    for (const app of running.splice(0)) {
      await app.browser.deleteSession().catch(() => undefined);
      await app.launched.stop();
    }
  });

  it("givenAFolderOnThePath_whenInstalled_thenATerminalRunsTheCarriedCopyAndRemoveTakesItAway", async () => {
    const dirs = folders(NEW);
    const { browser } = await start(dirs, dirs.bin);
    await openCommandLine(browser);
    await installed(browser, false);
    await expect(browser.$("#cli-status")).toHaveText(expect.stringContaining(`Install puts preman`));

    await browser.$("#cli-install").click();
    await installed(browser, true);
    await expect(browser.$("#cli-status")).toHaveText(`Installed at ${dirs.command}.`);
    await expect(browser.$("#cli-path-line")).not.toExist();
    expect(lstatSync(dirs.command).isSymbolicLink()).toBe(true);
    expect(readlinkSync(dirs.command)).toBe(join(dirs.home, "preman"));
    expect(run(dirs.command)).toBe(NEW);

    await browser.$("#cli-uninstall").click();
    await installed(browser, false);
    expect(existsSync(dirs.command)).toBe(false);
    expect(existsSync(dirs.home)).toBe(false);
  });

  it("givenAFolderNotOnThePath_whenInstalled_thenTheLineThatAddsItIsShown", async () => {
    const dirs = folders(NEW);
    const { browser } = await start(dirs, "/usr/bin:/bin");
    await openCommandLine(browser);
    await browser.$("#cli-install").click();
    await installed(browser, true);

    await expect(browser.$("#cli-status")).toHaveText(expect.stringContaining("a new terminal does not look in yet"));
    await expect(browser.$("#cli-path-line")).toHaveText(expect.stringContaining(`export PATH="${dirs.bin}:$PATH"`));
  });

  it("givenAnotherPremanEarlierOnThePath_whenInstalled_thenTheStatusNamesIt", async () => {
    const dirs = folders(NEW);
    const other = mkdtempSync(join(tmpdir(), "preman-cli-other-"));
    const npm = join(other, "preman");
    writeFileSync(npm, cliScript(OLD));
    chmodSync(npm, 0o755);
    const { browser } = await start(dirs, `${other}:${dirs.bin}`);
    await openCommandLine(browser);
    await browser.$("#cli-install").click();
    await installed(browser, true);

    await expect(browser.$("#cli-status")).toHaveText(
      `Installed at ${dirs.command}, but a new terminal runs ${npm} first.`,
    );
  });

  it("givenAnOlderInstalledCopy_whenANewerAppStarts_thenItBringsTheCopyUpToDate", async () => {
    const dirs = folders(OLD);
    const first = await start(dirs, dirs.bin);
    await openCommandLine(first.browser);
    await first.browser.$("#cli-install").click();
    await installed(first.browser, true);
    expect(run(dirs.command)).toBe(OLD);
    await first.browser.deleteSession().catch(() => undefined);
    await first.launched.stop();
    running.splice(running.indexOf(first), 1);

    writeFileSync(dirs.carried, cliScript(NEW));
    await start(dirs, dirs.bin);
    const deadline = Date.now() + REFRESH_TIMEOUT_MS;
    while (run(dirs.command) !== NEW && Date.now() < deadline) await new Promise((done) => setTimeout(done, 100));
    expect(run(dirs.command)).toBe(NEW);
    expect(readFileSync(join(dirs.home, "preman"), "utf8")).toBe(cliScript(NEW));
    // The protos the app ships go with every copy, so a linked CLI finds them beside itself.
    expect(existsSync(join(dirs.home, PROTO))).toBe(true);
  });
});
