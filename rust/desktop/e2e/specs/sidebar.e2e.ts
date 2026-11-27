import { $, $$, browser, expect } from "@wdio/globals";
import { Key } from "webdriverio";
import { ROW_SELECTOR, closeSettings, intents, row, rowNames, waitForTree } from "../support.js";

// The shell's `ws` sample: `buildCatalog` over test/fixtures/ws, committed as
// rust/desktop/protocol/fixtures/ws.catalog.json, in catalog order.
const FIXTURE_ROWS = ["payment", "Ping", "Echo", "Legacy Http", "Descriptor Only", "nested", "Deep Echo"];
const COLLECTION_ID = "postman/collections/payment";
const PING_ID = `${COLLECTION_ID}/Ping.request.yaml`;
const ECHO_ID = `${COLLECTION_ID}/Echo.request.yaml`;
const NESTED_ID = `${COLLECTION_ID}/nested`;
// `Density::tokens().row` in rust/desktop/appearance, as `density.ts` has them.
const COMPACT_ROW_PX = 24;
const COMFORTABLE_ROW_PX = 32;

/** The name of the row the tree has selected, or null. */
function selectedName(): Promise<string | null> {
  return browser.execute((selector: string) => {
    const selected = document.querySelector(`${selector}[aria-selected=true]`);
    return selected?.children[1]?.textContent ?? null;
  }, ROW_SELECTOR);
}

function focusTree(): Promise<void> {
  return browser.execute(() => document.getElementById("tree")?.focus());
}

/** Types into the filter the way a keystroke reaches the page: a new value and an `input` event. */
async function filter(text: string): Promise<void> {
  await browser.execute((value: string) => {
    const field = document.querySelector<HTMLInputElement>("#tree-filter");
    if (!field) throw new Error("no #tree-filter");
    field.focus();
    field.value = value;
    field.dispatchEvent(new Event("input", { bubbles: true }));
  }, text);
}

/**
 * The embedded WebDriver's right click never raises `contextmenu` in WKWebView, so the spec raises
 * it where the click would have landed, the way `shell.e2e.ts` picks an <option>.
 */
async function rightClick(name: string): Promise<void> {
  const target = row(name);
  const at = await target.getLocation();
  const size = await target.getSize();
  await browser.execute(
    (id: string | null, x: number, y: number) => {
      const element = document.querySelector(`[data-node-id="${id}"]`);
      if (!element) throw new Error(`no row ${id}`);
      element.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: x, clientY: y }));
    },
    await target.getAttribute("data-node-id"),
    Math.round(at.x + size.width / 3),
    Math.round(at.y + size.height / 2),
  );
}

async function pickItem(label: string): Promise<void> {
  for (const item of await $$("[role=menuitem]")) {
    if ((await item.getText()) === label) {
      await item.click();
      return;
    }
  }
  throw new Error(`no menu item ${label}`);
}

/** Looked up afresh each time: each opening mounts a new menu element. */
function menu(): ReturnType<typeof $> {
  return $("[role=menu]");
}

async function lastIntent(): Promise<Record<string, unknown> | undefined> {
  return (await intents()).at(-1);
}

