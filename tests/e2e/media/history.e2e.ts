import { $, $$, expect } from "@wdio/globals";

import { ROW_SELECTOR } from "../support.js";
import { clickAtVisibly, clickVisibly, pause, pressVisibly, scene } from "./record.js";
import { ready, waitForOk, waitForTab } from "./steps.js";

// History: two requests sent, then Cmd+Y lists them newest first, and the older one is opened as
// it was sent and sent again.
const LOGIN_ROW = `${ROW_SELECTOR}[data-node-id$="/Login.request.yaml"]`;
const PROFILE_ROW = `${ROW_SELECTOR}[data-node-id$="/Profile.request.yaml"]`;
const ENTRIES = "#history-list [role=option]";
const SENT = 2;

describe("the README's media", () => {
  it("history", async () => {
    await scene("history", {
      setup: ready,
      async run() {
        await clickVisibly(LOGIN_ROW);
        await waitForTab("Login");
        await clickVisibly("#request-send");
        await waitForOk();
        await pause(800);
        await clickVisibly(PROFILE_ROW);
        await waitForTab("Profile");
        await clickVisibly("#request-send");
        await waitForOk();
        await pause();
        await pressVisibly("Mod+Y");
        await expect($("#history-pane")).toBeDisplayed();
        await expect($$(ENTRIES)).toBeElementsArrayOfSize(SENT);
        await pause();
        // Newest first, so Login's send is the last row.
        const login = $$(ENTRIES)[SENT - 1];
        const at = await login.getLocation();
        const size = await login.getSize();
        await clickAtVisibly(Math.round(at.x + size.width / 2), Math.round(at.y + size.height / 2));
        await expect($("#history-entry")).toBeDisplayed();
        await pause(1_500);
        await clickVisibly("#history-send");
        await waitForOk();
        await pause();
      },
    });
  });
});
