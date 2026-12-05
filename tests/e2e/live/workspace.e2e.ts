import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { $, $$, browser, expect } from "@wdio/globals";
import { ROW_SELECTOR, open, pick, pickItem, rightClick, row, rowNames, settled, waitForTree } from "../support.js";

// A throwaway copy of tests/fixtures/ws that wdio.live.conf.ts made and the app opened.
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const COLLECTION = join(WORKSPACE, "postman", "collections", "payment");
const PING_FILE = join(COLLECTION, "Ping.request.yaml");
const ENVIRONMENTS = join(WORKSPACE, "postman", "environments");
const ENVIRONMENT_FILE = join(ENVIRONMENTS, "LOCAL.environment.yaml");
const FIXTURE_ROWS = ["payment", "Ping", "Echo", "Legacy Http", "Descriptor Only", "nested", "Deep Echo"];
const PING_URL = 'url: "{{grpc_url}}"';
/** Every line of Ping but its url, which each test below rewrites. */
const PING_REST = ["methodPath: test.echo.EchoService.Ping", "  # Never sent. `Echo` covers the entries", "order: 10"];
// The watcher's debounce, the reconcile and the push: generous, since a slow disk only delays.
const DISK_TIMEOUT_MS = 10_000;
const SETTLE_PAUSE_MS = 100;

function ping(): string {
  return readFileSync(PING_FILE, "utf8");
}

/** Rewrites Ping's url the way an editor outside the app would: the whole file, in place. */
function writeOutside(url: string): void {
  writeFileSync(PING_FILE, ping().replace(/^url: .*$/m, `url: ${url}`));
}

async function editAuthority(value: string): Promise<void> {
  await $("#request-authority").setValue(value);
  // Fields commit on blur: move the focus to the next field, as a reader would.
  await $("#request-method-path").click();
  await expect($("#request-editor")).toHaveAttribute("data-dirty", "true");
}

async function waitForFile(path: string, present: boolean): Promise<void> {
  await browser.waitUntil(() => Promise.resolve(existsSync(path) === present), {
    timeout: DISK_TIMEOUT_MS,
    timeoutMsg: `${path} never ${present ? "appeared" : "went away"}`,
  });
}

