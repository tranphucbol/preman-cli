import { $, $$, browser, expect } from "@wdio/globals";

import { closeAll, pick } from "../support.js";
import { clickAtVisibly, clickVisibly, dragVisibly, pause, pressVisibly, scene } from "./record.js";
import { ready } from "./steps.js";

const FLOW_ROW = '[data-flow="postman/flows/login-profile.flow"]';
const NODES = 5;
const SCENARIO = "sc0admin";
const LOGIN = '[data-node="l0gin001"]';
const RUN_TIMEOUT_MS = 30_000;
/** Inside the header band, clear of the request box a press in the middle would open. */
const HEADER_DOWN = 20;
const NUDGE = { x: -16, y: 40 };

async function header(node: string): Promise<{ x: number; y: number }> {
  const at = await $(node).getLocation();
  const size = await $(node).getSize();
  return { x: Math.round(at.x + size.width / 2), y: Math.round(at.y + HEADER_DOWN) };
}

async function openFlow(): Promise<void> {
  await expect($$("#flow-canvas [data-node]")).toBeElementsArrayOfSize(NODES);
}

describe("the README's media", () => {
  it("flow", async () => {
    await scene("flow", {
      async setup() {
        await ready();
        // The scenario is a Run option the session keeps per flow; picking it is not the story.
        await $(FLOW_ROW).click();
        await openFlow();
        await $("#flow-run-options").click();
        await pick("#flow-scenario", SCENARIO);
        await $("#flow-run-options").click();
        await expect($("#flow-run-panel")).not.toBeExisting();
        await closeAll();
      },
      async run() {
        await clickVisibly(FLOW_ROW);
        await openFlow();
        await pause();
        // The canvas gets the sidebar's width; it fits the flow again until a hand pans it.
        await pressVisibly("Mod+B");
        await pause();
        const from = await header(LOGIN);
        await dragVisibly(from, { x: from.x + NUDGE.x, y: from.y + NUDGE.y });
        await pause(400);
        await pressVisibly("Escape");
        await pause();
        await clickVisibly("#flow-run");
        await browser.waitUntil(async () => (await $("#flow-stop").getText()).startsWith("Completed"), {
          timeout: RUN_TIMEOUT_MS,
          timeoutMsg: "the flow never completed",
        });
        await pause();
        const login = await header(LOGIN);
        await clickAtVisibly(login.x, login.y);
        await expect($("#flow-io-panel")).toBeDisplayed();
        // The side panel opened with the selection; the Output panel under the card is the story.
        await clickVisibly("#flow-rail-inspector");
        await clickVisibly("#flow-io-output");
        await pause(1_500);
        await clickVisibly("#flow-view-timeline");
        await pause();
        await clickVisibly("#flow-view-log");
        await pause();
      },
    });
  });
});
