import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { $, $$, browser, expect } from "@wdio/globals";
import { closeAll, closeSettings, pickItem, tabState, waitForTree } from "../support.js";

// Flows live in postman/flows and its plain subdirectories, as Postman's Local View writes them
// (decision 116). Renaming and moving are the engine's: it moves the file, writes the new name
// into it and tells the page which ids moved, so this runs against the real engine.
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const FIXTURE_ROW_COUNT = 7;
const FLOWS = join(WORKSPACE, "postman", "flows");
const ROOT = "postman/flows";
const REFUNDS = `${ROOT}/Refunds`;
const OLD = `${REFUNDS}/Old`;
const PAY = `${REFUNDS}/Pay.flow`;
const FEE = `${OLD}/Fee.flow`;
const CHARGE = `${ROOT}/Charge.flow`;
const TAKEN = `${ROOT}/Taken.flow`;
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;
const DRAG_STEPS = 6;

function flowFile(name: string): string {
  return JSON.stringify(
    {
      version: 1,
      name,
      description: "",
      flow: { nodes: {}, connections: {}, io: {}, config: { definitions: {}, constants: {} } },
    },
    null,
    "\t",
  );
}

function write(id: string, name: string): void {
  const file = join(WORKSPACE, id);
  mkdirSync(join(file, ".."), { recursive: true });
  writeFileSync(file, flowFile(name));
}

async function shoot(name: string): Promise<void> {
  if (!SCREENSHOT_DIR) return;
  mkdirSync(SCREENSHOT_DIR, { recursive: true });
  await browser.saveScreenshot(join(SCREENSHOT_DIR, `${name}.png`));
}

const flowRow = (id: string) => $(`#sidebar-flows [data-flow="${id}"]`);
const folderRow = (id: string) => $(`#sidebar-flows [data-flow-folder="${id}"]`);

/** The left padding of a row's button: how deep the tree draws it. */
async function indent(selector: string): Promise<number> {
  return browser.execute((query) => parseFloat(getComputedStyle(document.querySelector(query)!).paddingLeft), selector);
}

/**
 * The embedded WebDriver's right click raises no `contextmenu`, so the spec raises it on the row
 * where the click would have landed, as `rightClick` does in the Collections tree.
 */
async function menuOn(id: string): Promise<void> {
  await browser.execute((row) => {
    const element = document.querySelector(`#sidebar-flows [data-flow-row="${row}"] > button`);
    if (!element) throw new Error(`no flow row ${row}`);
    const rect = element.getBoundingClientRect();
    element.dispatchEvent(
      new MouseEvent("contextmenu", {
        bubbles: true,
        cancelable: true,
        clientX: rect.left + rect.width / 3,
        clientY: rect.top + rect.height / 2,
      }),
    );
  }, id);
  await expect($("[role=menu]")).toBeDisplayed();
}

/** The embedded WebDriver's pointer is synthetic and raises no `dblclick`; the spec raises it. */
async function doubleClick(selector: string): Promise<void> {
  await $(selector).waitForDisplayed();
  await browser.execute((query) => {
    document.querySelector(query)!.dispatchEvent(new MouseEvent("dblclick", { bubbles: true, cancelable: true }));
  }, selector);
}

async function centre(selector: string): Promise<{ x: number; y: number }> {
  return browser.execute((query) => {
    const rect = document.querySelector(query)!.getBoundingClientRect();
    return { x: Math.round(rect.left + rect.width / 2), y: Math.round(rect.top + rect.height / 2) };
  }, selector);
}

async function typeName(field: string, name: string): Promise<void> {
  await expect($(field)).toBeFocused();
  await browser.execute((query) => (document.querySelector(query) as HTMLInputElement).select(), field);
  await browser.keys(name);
}

