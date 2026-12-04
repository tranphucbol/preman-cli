import { execFileSync } from "node:child_process";
import { createHash, generateKeyPairSync, sign, type KeyObject } from "node:crypto";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { createServer, type Server } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { expect } from "@wdio/globals";
import { remote } from "webdriverio";

import { launch, type Launched } from "../launch.js";
import { prepare } from "../wdio.conf.js";

// The updater end to end against a release this spec publishes: a local server answers for the
// GitHub release, signed with a key made here, and the install it replaces is a fake one in a
// directory whose name needs quoting. The e2e build reads the three stand-ins from its environment
// (`apps/desktop/src/updates.rs`); a release build has none of them.
//
// Each test starts an app of its own, as `live/lifecycle.e2e.ts` does: one of them quits it.
const MANIFEST_URL_ENV = "PREMAN_UPDATE_MANIFEST_URL";
const PUBLIC_KEY_ENV = "PREMAN_UPDATE_PUBLIC_KEY";
const INSTALL_PATH_ENV = "PREMAN_UPDATE_INSTALL_PATH";
const LOCALHOST = "127.0.0.1";
const MANIFEST_PATH = "/update-manifest.json";
const PAYLOAD_PATH = "/payload";
const NEWER = "99.0.0";
const MANIFEST_SCHEMA = 1;
const INSTALL_DIR = "My Apps";
const STAGING_PREFIX = ".preman-update-";
const BACKUP_SUFFIX = ".old";
const STATE_FILE = "state.json";
const UNVERIFIED = "This update could not be verified.";
// SWAP_WAIT_SECONDS in swap.rs, then the swap and the launch it ends with.
const SWAP_TIMEOUT_MS = 45_000;
const EXIT_TIMEOUT_MS = 10_000;
const POLL_MS = 100;
const MAC = process.platform === "darwin";
// The PowerShell swap needs a real executable to start; the unit tests cover its text there.
const SUPPORTED = MAC || process.platform === "linux";
// `eligibility.rs` offers updates only to what ADR-023 ships: no Linux arm64 build, so a copy in
// an arm64 box (record 098) is never offered one and only the refusal can be seen there.
const OFFERED = MAC || process.arch === "x64";

type Browser = WebdriverIO.Browser;

interface App {
  launched: Launched;
  browser: Browser;
}

interface Release {
  /** The manifest's bytes and the signature the server answers with. */
  manifest: string;
  signature: Buffer;
  payload: Buffer;
}

let server: Server;
let port = 0;
let release: Release | null = null;
/** How many times the manifest was asked for, so a test can tell a second check happened. */
let manifestReads = 0;
const running: App[] = [];

function keypair(): { privateKey: KeyObject; pem: string } {
  const { privateKey, publicKey } = generateKeyPairSync("ed25519");
  return { privateKey, pem: publicKey.export({ type: "spki", format: "pem" }).toString() };
}

const trusted = keypair();
const stranger = keypair();

function sleep(ms: number): Promise<void> {
  return new Promise((done) => setTimeout(done, ms));
}

/** An executable that leaves `marker` behind, saying which copy of the app ran. */
function launcherScript(version: string, marker: string): string {
  return `#!/bin/sh\necho ${version} > '${marker}'\n`;
}

/** What the app installs as: a bundle on macOS, the AppImage file on Linux. */
function writeInstall(root: string, version: string, marker: string): string {
  if (!MAC) {
    const file = join(root, "preman.AppImage");
    writeFileSync(file, launcherScript(version, marker));
    chmodSync(file, 0o755);
    return file;
  }
  const bundle = join(root, "preman.app");
  mkdirSync(join(bundle, "Contents", "MacOS"), { recursive: true });
  writeFileSync(
    join(bundle, "Contents", "Info.plist"),
    `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>preman</string>
<key>CFBundleIdentifier</key><string>dev.preman.e2e-update</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>${version}</string>
</dict></plist>
`,
  );
  const executable = join(bundle, "Contents", "MacOS", "preman");
  writeFileSync(executable, launcherScript(version, marker));
  chmodSync(executable, 0o755);
  return bundle;
}

