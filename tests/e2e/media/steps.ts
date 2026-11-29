// What the three scenes share: the workspace's first paint, its environment, and a sent response.
import { $, browser, expect } from "@wdio/globals";

import { pick, TAB_SELECTOR, waitForTree } from "../support.js";
import { pause, pressVisibly, typeSlowly } from "./record.js";

/** The http-ws fixture's nine requests, unfolded. */
const FIXTURE_ROW_COUNT = 10;
const ENVIRONMENT = "QC";
const RESPONSE_TIMEOUT_MS = 15_000;
const OK_STATUS = "200";

export async function ready(): Promise<void> {
  await waitForTree(FIXTURE_ROW_COUNT);
  await pick("#environment-select", ENVIRONMENT);
}

export async function waitForTab(title: string): Promise<void> {
  await expect($(`${TAB_SELECTOR}[aria-selected=true][title="${title}"]`)).toBeDisplayed();
}

/** Waits for the response just sent; the previous one is gone once it is running. */
export async function waitForOk(): Promise<void> {
  await browser.waitUntil(
    async () => {
      const done = await $("#response-pane[data-status='done']").isExisting();
      return done && (await $("#response-summary").getText()).includes(OK_STATUS);
    },
    { timeout: RESPONSE_TIMEOUT_MS, timeoutMsg: "the response never came back 200" },
  );
}

export async function openFromPalette(query: string): Promise<void> {
  await pressVisibly("Mod+K");
  await expect($("#palette-input")).toBeFocused();
  await pause(300);
  await typeSlowly(query);
  await pause(400);
  await pressVisibly("Enter");
}
