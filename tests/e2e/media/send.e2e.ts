import { ROW_SELECTOR } from "../support.js";
import { clickVisibly, pause, scene } from "./record.js";
import { ready, waitForOk, waitForTab } from "./steps.js";

const LOGIN_ROW = `${ROW_SELECTOR}[data-node-id$="/Login.request.yaml"]`;

describe("the README's media", () => {
  it("send", async () => {
    await scene("send", {
      setup: ready,
      async run() {
        await clickVisibly(LOGIN_ROW);
        await waitForTab("Login");
        await pause();
        await clickVisibly("#request-send");
        await waitForOk();
        await pause();
        await clickVisibly("#response-tab-tests");
        await pause();
      },
    });
  });
});