/** The file installed copies say their version in: the executable itself. */
function installedText(install: string): string {
  return readFileSync(MAC ? join(install, "Contents", "MacOS", "preman") : install, "utf8");
}

/** The payload as the release publishes it: `ditto --keepParent` of the bundle, or the AppImage. */
function payloadFor(version: string, marker: string): Buffer {
  const build = mkdtempSync(join(tmpdir(), "preman-update-build-"));
  const made = writeInstall(build, version, marker);
  if (!MAC) return readFileSync(made);
  const zip = join(build, "preman-update.zip");
  execFileSync("ditto", ["-c", "-k", "--keepParent", made, zip]);
  return readFileSync(zip);
}

function publish(version: string, payload: Buffer, key: KeyObject = trusted.privateKey): void {
  const manifest = JSON.stringify(
    {
      schema: MANIFEST_SCHEMA,
      version,
      platform: process.platform,
      arch: process.arch,
      asset: {
        url: `http://${LOCALHOST}:${port}${PAYLOAD_PATH}`,
        sizeBytes: payload.length,
        sha256: hash(payload),
      },
      notesUrl: `https://github.com/tranphucbol/preman-cli/releases/tag/v${version}`,
    },
    null,
    2,
  );
  release = { manifest, signature: sign(null, Buffer.from(manifest), key), payload };
}

function hash(bytes: Buffer): string {
  return createHash("sha256").update(bytes).digest("hex");
}

function answer(path: string): Buffer | null {
  if (release === null) return null;
  if (path === MANIFEST_PATH) {
    manifestReads += 1;
    return Buffer.from(release.manifest);
  }
  if (path === `${MANIFEST_PATH}.sig`) return release.signature;
  if (path === PAYLOAD_PATH) return release.payload;
  return null;
}

