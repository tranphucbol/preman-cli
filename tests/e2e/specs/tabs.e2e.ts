import { $, $$, browser, expect } from "@wdio/globals";
import { Key } from "webdriverio";
import {
  MOD,
  TAB_SELECTOR,
  closeAll,
  closeSettings,
  intents,
  open,
  pickItem,
  row,
  tabState,
  waitForTree,
} from "../support.js";

const FIXTURE_ROW_COUNT = 7;
const PING_ID = "postman/collections/payment/Ping.request.yaml";
/** How far inside the last tab's right edge a drag ends. */
const EDGE_PX = 4;
const TAB_MENU = [
  "New Request",
  "Duplicate Tab",
  "Close Tab",
  "Force Close Tab",
  "Close Other Tabs",
  "Close All Tabs",
  "Force Close All Tabs",
  "Reveal in Sidebar",
];

function focusActiveTab(): Promise<void> {
  return browser.execute((selector: string) => {
    document.querySelector<HTMLElement>(`${selector}[aria-selected=true]`)?.focus();
  }, TAB_SELECTOR);
}

/** WKWebView's WebDriver right-click raises no `contextmenu`, so the event is sent to the tab. */
async function rightClickTab(title: string): Promise<void> {
  const selector = `${TAB_SELECTOR}[title="${title}"]`;
  const target = $(selector);
  const at = await target.getLocation();
  const size = await target.getSize();
  await browser.execute(
    (selector: string, x: number, y: number) => {
      const element = document.querySelector(selector);
      if (!element) throw new Error(`no tab ${selector}`);
      element.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: x, clientY: y }));
    },
    selector,
    Math.round(at.x + size.width / 3),
    Math.round(at.y + size.height / 2),
  );
  await $("[role=menuitem]").waitForDisplayed();
}

async function menuItems(): Promise<string[]> {
  await $("[role=menuitem]").waitForDisplayed();
  const items: string[] = [];
  for (const item of await $$("[role=menuitem]")) items.push(withoutShortcut(await item.getText()));
  return items;
}

/** A menu item's text carries its shortcut (`Close Tab ⌘W`); the label is what a spec names. */
function withoutShortcut(text: string): string {
  return text.replace(/\s*[⌘⌥].*$/s, "").trim();
}

/** `pickItem` matches the whole text, so it cannot reach an item that shows a shortcut. */
async function pickLabelled(label: string): Promise<void> {
  for (const item of await $$("[role=menuitem]")) {
    if (withoutShortcut(await item.getText()) === label) {
      await item.click();
      return;
    }
  }
  throw new Error(`no menu item labelled ${label}`);
}

/** An edit to the editor's text, committed by leaving it: what marks the active tab unsaved. */
async function editTheBody(): Promise<void> {
  await $("[data-editor='json-template'] .cm-content").click();
  await browser.keys(["x"]);
  // Leaving the editor commits it, as a blur does in Electron.
  await $("#request-tab-body").click();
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
    if (await $("#ask-dialog").isExisting()) await $("#ask-cancel").click();
    await closeAll();
  });

  it("givenThreeTabs_whenCloseOthersIsPickedOnOne_thenOnlyThatTabStaysAndIsActive", async () => {
    await open("Ping", "Echo", "Descriptor Only");
    await rightClickTab("Echo");
    await pickItem("Close Other Tabs");
    expect(await tabState()).toEqual({ titles: ["Echo"], active: "Echo" });
    await rightClickTab("Echo");
    expect(await menuItems()).toEqual(TAB_MENU);
    await browser.keys(Key.Escape);
  });

  it("givenATabFocused_whenTheMenuKeyIsPressed_thenItsMenuOpensAndCloseAllEmptiesTheStrip", async () => {
    await open("Ping", "Echo");
    await focusActiveTab();
    await browser.keys([Key.Shift, Key.F10]);
    expect(await menuItems()).toEqual(TAB_MENU);
    await pickItem("Close All Tabs");
    expect(await tabState()).toEqual({ titles: [], active: null });
  });

  it("givenAnUnsavedTab_whenCloseAllIsPicked_thenItAsksOnceAndOnlyDiscardClosesThem", async () => {
    await open("Echo", "Ping");
    await editTheBody();
    await rightClickTab("Echo");
    await pickItem("Close All Tabs");
    await expect($("#ask-dialog")).toBeDisplayed();
    expect(await $("#ask-dialog").getText()).toContain("Close 2 tabs?");
    expect(await $("#ask-dialog").getText()).toContain("One of them has unsaved changes.");
    await $("#ask-cancel").click();
    await expect($("#ask-dialog")).not.toBeExisting();
    expect((await tabState()).titles).toEqual(["Echo", "Ping"]);

    await rightClickTab("Echo");
    await pickItem("Close All Tabs");
    await $("#ask-submit").click();
    expect((await tabState()).titles).toEqual([]);
  });

  it("givenRequests_whenOpened_thenEachHasOneTabAndTheLastOpenedIsActive", async () => {
    expect(await $$(TAB_SELECTOR).length).toBe(0);
    await open("Ping", "Echo", "Ping");
    expect(await tabState()).toEqual({ titles: ["Ping", "Echo"], active: "Ping" });
    await expect($(`${TAB_SELECTOR}[title="Ping"]`).$("span=gRPC")).toBeDisplayed();
    // Opening also selects the row, as Electron's `openNode` does.
    expect(await row("Ping").getAttribute("aria-selected")).toBe("true");
  });

  it("givenAnUnsavedTab_whenForceClosedFromAnotherTab_thenOnlyTheTargetClosesWithoutAsking", async () => {
    await open("Echo", "Ping");
    await editTheBody();
    await $(`${TAB_SELECTOR}[title="Echo"]`).click();
    await rightClickTab("Ping");
    await pickLabelled("Force Close Tab");
    expect(await tabState()).toEqual({ titles: ["Echo"], active: "Echo" });
    await expect($("#close-confirm")).not.toBeExisting();
  });

  it("givenUnsavedTabs_whenForceCloseAllIsPicked_thenNoConfirmationIsShown", async () => {
    await open("Echo", "Ping");
    await editTheBody();
    await rightClickTab("Echo");
    await pickItem("Force Close All Tabs");
    expect(await tabState()).toEqual({ titles: [], active: null });
    await expect($("#ask-dialog")).not.toBeExisting();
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
    await browser.keys([MOD, "s"]);
    await expect($("button[aria-label='Close Ping']")).toBeExisting();
    const save = (await intents()).at(-1);
    expect(save).toMatchObject({ intent: "save", nodeId: PING_ID });
    expect(save?.edits).toEqual([{ path: ["message", "content"], value: expect.stringContaining("x") }]);
  });
});
