import { $, $$, browser, expect } from "@wdio/globals";
import { Key } from "webdriverio";
import { TAB_SELECTOR, closeSettings, intents, row, tabState, waitForTree } from "../support.js";

const FIXTURE_ROW_COUNT = 7;
const PING_ID = "postman/collections/payment/Ping.request.yaml";
/** How far inside the last tab's right edge a drag ends. */
const EDGE_PX = 4;

function focusActiveTab(): Promise<void> {
  return browser.execute((selector: string) => {
    document.querySelector<HTMLElement>(`${selector}[aria-selected=true]`)?.focus();
  }, TAB_SELECTOR);
}

async function closeAll(): Promise<void> {
  while ((await $$(TAB_SELECTOR).length) > 0) {
    await $(`${TAB_SELECTOR} button`).click();
  }
}

async function open(...names: string[]): Promise<void> {
  for (const name of names) {
    await row(name).click();
    await expect($(`${TAB_SELECTOR}[aria-selected=true][title="${name}"]`)).toBeDisplayed();
  }
}

/** An edit to the editor's text, committed by leaving it: what marks the active tab unsaved. */
async function editTheBody(): Promise<void> {
  await $("[data-editor='json'] .cm-content").click();
  await browser.keys(["x"]);
  await $("#check-variables").click();
}

describe("the tab strip", () => {
  // The specs share one app; whatever an earlier spec left open closes first.
  before(async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    await closeAll();
  });

  afterEach(async () => {
    if (await $("#close-confirm").isExisting()) await $("#close-discard").click();
    await closeAll();
  });

  it("givenRequests_whenOpened_thenEachHasOneTabAndTheLastOpenedIsActive", async () => {
    expect(await $$(TAB_SELECTOR).length).toBe(0);
    await open("Ping", "Echo", "Ping");
    expect(await tabState()).toEqual({ titles: ["Ping", "Echo"], active: "Ping" });
    await expect($(`${TAB_SELECTOR}[title="Ping"]`).$("span=gRPC")).toBeDisplayed();
    // Opening also selects the row, as Electron's `openNode` does.
    expect(await row("Ping").getAttribute("aria-selected")).toBe("true");
  });

  it("givenThreeTabs_whenTheActiveOneCloses_thenItsRightNeighbourTakesOver", async () => {
    await open("Ping", "Echo", "Descriptor Only");
    await $(`${TAB_SELECTOR}[title="Echo"]`).click();
    await $("button[aria-label='Close Echo']").click();
    expect(await tabState()).toEqual({ titles: ["Ping", "Descriptor Only"], active: "Descriptor Only" });
    await $("button[aria-label='Close Descriptor Only']").click();
    expect(await tabState()).toEqual({ titles: ["Ping"], active: "Ping" });
  });

  it("givenTabs_whenMovedWithAltArrowsOrDragged_thenTheirOrderChanges", async () => {
    await open("Ping", "Echo", "Descriptor Only");
    await focusActiveTab();
    await browser.keys([Key.Alt, Key.ArrowLeft]);
    expect(await tabState()).toEqual({ titles: ["Ping", "Descriptor Only", "Echo"], active: "Descriptor Only" });

    // Without Alt the arrows walk the tabs, wrapping at the ends.
    await focusActiveTab();
    await browser.keys(Key.ArrowRight);
    expect((await tabState()).active).toBe("Echo");
    await browser.keys(Key.ArrowRight);
    expect((await tabState()).active).toBe("Ping");

    const ping = $(`${TAB_SELECTOR}[title="Ping"]`);
    const at = await ping.getLocation();
    const size = await ping.getSize();
    const last = $(`${TAB_SELECTOR}[title="Echo"]`);
    const end = (await last.getLocation()).x + (await last.getSize()).width - EDGE_PX;
    const y = Math.round(at.y + size.height / 2);
    const fromX = Math.round(at.x + size.width / 2);
    await browser
      .action("pointer")
      .move({ x: fromX, y })
      .down()
      .move({ x: fromX + 10, y, duration: 50 })
      .move({ x: Math.round(end), y, duration: 150 })
      .up()
      .perform();
    expect((await tabState()).titles).toEqual(["Descriptor Only", "Echo", "Ping"]);
  });

  it("givenAnUnsavedTab_whenClosed_thenItAsksAndOnlyDiscardCloses", async () => {
    await open("Ping");
    await editTheBody();
    const close = $("button[aria-label='Close Ping, unsaved']");
    await expect(close).toBeExisting();

    await close.click();
    await expect($("#close-confirm")).toBeDisplayed();
    expect(await $("#close-confirm h2").getText()).toBe("Close Ping?");
    await $("#close-cancel").click();
    await expect($("#close-confirm")).not.toBeExisting();
    expect((await tabState()).titles).toEqual(["Ping"]);

    await close.click();
    await $("#close-discard").click();
    expect((await tabState()).titles).toEqual([]);
  });

  it("givenAnUnsavedTab_whenCmdSIsPressed_thenTheSaveIsHandedToTheShellAndTheDotGoes", async () => {
    await open("Ping");
    await editTheBody();
    await expect($("button[aria-label='Close Ping, unsaved']")).toBeExisting();
    await browser.keys([Key.Command, "s"]);
    await expect($("button[aria-label='Close Ping']")).toBeExisting();
    expect((await intents()).at(-1)).toEqual({ intent: "save", nodeId: PING_ID });
  });
});