describe("the sidebar", () => {
  before(closeSettings);

  it("givenTheFixtureWorkspace_whenLaunched_thenEveryNodeIsARowWithItsVerbAndGitMark", async () => {
    await waitForTree(FIXTURE_ROWS.length);
    expect(await rowNames()).toEqual(FIXTURE_ROWS);
    expect(await $$(`${ROW_SELECTOR}[aria-level="2"]`).length).toBe(5);
    expect(await row("Ping").$("span").getText()).toBe("gRPC");
    expect(await row("Legacy Http").$("span").getText()).toBe("n/a");
    expect(await row("Echo").$('span[title="Modified in git"]').getText()).toBe("M");
    expect(await row("Deep Echo").$('span[title="Untracked in git"]').getText()).toBe("U");
    expect(await row("nested").$('span[title="Contains changes in git"]').getText()).toBe("•");
  });

  it("givenAFragment_whenTypedInTheFilter_thenOnlyItsMatchesAndTheirAncestorsShow", async () => {
    await filter("deep");
    await browser.waitUntil(async () => (await $$(ROW_SELECTOR).length) === 3);
    expect(await rowNames()).toEqual(["payment", "nested", "Deep Echo"]);
    expect(await row("Deep Echo").$("strong").getText()).toBe("Deep");

    await filter("no such request");
    await expect($("p=No requests match")).toBeDisplayed();

    await browser.keys(Key.Escape);
    await waitForTree(FIXTURE_ROWS.length);
    expect(await $("#tree-filter").getValue()).toBe("");
  });

  it("givenTheTreeFocused_whenArrowKeysArePressed_thenTheSelectionWalksAndGroupsFold", async () => {
    await focusTree();
    await browser.keys(Key.Home);
    expect(await selectedName()).toBe("payment");
    await browser.keys(Key.ArrowDown);
    expect(await selectedName()).toBe("Ping");
    await browser.keys(Key.ArrowLeft);
    expect(await selectedName()).toBe("payment");

    await browser.keys(Key.ArrowLeft);
    await browser.waitUntil(async () => (await $$(ROW_SELECTOR).length) === 1);
    expect(await row("payment").getAttribute("aria-expanded")).toBe("false");
    await browser.keys(Key.ArrowRight);
    await waitForTree(FIXTURE_ROWS.length);

    await browser.keys(Key.End);
    expect(await selectedName()).toBe("Deep Echo");
    await browser.keys(Key.Home);
    expect(await selectedName()).toBe("payment");
    await browser.keys(Key.End);
    await browser.keys(Key.Enter);
    await expect($('[role=tab][aria-selected=true][title="Deep Echo"]')).toBeDisplayed();
  });

  it("givenTheFoldButton_whenPressedTwice_thenEveryGroupFoldsAndUnfolds", async () => {
    await $("#fold-all").click();
    await browser.waitUntil(async () => (await $$(ROW_SELECTOR).length) === 1);
    expect(await $("#fold-all").getAttribute("aria-label")).toBe("Expand all");
    await $("#fold-all").click();
    await waitForTree(FIXTURE_ROWS.length);
  });

  it("givenARow_whenRightClicked_thenItsMenuOffersElectronsItemsAndAPickBecomesAnIntent", async () => {
    await rightClick("Echo");
    await expect(menu()).toBeDisplayed();
    const labels = await browser.execute(() =>
      [...document.querySelectorAll("[role=menuitem]")].map((item) => item.textContent ?? ""),
    );
    expect(labels).toEqual([
      "SendEnter",
      "Copy as cURL or grpcurl",
      "Duplicate",
      "Rename",
      "Reveal in Finder",
      "Delete",
    ]);
    await pickItem("Duplicate");
    await expect(menu()).not.toBeDisplayed();
    expect(await lastIntent()).toEqual({ intent: "duplicate", nodeId: ECHO_ID });

    // The keyboard reaches it too: the context-menu key, the arrows, Enter.
    await rightClick("nested");
    await expect(menu()).toBeDisplayed();
    await browser.keys([Key.ArrowDown, Key.ArrowDown]);
    await browser.keys(Key.Enter);
    expect(await lastIntent()).toEqual({ intent: "run", nodeId: NESTED_ID });

    await rightClick("payment");
    await browser.keys(Key.Escape);
    await expect(menu()).not.toBeDisplayed();
  });

  it("givenARowDraggedOntoAFolder_whenDropped_thenTheMoveIsHandedToTheShell", async () => {
    const tabsBefore = await $$("[role=tab]").length;
    const source = await row("Ping").getLocation();
    const size = await row("Ping").getSize();
    const target = await row("nested").getLocation();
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
    expect(await lastIntent()).toEqual({
      intent: "apply",
      ops: [{ op: "move", targetId: PING_ID, parentId: NESTED_ID }],
    });
    // The drop was the drag's own click, not a request to open Ping.
    expect(await $$("[role=tab]").length).toBe(tabsBefore);
  });

  it("givenADensityChange_whenTheTreeRepaints_thenRowsJumpToTheirNewOffsetsRatherThanSlide", async () => {
    await $("#open-settings").click();
    const before = await $("[id^=density-][aria-pressed=true]").getAttribute("id");
    const next = before === "density-comfortable" ? "density-compact" : "density-comfortable";
    await $(`#${next}`).click();
    const row = next === "density-comfortable" ? COMFORTABLE_ROW_PX : COMPACT_ROW_PX;
    // Read in the same task the new transform lands in: a row that slid would still be on its way.
    const offset = await browser.waitUntil(
      () =>
        browser.execute(
          (selector: string, height: number) => {
            const second = [...document.querySelectorAll<HTMLElement>(selector)].find(
              (candidate) => candidate.style.transform === `translateY(${height}px)`,
            );
            return second ? new DOMMatrixReadOnly(getComputedStyle(second).transform).m42 : false;
          },
          ROW_SELECTOR,
          row,
        ),
      { timeoutMsg: "the tree never took the new row height" },
    );
    expect(offset).toBe(row);
    await $(`#${before}`).click();
    await closeSettings();
  });
});
