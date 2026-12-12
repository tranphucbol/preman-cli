import { readFileSync } from "node:fs";
import { join } from "node:path";

import { $, browser, expect } from "@wdio/globals";
import { Key } from "webdriverio";

import { MOD, open, pick, waitForTree } from "../support.js";

// The completion lists, against a real engine (record 117): the names the workspace defines are
// offered after `{{`, each once with the scope that wins, and accepting one writes the token.
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const ECHO_FILE = join(WORKSPACE, "postman", "collections", "payment", "Echo.request.yaml");
const FIXTURE_ROW_COUNT = 7;
const MESSAGE = "#request-editor [data-editor='json-template'] .cm-content";
const LIST = ".cm-tooltip-autocomplete";
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;
// The list ignores a key that comes in the first moments after it opened.
const LIST_SETTLE_MS = 200;
const DISK_TIMEOUT_MS = 10_000;
const OLD_TEXT = '"text": "{{greeting}} {{$guid}}"';

async function shoot(name: string): Promise<void> {
  if (SCREENSHOT_DIR) await browser.saveScreenshot(join(SCREENSHOT_DIR, `${name}.png`));
}

async function offered(): Promise<{ label: string; detail: string }[]> {
  return browser.execute((list: string) => {
    return [...document.querySelectorAll(`${list} li`)].map((option) => ({
      label: option.querySelector(".cm-completionLabel")?.textContent ?? "",
      detail: option.querySelector(".cm-completionDetail")?.textContent ?? "",
    }));
  }, LIST);
}

/** Empties the message and types `text` a key at a time, as a person would. */
async function retype(text: string): Promise<void> {
  await $(MESSAGE).click();
  await browser.keys([MOD, "a"]);
  await browser.keys(Key.Backspace);
  for (const key of text) await browser.keys(key);
}

describe("the completion lists", () => {
  before(async () => {
    await waitForTree(FIXTURE_ROW_COUNT);
    await pick("#environment-select", "LOCAL");
    await open("Echo");
    await $("#request-tab-body").click();
    await expect($(MESSAGE)).toHaveText(expect.stringContaining("{{greeting}}"));
    // The first focus asks for the names, so they have landed before any test types.
    await $(MESSAGE).click();
  });

  it("givenTheEchoMessage_whenDoubleBracesAreTyped_thenTheEnvironmentAndGlobalNamesAreOffered", async () => {
    await retype("{{");
    await expect($(LIST)).toBeDisplayed();
    const options = await offered();
    const labels = options.map((option) => option.label);
    expect(labels).toEqual(expect.arrayContaining(["greeting", "mode", "global_only"]));
    // LOCAL's greeting shadows the global one: one row, with the scope that wins.
    expect(options.filter((option) => option.label === "greeting")).toEqual([
      { label: "greeting", detail: "environment" },
    ]);
    expect(options.find((option) => option.label === "global_only")?.detail).toBe("globals");
    // Generators wait for a `$`.
    expect(labels).not.toContain("$guid");
    await shoot("completion-variables");
  });

  it("givenADollar_whenTyped_thenTheGeneratorsAreOffered", async () => {
    await retype("{{$");
    await expect($(LIST)).toHaveText(expect.stringContaining("$guid"));
    const labels = (await offered()).map((option) => option.label);
    expect(labels.every((label) => label.startsWith("$"))).toBe(true);
  });

  it("givenTheList_whenEnterIsPressed_thenTheMessageHoldsTheToken", async () => {
    await retype("{{mo");
    await expect($(LIST)).toHaveText(expect.stringContaining("mode"));
    await browser.pause(LIST_SETTLE_MS);
    await browser.keys("Enter");
    await expect($(LIST)).not.toBeExisting();
    await expect($(MESSAGE)).toHaveText("{{mode}}");
    await browser.keys([MOD, "s"]);
    // The old message's text line is gone and the token the list wrote is what is left.
    await browser.waitUntil(
      () => {
        const saved = readFileSync(ECHO_FILE, "utf8");
        return !saved.includes(OLD_TEXT) && saved.includes("{{mode}}");
      },
      { timeout: DISK_TIMEOUT_MS, timeoutMsg: "the token never reached the file" },
    );
  });
});
