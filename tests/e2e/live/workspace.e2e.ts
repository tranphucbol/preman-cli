import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { $, $$, browser, expect } from "@wdio/globals";
import { ROW_SELECTOR, open, pick, pickItem, rightClick, row, rowNames, settled, waitForTree } from "../support.js";

// A throwaway copy of tests/fixtures/ws that wdio.live.conf.ts made and the app opened.
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const COLLECTION = join(WORKSPACE, "postman", "collections", "payment");
const PING_FILE = join(COLLECTION, "Ping.request.yaml");
const ENVIRONMENTS = join(WORKSPACE, "postman", "environments");
const ENVIRONMENT_FILE = join(ENVIRONMENTS, "LOCAL.environment.yaml");
const GLOBALS_FILE = join(WORKSPACE, "postman", "globals", "workspace.globals.yaml");
const FIXTURE_ROWS = ["payment", "Ping", "Echo", "Legacy Http", "Descriptor Only", "nested", "Deep Echo"];
const PING_URL = 'url: "{{grpc_url}}"';
/** Every line of Ping but its url, which each test below rewrites. */
const PING_REST = ["methodPath: test.echo.EchoService.Ping", "  # Never sent. `Echo` covers the entries", "order: 10"];
// The watcher's debounce, the reconcile and the push: generous, since a slow disk only delays.
const DISK_TIMEOUT_MS = 10_000;
const SETTLE_PAUSE_MS = 100;
const TYPED_URL = "localhost:50052";
// The token box's status line, as apps/web/src/token_box.rs words it.
const UNSAVED_HINT = "Enter to save";
const SAVED = "Saved";
const MOVED = "Moved";
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;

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
    await clickPill("#request-editor [data-token-from]");
    await expect($("#token-box")).toHaveAttribute("data-token", "grpc_url");
    await expect($("#token-value")).toHaveValue("");
    await expect($("#token-status")).toHaveText("");
    await browser.keys("Escape");
    await expect($("#token-box")).not.toBeExisting();
  });

  it("givenTheTokenBox_whenAValueIsTypedAndEntered_thenItSaysUnsavedThenSaved", async () => {
    await clickPill("#request-editor [data-token-from]");
    await $("#token-value").setValue(TYPED_URL);
    await expect($("#token-status")).toHaveText(UNSAVED_HINT);
    await screenshot("token-box-unsaved.png");
    await browser.keys("Enter");
    await expect($("#token-status")).toHaveText(SAVED);
    await screenshot("token-box-saved.png");
    await waitForEnvironment((text) => text.includes(TYPED_URL));
    await expect($("#token-value")).toHaveValue(TYPED_URL);

    // Back to the empty value the fixture holds, so the tests below read it as it was.
    await $("#token-value").clearValue();
    await browser.keys("Enter");
    await expect($("#token-status")).toHaveText(SAVED);
    await waitForEnvironment((text) => !text.includes(TYPED_URL));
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

  // Echo Two's one entry is `x-request-id: {{$guid}}`; the test adds one that half resolves and
  // takes it away again, so the file on disk never sees it.
  it("givenMetadataWithTokens_whenPreviewed_thenTheEngineResolvesEachValue", async () => {
    await $("#request-tab-params").click();
    await $('[aria-label="New metadata entry"]').setValue("x-greeting");
    await browser.keys("Enter");
    const values = $$('[aria-label="metadata entry value"]');
    await browser.waitUntil(async () => (await values.length) === 2, {
      timeout: DISK_TIMEOUT_MS,
      timeoutMsg: "the new entry never got its row",
    });
    await values[1].setValue("{{greeting}} {{nope}}");
    await $('[aria-label="metadata entry key"]').click();

    await $("#params-view-preview").click();
    await expect($("#params-preview")).toBeDisplayed();
    const greeting = $('#params-preview [data-key="x-greeting"]');
    await expect(greeting).toHaveAttribute("data-resolved", "hello {{nope}}", { wait: DISK_TIMEOUT_MS });
    await expect(greeting.$("[data-unresolved]")).toHaveText("{{nope}}");
    await expect($('#params-preview [data-key="x-request-id"]')).toHaveAttribute(
      "data-resolved",
      expect.stringMatching(/^[0-9a-f]{8}-[0-9a-f]{4}-/),
    );
    await expect($("#params-preview")).toHaveText(expect.stringContaining("Not defined in LOCAL: {{nope}}"));
    await expect($("#params-preview-environment")).toHaveText("Resolved in LOCAL");
    await screenshot("params-preview.png");

    await $("#params-view-edit").click();
    await expect($("#params-preview")).not.toBeExisting();
    await screenshot("params-edit.png");

    // A switched-off entry is not sent, so its unresolved token no longer warns.
    await $('[aria-label="Include x-greeting"]').click();
    await $("#params-view-preview").click();
    await expect($('#params-preview [data-key="x-greeting"]')).toHaveAttribute("data-sent", "false");
    await expect($('#params-preview [data-key="x-request-id"]')).toHaveAttribute(
      "data-resolved",
      expect.stringMatching(/^[0-9a-f]{8}-[0-9a-f]{4}-/),
      { wait: DISK_TIMEOUT_MS },
    );
    await expect($("#params-preview")).not.toHaveText(expect.stringContaining("Not defined in LOCAL"));
    await screenshot("params-preview-not-sent.png");

    await $("#params-view-edit").click();
    await $('[aria-label="Remove x-greeting"]').click();
    await browser.waitUntil(async () => (await $$('[aria-label="metadata entry value"]').length) === 1, {
      timeout: DISK_TIMEOUT_MS,
      timeoutMsg: "the added entry never went away",
    });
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

  // A gRPC request has no Auth tab; the collection's Auth pane is the same one an HTTP request shows.
  it("givenATokenInABearerToken_whenItsPillIsClicked_thenTheTokenBoxOpens", async () => {
    await $("#group-tab-auth").click();
    await pick("#auth-type", "bearer");
    await $("#auth-credential-token").setValue("{{greeting}}");
    await $("#auth-pane").click();
    await clickPill("#auth-pane [data-token-from]");
    await expect($("#token-box")).toHaveAttribute("data-token", "greeting");
    await expect($("#token-value")).toHaveValue("hello");
    await screenshot("token-box-bearer-token.png");
    await browser.keys("Escape");
    await expect($("#token-box")).not.toBeExisting();
  });

  it("givenANameDefinedNowhere_whenAddedToGlobals_thenTheGlobalsFileTakesIt", async () => {
    await $("#auth-credential-token").setValue("{{added_global}}");
    await $("#auth-pane").click();
    await clickPill("#auth-pane [data-token-from]");
    await expect($("#token-box")).toHaveAttribute("data-token", "added_global");
    await $("#token-define-value").setValue("from-the-box");
    await $("#token-add-to").click();
    await expect($("#token-add-environment")).toHaveText("LOCAL", { containing: true });
    await expect($("#token-add-collection")).toBeDisplayed();
    await expect($("#token-add-globals")).toBeDisplayed();
    await screenshot("token-box-add-to.png");
    await $("#token-add-globals").click();
    await waitForText(GLOBALS_FILE, (text) => text.includes("added_global") && text.includes("from-the-box"));
    await expect($("#token-value")).toHaveValue("from-the-box");
    await expect($("#token-status")).toHaveText(SAVED);
    await screenshot("token-box-added-to-globals.png");
    await browser.keys("Escape");
    await expect($("#token-box")).not.toBeExisting();
  });

  it("givenANameDefinedNowhere_whenSwitchEnvironmentIsPressed_thenTheEnvironmentsOpenInTheBox", async () => {
    await $("#auth-credential-token").setValue("{{defined_nowhere}}");
    await $("#auth-pane").click();
    await clickPill("#auth-pane [data-token-from]");
    await $("#token-switch-environment").click();
    const local = $("#token-environments [data-environment='LOCAL']");
    await expect(local).toHaveAttribute("aria-pressed", "true");
    await screenshot("token-box-switch-environment.png");
    await local.click();
    await expect($("#token-environments")).not.toBeExisting();
    await browser.keys("Escape");
    await expect($("#token-box")).not.toBeExisting();
  });

  // Moves greeting to the collection and back, so the overlay test after it still finds it in LOCAL.
  it("givenADefinedName_whenMovedToTheCollection_thenItLeavesTheEnvironment", async () => {
    await $("#auth-credential-token").setValue("{{greeting}}");
    await $("#auth-pane").click();
    await clickPill("#auth-pane [data-token-from]");
    await expect($("#token-layer")).toHaveText("Value in LOCAL");
    await $("#token-layer").click();
    await expect($("#token-layer-environment")).toHaveAttribute("aria-pressed", "true");
    await expect($("#token-layer-collection")).toHaveText(expect.stringContaining("not set"));
    await expect($("#token-layer-globals")).toHaveText(expect.stringContaining("overridden-by-environment"));
    await expect($("#token-move-collection")).toHaveText("Collection");
    await expect($("#token-move-globals")).toHaveText("Replace in Globals");
    await screenshot("token-box-layers.png");

    await $("#token-layer-globals").click();
    await expect($("#token-layer")).toHaveText("Value in Globals");
    await expect($("#token-value")).toHaveValue("overridden-by-environment");
    await expect($("#token-box")).toHaveText(expect.stringContaining("LOCAL overrides this."));
    await screenshot("token-box-edit-globals.png");

    await $("#token-layer").click();
    await $("#token-move-collection").click();
    await waitForEnvironment((text) => !text.includes("key: greeting"));
    await expect($("#token-layer")).toHaveText("Value in payment");
    await expect($("#token-value")).toHaveValue("hello");
    await expect($("#token-status")).toHaveText(MOVED);
    await screenshot("token-box-moved.png");

    await $("#token-layer").click();
    await $("#token-move-environment").click();
    await waitForEnvironment((text) => text.includes("key: greeting"));
    await expect($("#token-layer")).toHaveText("Value in LOCAL");
    await browser.keys("Escape");
    await expect($("#token-box")).not.toBeExisting();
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

/**
 * Clicks the first pill `selector` finds, once it rests: a tab is active before its document is
 * painted, and a pill still moving takes the click on the wrong character.
 */
async function clickPill(selector: string): Promise<void> {
  const pill = $(selector);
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
}

async function waitForEnvironment(holds: (text: string) => boolean): Promise<void> {
  await waitForText(ENVIRONMENT_FILE, holds);
}

async function waitForText(path: string, holds: (text: string) => boolean): Promise<void> {
  await browser.waitUntil(() => Promise.resolve(existsSync(path) && holds(readFileSync(path, "utf8"))), {
    timeout: DISK_TIMEOUT_MS,
    timeoutMsg: `${path} never took the value`,
  });
}

/** A screenshot into `PREMAN_SCREENSHOT_DIR` when set, for a pull request's evidence. */
async function screenshot(name: string): Promise<void> {
  if (!SCREENSHOT_DIR) return;
  mkdirSync(SCREENSHOT_DIR, { recursive: true });
  // A surface's entrance is a transition a hidden window never plays: end it, so the shot shows
  // what the user sees once it has arrived.
  await browser.execute(() => {
    for (const animation of document.getAnimations()) {
      // An endless animation (a spinner) cannot finish, and is not what the shot is about.
      if (animation.effect?.getTiming().iterations !== Infinity) animation.finish();
    }
  });
  await browser.saveScreenshot(join(SCREENSHOT_DIR, name));
}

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
