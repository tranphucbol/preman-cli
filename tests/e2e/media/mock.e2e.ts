import { writeFileSync } from "node:fs";
import { join } from "node:path";

import { $, browser, expect } from "@wdio/globals";

import { ROW_SELECTOR } from "../support.js";
import { clickVisibly, pause, scene } from "./record.js";
import { ready, waitForOk, waitForTab } from "./steps.js";

// The examples mock: Login's saved "Signed in" example answers POST /login once the mock listens.
// The request that calls it is written after Start, because only then is the port known.
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const NAME = "Login on mock";
const FILE = join(WORKSPACE, "postman", "collections", "admin", `${NAME}.request.yaml`);
const ROW = `${ROW_SELECTOR}[data-node-id$="/${NAME}.request.yaml"]`;
const LISTENING = "Listening";
const START_TIMEOUT_MS = 10_000;

function request(address: string): string {
  return `$kind: http-request
name: ${NAME}
url: "${address}/login"
method: POST
body:
  type: json
  content: |-
    {
      "user_name": "admin",
      "password": "1"
    }
auth:
  type: noauth
order: 1
`;
}

async function address(): Promise<string> {
  const text = (await $("#mock-address").getText()).trim();
  const found = /http:\/\/[^\s]+/.exec(text)?.[0];
  if (!found) throw new Error(`the mock's address reads ${text}`);
  return found.replace(/\/$/, "");
}

describe("the README's media", () => {
  it("mock", async () => {
    await scene("mock", {
      setup: ready,
      async run() {
        await clickVisibly("#sidebar-mock-row");
        await expect($("#mock-pane")).toBeDisplayed();
        await pause();
        await clickVisibly("#mock-start");
        await browser.waitUntil(async () => (await $("#mock-state").getText()).includes(LISTENING), {
          timeout: START_TIMEOUT_MS,
          timeoutMsg: "the mock never listened",
        });
        writeFileSync(FILE, request(await address()));
        await $(ROW).waitForExist({ timeoutMsg: "the mock's request never reached the tree" });
        await pause();
        await clickVisibly(ROW);
        await waitForTab(NAME);
        await pause();
        await clickVisibly("#request-send");
        await waitForOk();
        await pause(1_500);
        await clickVisibly("#sidebar-mock-row");
        await expect($("#mock-calls [role=option]")).toBeDisplayed();
        await clickVisibly("#mock-calls [role=option]");
        await pause(1_500);
      },
    });
  });
});