async function start(install: string): Promise<App> {
  const launched = await launch({
    env: {
      [MANIFEST_URL_ENV]: `http://${LOCALHOST}:${port}${MANIFEST_PATH}`,
      [PUBLIC_KEY_ENV]: trusted.pem,
      [INSTALL_PATH_ENV]: install,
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

async function openUpdates(browser: Browser): Promise<void> {
  await browser.$("#open-settings").click();
  await browser.$("#settings-tab-updates").click();
  await browser.$("#updates").waitForDisplayed();
}

async function phase(browser: Browser, selector: string, expected: string): Promise<void> {
  await browser.waitUntil(async () => (await browser.$(selector).getAttribute("data-phase")) === expected, {
    timeoutMsg: `${selector} never reached ${expected}`,
  });
}

async function check(browser: Browser): Promise<void> {
  await browser.$("#update-check").click();
}

/** A fresh directory with an install of the running version in it, and the marker its copies write. */
function installDir(): { install: string; dir: string; marker: string } {
  const root = mkdtempSync(join(tmpdir(), "preman-update-"));
  const dir = join(root, INSTALL_DIR);
  mkdirSync(dir);
  const marker = join(root, "launched");
  return { install: writeInstall(dir, "0.1.0", marker), dir, marker };
}

describe("the updater", function () {
  before(async function () {
    if (!SUPPORTED) this.skip();
    server = createServer((request, response) => {
      const body = answer(request.url ?? "");
      if (body === null) {
        response.writeHead(404).end();
        return;
      }
      response.writeHead(200, { "content-length": body.length }).end(body);
    });
    await new Promise<void>((done) => server.listen(0, LOCALHOST, done));
    const address = server.address();
    port = typeof address === "object" && address !== null ? address.port : 0;
  });

  afterEach(async () => {
    release = null;
    for (const app of running.splice(0)) {
      // The one that installed has quit; its server would only be retried until it gave up.
      if (app.launched.child.exitCode === null) await app.browser.deleteSession().catch(() => undefined);
      await app.launched.stop();
    }
  });

  after(async () => {
    await new Promise<void>((done) => (server ? server.close(() => done()) : done()));
  });

  it("givenASignedNewerRelease_whenDownloadedAndInstalled_thenTheAppReplacesItselfAndStartsTheNewCopy", async function () {
    if (!OFFERED) this.skip();
    const { install, dir, marker } = installDir();
    publish(NEWER, payloadFor(NEWER, marker));
    const { browser, launched } = await start(install);
    await openUpdates(browser);
    await expect(browser.$("#update-running")).toHaveText("preman 0.1.0");
    await check(browser);

    await phase(browser, "#update-chip", "available");
    await expect(browser.$("#update-status")).toHaveText(expect.stringContaining(`Version ${NEWER} is available`));
    await browser.$("#update-chip").click();
    await phase(browser, "#update-chip", "ready");
    await expect(browser.$("#update-chip")).toHaveText(expect.stringContaining("Restart to update"));
    await expect(browser.$("#update-install")).toBeDisplayed();
    // Staged beside the install, so the swap is two renames on one volume.
    expect(readdirSync(dir).filter((name) => name.startsWith(STAGING_PREFIX))).toHaveLength(1);
    expect(installedText(install)).toContain("0.1.0");

    // Not awaited in the page: the app quits a moment after the command answers.
    await browser.execute(() => document.getElementById("update-install")?.click());
    const exitDeadline = Date.now() + EXIT_TIMEOUT_MS;
    while (launched.child.exitCode === null && Date.now() < exitDeadline) await sleep(POLL_MS);
    expect(launched.child.exitCode).toBe(0);

    const swapDeadline = Date.now() + SWAP_TIMEOUT_MS;
    while (!existsSync(marker) && Date.now() < swapDeadline) await sleep(POLL_MS);
    expect(readFileSync(marker, "utf8").trim()).toBe(NEWER);
    expect(installedText(install)).toContain(NEWER);
    expect(readdirSync(dir).sort()).toEqual([MAC ? "preman.app" : "preman.AppImage"]);
    expect(existsSync(`${install}${BACKUP_SUFFIX}`)).toBe(false);
  });

  it("givenAManifestSignedByAnotherKey_whenChecked_thenNothingIsOfferedAndTheInstallIsUntouched", async () => {
    const { install, dir, marker } = installDir();
    publish(NEWER, payloadFor(NEWER, marker), stranger.privateKey);
    const { browser } = await start(install);
    await openUpdates(browser);
    await check(browser);

    await phase(browser, "#update-status", "failed");
    await expect(browser.$("#update-status")).toHaveText(UNVERIFIED);
    await expect(browser.$("#update-chip")).not.toExist();
    expect(readdirSync(dir)).toEqual([MAC ? "preman.app" : "preman.AppImage"]);
  });

  it("givenAnOfferedRelease_whenSkipped_thenItIsRememberedAndNotOfferedAgain", async function () {
    if (!OFFERED) this.skip();
    const { install, marker } = installDir();
    publish(NEWER, payloadFor(NEWER, marker));
    const { browser, launched } = await start(install);
    await openUpdates(browser);
    await check(browser);
    await phase(browser, "#update-status", "available");

    await browser.$("#update-skip").click();
    await phase(browser, "#update-status", "current");
    await expect(browser.$("#update-chip")).not.toExist();
    const state = JSON.parse(readFileSync(join(launched.profile, STATE_FILE), "utf8")) as {
      skippedUpdateVersion?: string;
    };
    expect(state.skippedUpdateVersion).toBe(NEWER);

    const reads = manifestReads;
    await check(browser);
    await browser.waitUntil(() => manifestReads > reads, { timeoutMsg: "the second check never asked" });
    await phase(browser, "#update-status", "current");
    await expect(browser.$("#update-chip")).not.toExist();
  });

  it("givenTheMenuItem_whenChosen_thenSettingsOpensOnTheCheckItStarted", async function () {
    if (!OFFERED) this.skip();
    const { install, marker } = installDir();
    publish(NEWER, payloadFor(NEWER, marker));
    const { browser } = await start(install);
    // The page listens for menu picks once it has mounted; a pick before then reaches nobody.
    await browser.$("#open-settings").waitForDisplayed();

    await browser.execute(() => {
      void (
        window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string, a: unknown) => Promise<unknown> } }
      ).__TAURI_INTERNALS__.invoke("e2e_menu", { id: "check-for-updates" });
    });
    await browser.$("#updates").waitForDisplayed();
    await phase(browser, "#update-status", "available");
    await phase(browser, "#update-chip", "available");
  });
});