describe("flows in folders", () => {
  before(async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    write(PAY, "Pay");
    write(FEE, "Fee");
    write(CHARGE, "Charge");
    write(TAKEN, "Taken");
    await flowRow(FEE).waitForExist({ timeoutMsg: "the nested flows never reached the Flows section" });
  });

  after(async () => {
    await closeAll();
  });

  it("givenFlowsInFolders_whenTheSectionShows_thenFoldersNestAndFold", async () => {
    await expect(folderRow(REFUNDS)).toHaveAttribute("aria-expanded", "true");
    const root = await indent(`[data-flow="${CHARGE}"]`);
    expect(await indent(`[data-flow="${PAY}"]`)).toBeGreaterThan(root);
    expect(await indent(`[data-flow="${FEE}"]`)).toBeGreaterThan(await indent(`[data-flow="${PAY}"]`));
    await shoot("flow-folders-tree");
    await folderRow(REFUNDS).click();
    await expect(flowRow(PAY)).not.toBeExisting();
    await expect(flowRow(FEE)).not.toBeExisting();
    await folderRow(REFUNDS).click();
    await expect(flowRow(FEE)).toBeDisplayed();
  });

  it("givenAFlowRow_whenF2AndANewNameAreTyped_thenItsFileAndItsNameFollow", async () => {
    await flowRow(CHARGE).click();
    await expect($("#flow-name")).toHaveText("Charge");
    await browser.execute((id) => (document.querySelector(`[data-flow="${id}"]`) as HTMLElement).focus(), CHARGE);
    await browser.keys("F2");
    await typeName("#sidebar-flow-rename", "Capture");
    await shoot("flow-folders-rename");
    await browser.keys("Enter");
    const capture = `${ROOT}/Capture.flow`;
    await flowRow(capture).waitForExist({ timeoutMsg: "the renamed flow never showed" });
    expect(existsSync(join(WORKSPACE, CHARGE))).toBe(false);
    const written = JSON.parse(readFileSync(join(WORKSPACE, capture), "utf8")) as { name: string };
    expect(written.name).toBe("Capture");
    // The open tab followed the file rather than turning into a tab of a deleted flow.
    await expect($("#flow-name")).toHaveText("Capture");
    expect((await tabState()).active).toBe("Capture");
  });

  it("givenANameAnotherFlowThereHas_whenEntered_thenTheRenameIsRefusedAndSaysWhy", async () => {
    const capture = `${ROOT}/Capture.flow`;
    await doubleClick(`#sidebar-flows [data-flow="${capture}"]`);
    await typeName("#sidebar-flow-rename", "Taken");
    await browser.keys("Enter");
    await expect($(`[data-flow-refused="${capture}"]`)).toHaveText(
      'there is already a flow named "Taken" in postman/flows',
    );
    await shoot("flow-folders-refused");
    await browser.keys("Escape");
    await expect($("#sidebar-flow-rename")).not.toBeExisting();
    await expect($(`[data-flow-refused="${capture}"]`)).not.toBeExisting();
    expect(existsSync(join(WORKSPACE, capture))).toBe(true);
  });

  it("givenAnOpenFlow_whenItsTitleIsRenamed_thenTheRowAndTheTabFollow", async () => {
    await doubleClick("#flow-name");
    await typeName("#flow-name-field", "Captured");
    await shoot("flow-folders-title");
    await browser.keys("Enter");
    await expect($("#flow-name")).toHaveText("Captured");
    await expect(flowRow(`${ROOT}/Captured.flow`)).toBeDisplayed();
    expect((await tabState()).active).toBe("Captured");
  });

  it("givenANewFolder_whenAFlowIsDraggedOntoIt_thenTheFlowMovesIntoIt", async () => {
    await $("#sidebar-new-flow-folder").click();
    await typeName("#ask-name", "Archive");
    await shoot("flow-folders-new-folder");
    await $("#ask-submit").click();
    const archive = `${ROOT}/Archive`;
    await folderRow(archive).waitForDisplayed({ timeoutMsg: "the new folder never showed" });
    expect(existsSync(join(FLOWS, "Archive"))).toBe(true);

    const from = await centre(`[data-flow="${ROOT}/Captured.flow"]`);
    const to = await centre(`[data-flow-folder="${archive}"]`);
    const carry = browser.action("pointer").move(from).down();
    for (let step = 1; step <= DRAG_STEPS; step += 1) {
      carry.move({
        x: Math.round(from.x + ((to.x - from.x) * step) / DRAG_STEPS),
        y: Math.round(from.y + ((to.y - from.y) * step) / DRAG_STEPS),
      });
    }
    await carry.perform(true);
    await expect($(`[data-flow-row="${archive}"]`)).toHaveAttribute("data-dropping", "true");
    await shoot("flow-folders-drag");
    await browser.action("pointer").up().perform();

    const moved = `${archive}/Captured.flow`;
    await flowRow(moved).waitForExist({ timeoutMsg: "the dragged flow never reached the folder" });
    expect(existsSync(join(WORKSPACE, moved))).toBe(true);
    expect(existsSync(join(WORKSPACE, ROOT, "Captured.flow"))).toBe(false);
    expect((await tabState()).active).toBe("Captured");
    await expect($("#flow-name")).toHaveText("Captured");
  });

  it("givenMoveTo_whenAFolderIsSentIntoAnother_thenItAndItsFlowsMove", async () => {
    await menuOn(OLD);
    await pickItem("Move to…");
    await expect($("[role=menu]")).toHaveText(expect.stringContaining("Flows / Archive"));
    await shoot("flow-folders-move-to");
    await pickItem("Flows / Archive");
    const fee = `${ROOT}/Archive/Old/Fee.flow`;
    await flowRow(fee).waitForExist({ timeoutMsg: "the folder never moved" });
    expect(existsSync(join(WORKSPACE, fee))).toBe(true);
    expect(existsSync(join(WORKSPACE, OLD))).toBe(false);
  });

  it("givenAFolderHoldingFlows_whenDeleted_thenTheDialogNamesWhatGoesWithIt", async () => {
    await menuOn(REFUNDS);
    await pickItem("Delete");
    await expect($("#ask-dialog")).toHaveText(expect.stringContaining("It holds Pay."));
    // The dialog scales in; the shot waits until it rests.
    await browser.waitUntil(() =>
      browser.execute(() => document.getElementById("ask-dialog")?.getAnimations({ subtree: true }).length === 0),
    );
    await shoot("flow-folders-delete");
    await $("#ask-submit").click();
    await expect(folderRow(REFUNDS)).not.toBeExisting();
    expect(existsSync(join(WORKSPACE, REFUNDS))).toBe(false);
    await expect($$(`#sidebar-flows [data-flow^="${REFUNDS}/"]`)).toBeElementsArrayOfSize(0);
  });
});
