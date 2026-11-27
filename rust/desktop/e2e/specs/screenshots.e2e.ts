import { join } from "node:path";
import { $, $$, browser, expect } from "@wdio/globals";
import { TAB_SELECTOR, closeSettings, row, waitForTree } from "../support.js";

// Off unless asked for: the pictures are for the handoff next to Electron's, not an assertion.
const OUTPUT_DIR = process.env.PREMAN_SCREENSHOT_DIR;
const FIXTURE_ROW_COUNT = 7;
// Default last: `shell.e2e.ts` runs next in the same app and expects the default look.
const DENSITIES = ["compact", "comfortable", "default"] as const;
const OPEN_TABS = ["Echo", "Ping", "Deep Echo"];
const ACTIVE_TAB = "Echo";

async function useDefaults(density: string): Promise<void> {
  await $("#open-settings").click();
  await browser.execute(() => {
    const select = document.querySelector<HTMLSelectElement>("#theme-select");
    if (!select) throw new Error("no #theme-select");
    select.value = "preman-dark";
    select.dispatchEvent(new Event("change", { bubbles: true }));
  });
  await $("#window-style-islands").click();
  await $(`#density-${density}`).click();
  await closeSettings();
}

async function closeAll(): Promise<void> {
  while ((await $$(TAB_SELECTOR).length) > 0) {
    await $(`${TAB_SELECTOR} button`).click();
    const discard = $("#close-discard");
    if (await discard.isExisting()) await discard.click();
  }
}

describe("the sidebar and tab strip, pictured", () => {
  before(function () {
    if (!OUTPUT_DIR) this.skip();
  });

  it("givenTheFixture_whenThreeTabsAreOpen_thenEachDensityIsSaved", async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    await closeAll();
    for (const name of OPEN_TABS) await row(name).click();
    await $(`${TAB_SELECTOR}[title="${ACTIVE_TAB}"]`).click();
    await expect($(`${TAB_SELECTOR}[aria-selected=true][title="${ACTIVE_TAB}"]`)).toBeDisplayed();

    for (const density of DENSITIES) {
      await useDefaults(density);
      await browser.saveScreenshot(join(OUTPUT_DIR ?? "", `tauri-sidebar-tabs-${density}.png`));
    }
    // The specs share one app: leave no tabs behind for the next one.
    await closeAll();
  });
});
