import { existsSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { $, $$, browser, expect } from "@wdio/globals";
import { Key } from "webdriverio";

import { TAB_SELECTOR, pickItem, rightClick, row, rowNames, waitForTree } from "../support.js";

// The panes Electron opens over the window, against a real workspace: import, workspace search,
// the command palette, and the gestures that open what they created (create, duplicate).
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const COLLECTION = join(WORKSPACE, "postman", "collections", "payment");
const NESTED = join(COLLECTION, "nested");
const FIXTURE_ROW_COUNT = 7;
const COMMAND = "curl 'https://api.example.com/orders' -H 'accept: application/json'";
const IMPORTED_URL = "https://api.example.com/orders";
const DISK_TIMEOUT_MS = 10_000;

async function activeTab(): Promise<string | null> {
  return browser.execute((selector: string) => {
    return document.querySelector(`${selector}[aria-selected=true]`)?.getAttribute("title") ?? null;
  }, TAB_SELECTOR);
}

async function waitForActiveTab(title: string): Promise<void> {
  await browser.waitUntil(async () => (await activeTab()) === title, {
    timeoutMsg: `the active tab never became ${title}; it is ${await activeTab()}`,
  });
}

/** Replaces whatever the import box holds (the clipboard's command, if it had one) and commits. */
async function typeCommand(command: string): Promise<void> {
  await $("#import-text .cm-content").click();
  await browser.keys([Key.Command, "a"]);
  await browser.keys(Key.Backspace);
  await browser.keys(command);
  // The box plans on leaving it, as Electron's does on blur.
  await $("#import-pane h2").click();
}

function filesHolding(directory: string, text: string): string[] {
  return readdirSync(directory)
    .filter((name) => name.endsWith(".request.yaml"))
    .filter((name) => readFileSync(join(directory, name), "utf8").includes(text));
}

describe("the panes over the window", () => {
  before(async () => {
    await waitForTree(FIXTURE_ROW_COUNT);
  });

  // A failed test must not leave its dialog over the next one.
  afterEach(async () => {
    for (const pane of ["#import-pane", "#command-palette", "#ask-dialog"]) {
      if (await $(pane).isExisting()) await browser.keys(Key.Escape);
    }
  });

  it("givenACurlCommand_whenImported_thenTheRequestIsWrittenAndOpened", async () => {
    await $("#import-request").click();
    await $("#import-pane").waitForExist();
    await typeCommand(COMMAND);
    await expect($("#import-contents")).toHaveAttribute("data-contents", expect.stringContaining(IMPORTED_URL));
    await expect($("#import-summary")).toHaveText(expect.stringContaining(IMPORTED_URL));
    await expect($("#import-destination")).toHaveValue("postman/collections/payment");
    await $("#import-name").setValue("Orders");
    await $("#import-submit").click();

    await expect($("#import-pane")).not.toExist();
    await waitForActiveTab("Orders");
    expect(await rowNames()).toContain("Orders");
    expect(filesHolding(COLLECTION, IMPORTED_URL)).toEqual(["Orders.request.yaml"]);
  });

  it("givenAFolderContextMenu_whenImportIsChosen_thenTheFolderIsTheDestination", async () => {
    await rightClick("nested");
    await pickItem("Import from cURL or grpcurl…");
    await $("#import-pane").waitForExist();
    await typeCommand("curl https://api.example.com/refunds -X POST --data '{}'");
    await expect($("#import-destination")).toHaveValue("postman/collections/payment/nested");
    await expect($("#import-summary")).toHaveText(expect.stringContaining("POST"));
    await $("#import-submit").click();
    await expect($("#import-pane")).not.toExist();
    await browser.waitUntil(() => Promise.resolve(filesHolding(NESTED, "refunds").length === 1), {
      timeout: DISK_TIMEOUT_MS,
      timeoutMsg: "the import never reached nested/",
    });
  });

  it("givenAnUnparsableCommand_whenPlanned_thenTheRefusalIsShownAndImportStaysOff", async () => {
    await $("#import-request").click();
    await $("#import-pane").waitForExist();
    await typeCommand("wget https://example.com");
    await expect($("#import-rejected")).toBeDisplayed();
    await expect($("#import-submit")).toBeDisabled();
    await browser.keys(Key.Escape);
    await expect($("#import-pane")).not.toExist();
  });

  it("givenCmdShiftF_whenAQueryIsRun_thenMatchesListAndOneOpens", async () => {
    await browser.keys([Key.Command, Key.Shift, "f"]);
    await expect($("#sidebar-title")).toHaveText("Search");
    await expect($("#workspace-search")).toBeFocused();
    await $("#workspace-search").setValue("EchoService.Echo");
    await browser.keys(Key.Enter);
    await expect($("#search-summary")).toHaveText(expect.stringMatching(/^\d+ match/));
    const hit = $("#search-results [data-node-id='postman/collections/payment/Echo.request.yaml']");
    await hit.click();
    await waitForActiveTab("Echo");
    await browser.keys(Key.Escape);
    await expect($("#sidebar-title")).toHaveText("Collections");
  });

  it("givenCmdK_whenARequestIsTyped_thenEnterOpensIt", async () => {
    await browser.keys([Key.Command, "k"]);
    await expect($("#palette-input")).toBeFocused();
    await $("#palette-input").setValue("deep");
    await expect($("#palette-rows [data-index='0']")).toHaveAttribute("data-kind", "request");
    await browser.keys(Key.Enter);
    await expect($("#command-palette")).not.toExist();
    await waitForActiveTab("Deep Echo");
  });

  it("givenThePalette_whenACommandIsChosen_thenItRuns", async () => {
    await browser.keys([Key.Command, "k"]);
    await $("#palette-input").setValue("settings");
    await $("#palette-rows [data-id='settings']").click();
    await expect($("#settings")).toBeDisplayed();
    await $("#close-settings").click();
    await expect($("#settings")).not.toExist();
  });

  it("givenTheCreateButton_whenARequestIsMade_thenItOpens", async () => {
    await $("#create-node").click();
    await $("#ask-create-name").setValue("Made Here");
    await $("#ask-submit").click();
    await waitForActiveTab("Made Here");
    expect(await rowNames()).toContain("Made Here");
  });

  it("givenARequest_whenDuplicated_thenTheCopyLandsBelowAndOpens", async () => {
    const before = await rowNames();
    await rightClick("Echo");
    await pickItem("Duplicate");
    await browser.waitUntil(async () => (await $$("[role=treeitem]").length) === before.length + 1, {
      timeoutMsg: "the copy never reached the tree",
    });
    const after = await rowNames();
    const copy = after[after.indexOf("Echo") + 1] ?? "";
    expect(before).not.toContain(copy);
    await waitForActiveTab(copy);
    await expect(row(copy)).toHaveAttribute("aria-selected", "true");
  });

  it("givenAnOpenRequest_whenItsFileGoesFromOutside_thenTheTabStaysWithTheOrphanBanner", async () => {
    const file = join(COLLECTION, "Gone.request.yaml");
    const ping = readFileSync(join(COLLECTION, "Ping.request.yaml"), "utf8");
    writeFileSync(file, ping.replace("name: Ping", "name: Gone"));
    await row("Gone").waitForExist({ timeout: DISK_TIMEOUT_MS });
    await row("Gone").click();
    await waitForActiveTab("Gone");
    await expect($("#breadcrumb")).toExist();

    rmSync(file);
    await expect($("#orphan-banner")).toHaveText(
      expect.stringContaining("This file is gone from disk. Saving will write it back."),
    );
    await expect($("#orphan-banner")).toHaveText(expect.stringContaining(file));
    await expect(row("Gone")).not.toExist();
    expect(await activeTab()).toBe("Gone");
    // Its breadcrumb would point into a tree without it.
    await expect($("#breadcrumb")).not.toExist();
    expect(existsSync(file)).toBe(false);
  });
});