describe("a real workspace", () => {
  it("givenTheFixtureCopy_whenOpened_thenTheTreeIsReadFromDisk", async () => {
    expect(WORKSPACE).not.toBe("");
    await waitForTree(FIXTURE_ROWS.length);
    expect(await rowNames()).toEqual(FIXTURE_ROWS);
    expect(ping()).toContain(PING_URL);
  });

  it("givenAnEditedField_whenSaved_thenTheBytesOnDiskChangeOnlyThere", async () => {
    const before = ping();
    await open("Ping");
    await expect($("#request-authority")).toHaveValue("{{grpc_url}}");
    await editAuthority("localhost:50051");
    await $("#request-save").click();
    await expect($("#request-editor")).toHaveAttribute("data-dirty", "false");

    const after = ping();
    expect(after).toContain("url: localhost:50051");
    expect(after).not.toContain(PING_URL);
    for (const line of PING_REST) expect(after).toContain(line);
    // One line changed: comments, order and the block scalars are the file's own (ADR-013).
    expect(after.split("\n").length).toBe(before.split("\n").length);
  });

  it("givenACleanTab_whenTheFileChangesOutside_thenTheTabReadsItAgain", async () => {
    writeOutside("outside:1");
    await browser.waitUntil(async () => (await $("#request-authority").getValue()) === "outside:1", {
      timeout: DISK_TIMEOUT_MS,
      timeoutMsg: "the clean tab never followed the file",
    });
    await expect($("#conflict-banner")).not.toBeExisting();
    await expect($("#request-editor")).toHaveAttribute("data-dirty", "false");
  });

  it("givenADirtyTab_whenTheFileChangesOutside_thenTakeTheirsReplacesTheEdit", async () => {
    await editAuthority("mine:1");
    writeOutside("theirs:1");
    await expect($("#conflict-banner")).toBeDisplayed({ wait: DISK_TIMEOUT_MS });
    await expect($("#conflict-banner")).toHaveText(
      expect.stringContaining("This file changed on disk while you were editing it."),
    );
    await $("#conflict-theirs").click();
    await expect($("#conflict-banner")).not.toBeExisting();
    await expect($("#request-authority")).toHaveValue("theirs:1");
    await expect($("#request-editor")).toHaveAttribute("data-dirty", "false");
  });

  it("givenADirtyTab_whenTheFileChangesOutside_thenKeepMineSavesOverIt", async () => {
    await editAuthority("mine:2");
    writeOutside("theirs:2");
    await expect($("#conflict-banner")).toBeDisplayed({ wait: DISK_TIMEOUT_MS });
    await $("#conflict-mine").click();
    await expect($("#conflict-banner")).not.toBeExisting();
    await expect($("#request-authority")).toHaveValue("mine:2");
    await expect($("#request-editor")).toHaveAttribute("data-dirty", "true");
    await $("#request-save").click();
    await expect($("#request-editor")).toHaveAttribute("data-dirty", "false");
    expect(ping()).toContain("url: mine:2");
  });

  it("givenARow_whenRenamedFromTheSidebar_thenTheFileIsRenamed", async () => {
    await rightClick("Echo");
    await pickItem("Rename");
    await $("#ask-name").setValue("Echo Two");
    await $("#ask-submit").click();
    await waitForFile(join(COLLECTION, "Echo Two.request.yaml"), true);
    await waitForFile(join(COLLECTION, "Echo.request.yaml"), false);
    await expect(row("Echo Two")).toBeDisplayed({ wait: DISK_TIMEOUT_MS });
    await expect(row("Echo")).not.toBeExisting();
  });

  it("givenARow_whenDeletedFromTheSidebar_thenTheFileIsGone", async () => {
    await rightClick("Descriptor Only");
    await pickItem("Delete");
    await expect($("#ask-dialog")).toHaveText(expect.stringContaining("The request file is removed from disk."));
    await $("#ask-submit").click();
    await waitForFile(join(COLLECTION, "Descriptor Only.request.yaml"), false);
    await browser.waitUntil(async () => (await $$(ROW_SELECTOR).length) === FIXTURE_ROWS.length - 1, {
      timeout: DISK_TIMEOUT_MS,
      timeoutMsg: "the deleted row never left the tree",
    });
  });

  it("givenARowDraggedOntoAFolder_whenDropped_thenTheFileMovesIntoIt", async () => {
    const source = await settled("Legacy Http");
    const size = await row("Legacy Http").getSize();
    const target = await settled("nested");
    const x = Math.round(source.x + size.width / 2);
    const fromY = Math.round(source.y + size.height / 2);
    const toY = Math.round(target.y + size.height / 2);
    await browser
      .action("pointer")
      .move({ x, y: fromY })
      .down()
      .move({ x, y: fromY + 6, duration: 50 })
      .move({ x, y: toY, duration: 100 })
      .up()
      .perform();
    await waitForFile(join(COLLECTION, "nested", "Legacy Http.request.yaml"), true);
    await waitForFile(join(COLLECTION, "Legacy Http.request.yaml"), false);
    await browser.waitUntil(async () => (await row("Legacy Http").getAttribute("aria-level")) === "3", {
      timeout: DISK_TIMEOUT_MS,
      timeoutMsg: "the moved row never appeared under nested",
    });
  });

  it("givenATokenInAField_whenItsPillIsClicked_thenTheTokenBoxSaysWhereItResolves", async () => {
    await pick("#environment-select", "LOCAL");
    await open("Echo Two");
    // The tab is active before its document is painted: click the pill of Echo Two, once it rests.
    await expect($("#request-editor")).toHaveAttribute("data-node", expect.stringContaining("Echo Two.request.yaml"));
    const pill = $("#request-editor [data-token-from]");
    await expect(pill).toBeExisting();
    let at = await pill.getLocation();
    await browser.waitUntil(async () => {
      await browser.pause(SETTLE_PAUSE_MS);
      const next = await pill.getLocation();
      const still = next.x === at.x && next.y === at.y;
      at = next;
      return still;
    });
    const size = await pill.getSize();
    await browser
      .action("pointer")
      .move({ x: Math.round(at.x + size.width / 2), y: Math.round(at.y + size.height / 2) })
      .down()
      .up()
      .perform();
    await expect($("#token-box")).toBeDisplayed();
    await expect($("#token-box")).toHaveAttribute("data-token", "grpc_url");
    await expect($("#token-value")).toHaveValue("");
    await browser.keys("Escape");
    await expect($("#token-box")).not.toBeExisting();
  });

  it("givenAMessageWithTokens_whenPreviewed_thenTheEngineResolvesThem", async () => {
    await $("#request-tab-body").click();
    await $("#body-view-preview").click();
    await expect($("#body-preview")).toBeDisplayed();
    await browser.waitUntil(async () => (await $("#body-preview .cm-content").getText()).includes('"hello '), {
      timeout: DISK_TIMEOUT_MS,
      timeoutMsg: "the preview never resolved {{greeting}}",
    });
    expect(await $("#body-preview .cm-content").getText()).not.toContain("{{greeting}}");
    await $("#body-view-edit").click();
  });

  it("givenACollection_whenEditedFromTheSidebar_thenItsEditorOpensOnItsSections", async () => {
    await rightClick("payment");
    await pickItem("Edit collection");
    await expect($("#group-editor")).toBeDisplayed();
    const labels = await browser.execute(() =>
      [...document.querySelectorAll("#group-editor [role=tab]")].map((tab) => tab.textContent ?? ""),
    );
    expect(labels).toEqual(["Auth", "Variables", "YAML"]);
    await $("#group-tab-yaml").click();
    await expect($("#group-editor .cm-content")).toHaveText(expect.stringContaining("$kind: collection"));
  });

  it("givenTheVariablesOverlay_whenAValueIsEdited_thenTheEnvironmentFileChanges", async () => {
    await pick("#environment-select", "LOCAL");
    await $("#environment-variables").click();
    await expect($("#variables-environment")).toHaveText("LOCAL");
    const cell = $("input[aria-label='greeting in LOCAL']");
    await expect(cell).toHaveValue("hello");
    await cell.setValue("howdy");
    await $("#variables-add-key").click();
    await browser.waitUntil(() => Promise.resolve(readFileSync(ENVIRONMENT_FILE, "utf8").includes("value: howdy")), {
      timeout: DISK_TIMEOUT_MS,
      timeoutMsg: "the environment file never took the value",
    });
    // The comments the fixture promises survive the writeback (ADR-013).
    expect(readFileSync(ENVIRONMENT_FILE, "utf8")).toContain("# Comments and key order here must survive a writeback.");
    await $("#variables-close").click();
    await expect($("#variables-pane")).not.toBeExisting();

    // The strip stays above the overlay, and looking at a tab is a request to see the editor.
    await $("#environment-variables").click();
    await expect($("#variables-pane")).toBeDisplayed();
    await $("#tab-strip [role=tab][aria-selected=true]").click();
    await expect($("#variables-pane")).not.toBeExisting();
    await expect($("#request-editor, #group-editor")).toBeDisplayed();
  });

  it("givenTheChosenEnvironment_whenRenamedFromTheSidebar_thenTheFileIsRenamedAndStaysChosen", async () => {
    await rightClickEnvironment("LOCAL");
    await pickItem("Rename");
    await $("#ask-name").setValue("STAGING");
    await $("#ask-submit").click();
    await waitForFile(join(ENVIRONMENTS, "STAGING.environment.yaml"), true);
    await waitForFile(ENVIRONMENT_FILE, false);
    await expect($("#sidebar-environments [data-environment='STAGING'] [role=radio]")).toHaveAttribute(
      "aria-checked",
      "true",
      { wait: DISK_TIMEOUT_MS },
    );
    await expect($("#environment-select")).toHaveText(expect.stringContaining("STAGING"));
  });

  it("givenAnEnvironment_whenDeletedFromTheSidebar_thenTheFileIsGoneAndNoneIsChosen", async () => {
    await rightClickEnvironment("STAGING");
    await pickItem("Delete");
    await expect($("#ask-dialog")).toHaveText(expect.stringContaining("The environment file is removed from disk."));
    await $("#ask-submit").click();
    await waitForFile(join(ENVIRONMENTS, "STAGING.environment.yaml"), false);
    await expect($("#sidebar-environments [data-environment='STAGING']")).not.toBeExisting({ wait: DISK_TIMEOUT_MS });
    await expect($("#environment-select")).toHaveText(expect.stringContaining("No environment"));
  });

  it("givenNoEnvironment_whenRightClicked_thenNoMenuOpens", async () => {
    await rightClickEnvironment("");
    await expect($("[role=menu]")).not.toBeExisting();
  });
});

/** `rightClick` for a row of the Environments section, named by its environment. */
async function rightClickEnvironment(name: string): Promise<void> {
  const target = $(`#sidebar-environments [data-environment='${name}']`);
  const at = await target.getLocation();
  const size = await target.getSize();
  await browser.execute(
    (selector: string, x: number, y: number) => {
      const element = document.querySelector(selector);
      if (!element) throw new Error(`no environment row ${selector}`);
      element.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: x, clientY: y }));
    },
    `#sidebar-environments [data-environment='${name}']`,
    Math.round(at.x + size.width / 3),
    Math.round(at.y + size.height / 2),
  );
}
