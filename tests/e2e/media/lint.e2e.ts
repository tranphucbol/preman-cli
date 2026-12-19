import { $, browser } from "@wdio/globals";
import { Key } from "webdriverio";

import { MOD, ROW_SELECTOR } from "../support.js";
import { clickVisibly, hoverVisibly, pause, scene } from "./record.js";
import { ready, waitForTab } from "./steps.js";

// The editor's check: a comma deleted from Login's JSON body is underlined and named under the
// text before anything is sent, and the row takes the caret to it. An HTTP body is sent as
// written, so broken JSON there is a warning, not an error.
const LOGIN_ROW = `${ROW_SELECTOR}[data-node-id$="/Login.request.yaml"]`;
const BODY = "#request-editor [data-editor='json-template']";
const ROW = `${BODY} .cm-checkRow`;
const ERROR_RANGE = `${BODY} .cm-lintRange-warning`;
const CHECK_TIMEOUT_MS = 10_000;
/** `"user_name": "admin",` is the body's second line. */
const COMMA_LINE = 2;

async function answered(): Promise<number> {
  return Number((await $(ROW).getAttribute("data-answered")) ?? "0");
}

async function nextAnswer(after: number): Promise<void> {
  await browser.waitUntil(async () => (await answered()) > after, {
    timeout: CHECK_TIMEOUT_MS,
    timeoutMsg: "the editor's check never answered",
  });
}

async function caretAtLineEnd(line: number): Promise<void> {
  await browser.keys([MOD, Key.Home]);
  for (let step = 1; step < line; step += 1) await browser.keys(Key.ArrowDown);
  await browser.keys(Key.End);
}

describe("the README's media", () => {
  it("lint", async () => {
    await scene("lint", {
      setup: ready,
      async run() {
        await clickVisibly(LOGIN_ROW);
        await waitForTab("Login");
        await clickVisibly("#request-tab-body");
        await nextAnswer(0);
        await pause();
        await clickVisibly(`${BODY} .cm-content`);
        await caretAtLineEnd(COMMA_LINE);
        await pause(500);
        const before = await answered();
        await browser.keys(Key.Backspace);
        await nextAnswer(before);
        await $(ERROR_RANGE).waitForExist();
        await pause();
        await hoverVisibly(ERROR_RANGE);
        await $(".cm-tooltip-lint").waitForDisplayed();
        await pause(2_000);
        await clickVisibly(ROW);
        await pause();
        const broken = await answered();
        await caretAtLineEnd(COMMA_LINE);
        await browser.keys(",");
        await nextAnswer(broken);
        await $(ERROR_RANGE).waitForExist({ reverse: true });
        await pause();
      },
    });
  });
});
