import { join } from "node:path";

import { $, browser, expect } from "@wdio/globals";
import { closeAll, closeSettings, open, pick, pickItem, rightClick, waitForTree } from "../support.js";

// Off unless asked for, like specs/screenshots.e2e.ts. Only rows workspace.e2e.ts leaves where they
// are, since the two specs share one copy of the fixture.
const OUTPUT_DIR = process.env.PREMAN_SCREENSHOT_DIR;
const FIXTURE_ROW_COUNT = 7;
const SETTLE_MS = 400;

async function shoot(name: string): Promise<void> {
  await browser.execute(() => {
    for (const animation of document.getAnimations()) {
      if (animation.effect?.getComputedTiming().iterations !== Infinity) animation.finish();
    }
  });
  await browser.pause(SETTLE_MS);
  await browser.saveScreenshot(join(OUTPUT_DIR ?? "", `${name}.png`));
}

describe("the engine-backed panes, pictured", () => {
  before(async function () {
    if (!OUTPUT_DIR) this.skip();
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    await $("#open-settings").click();
    await pick("#settings-theme", "preman-dark");
    await $("#window-style-islands").click();
    await $("#density-default").click();
    await closeSettings();
    await closeAll();
    await pick("#environment-select", "LOCAL");
  });

  it("givenDeepEcho_whenItsTokenPillIsClicked_thenTheTokenBoxIsSaved", async () => {
    await open("Deep Echo");
    const pill = $("#request-editor [data-token-from]");
    const at = await pill.getLocation();
    const size = await pill.getSize();
    await browser
      .action("pointer")
      .move({ x: Math.round(at.x + size.width / 2), y: Math.round(at.y + size.height / 2) })
      .down()
      .up()
      .perform();
    await expect($("#token-box")).toBeDisplayed();
    await shoot("tauri-token-box");
    await browser.keys("Escape");
  });

  it("givenDeepEcho_whenItsMessageIsPreviewed_thenThePreviewIsSaved", async () => {
    await $("#request-tab-body").click();
    await $("#body-view-preview").click();
    await expect($("#body-preview .cm-content")).toHaveText(expect.stringContaining("SUCCEED"));
    await shoot("tauri-body-preview");
    await $("#body-view-edit").click();
  });

  it("givenThePaymentCollection_whenEdited_thenTheGroupEditorIsSaved", async () => {
    await rightClick("payment");
    await pickItem("Edit collection");
    await $("#group-tab-variables").click();
    await shoot("tauri-group-editor");
  });

  it("givenLocal_whenTheVariablesOverlayOpens_thenItIsSaved", async () => {
    await $("#environment-variables").click();
    await expect($("input[aria-label='greeting in LOCAL']")).toBeDisplayed();
    await shoot("tauri-variables");
    await $("#variables-close").click();
    await closeAll();
  });
});
