import { join } from "node:path";

import { $, $$, browser, expect } from "@wdio/globals";
import { Key } from "webdriverio";

import { closeSettings, loadSample, MOD, open, waitForTree } from "../support.js";

// The Headers grid's lists (record 117): a key cell offers header names, and a known header's
// value cell its usual values. Both are the page's own, so the sample engine is enough.
const HTTP_NODES = 10;
const FIXTURE_ROW_COUNT = 7;
const FIELD_LIST = "[role=listbox][id^='suggest-list-']";
const NEW_HEADER = "input[aria-label='New header']";
const KEYS = "input[aria-label='header key']";
const VALUES = "input[aria-label='header value']";
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;

async function shoot(name: string): Promise<void> {
  if (SCREENSHOT_DIR) await browser.saveScreenshot(join(SCREENSHOT_DIR, `${name}.png`));
}

async function offered(): Promise<string[]> {
  return browser.execute(
    (list: string) =>
      [...document.querySelectorAll(`${list} [role=option]`)].map((row) => row.children[0]?.textContent ?? ""),
    FIELD_LIST,
  );
}

async function typeKeys(text: string): Promise<void> {
  for (const key of text) await browser.keys(key);
}

/** The grid row whose key is `key`, case-insensitive. */
async function rowOf(key: string): Promise<number> {
  const at = await browser.execute(
    (keys: string, wanted: string) =>
      [...document.querySelectorAll<HTMLInputElement>(keys)].findIndex(
        (cell) => cell.value.toLowerCase() === wanted.toLowerCase(),
      ),
    KEYS,
    key,
  );
  if (at < 0) throw new Error(`no header row for ${key}`);
  return at;
}

describe("the header lists", () => {
  before(async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    await loadSample("http-ws", HTTP_NODES);
    // Profile's headers are `authorization` (blank) and `x-trace`.
    await open("Profile");
    await $("#request-tab-headers").click();
  });

  it("givenAHeaderKeyCell_whenContIsTyped_thenContentTypeIsOffered", async () => {
    await $(NEW_HEADER).click();
    await typeKeys("Cont");
    await expect($(FIELD_LIST)).toBeDisplayed();
    const names = await offered();
    expect(names).toEqual(expect.arrayContaining(["Content-Type", "Content-Length"]));
    expect(names.every((name) => name.startsWith("Content-"))).toBe(true);
    await shoot("suggest-header-names");
    await typeKeys("ent-T");
    await browser.waitUntil(async () => (await offered()).join() === "Content-Type", {
      timeoutMsg: "the list never narrowed to Content-Type",
    });
    // The first Enter is the list's and writes the name; the second adds the row.
    await browser.keys(Key.Enter);
    await expect($(FIELD_LIST)).not.toBeExisting();
    await expect($(NEW_HEADER)).toHaveValue("Content-Type");
    await browser.keys(Key.Enter);
    await browser.waitUntil(async () => (await $$(KEYS).length) === 3, {
      timeoutMsg: "the accepted header never got a row",
    });
    await expect($$(KEYS)[2]).toHaveValue("Content-Type");
  });

  it("givenAHeaderTheGridAlreadySends_whenItsNameIsTyped_thenItIsLeftOut", async () => {
    await $(NEW_HEADER).click();
    await typeKeys("A");
    await expect($(FIELD_LIST)).toBeDisplayed();
    const names = await offered();
    expect(names).toContain("Accept");
    // `authorization` is already a row; a header is matched in any case.
    expect(names).not.toContain("Authorization");
    // Emptied before leaving, so the blur adds no row.
    await browser.keys([MOD, "a"]);
    await browser.keys(Key.Backspace);
    await expect($(FIELD_LIST)).not.toBeExisting();
    await $("#request-tab-headers").click();
  });

  it("givenContentTypeKey_whenItsValueCellIsFocused_thenApplicationJsonIsOffered", async () => {
    // Its own row: a name typed in full lists nothing, so Enter adds it.
    const rows = (await $$(KEYS).length) + 1;
    await $(NEW_HEADER).click();
    await typeKeys("content-type");
    await browser.keys(Key.Enter);
    await browser.waitUntil(async () => (await $$(KEYS).length) === rows, {
      timeoutMsg: "the typed header never got a row",
    });
    await $$(VALUES)[rows - 1].click();
    await expect($(FIELD_LIST)).toBeDisplayed();
    expect((await offered())[0]).toBe("application/json");
    await shoot("suggest-header-values");
    await browser.keys(Key.Enter);
    await expect($(FIELD_LIST)).not.toBeExisting();
    await expect($$(VALUES)[rows - 1]).toHaveValue("application/json");
  });

  it("givenAnAuthorizationValueCell_whenFocused_thenTheSchemesAreOffered", async () => {
    await $$(VALUES)[await rowOf("authorization")].click();
    await expect($(FIELD_LIST)).toBeDisplayed();
    expect(await offered()).toEqual(["Bearer ", "Basic "]);
    await browser.keys(Key.ArrowDown);
    await browser.keys(Key.Enter);
    // The scheme's space is the value: the matcher must not trim it away.
    await expect($$(VALUES)[await rowOf("authorization")]).toHaveValue("Basic ", { trim: false });
    await browser.keys(Key.Escape);
  });
});

// The script editor's list (record 117): pm's members depend on where the script runs, so a
// pre-request script never offers `pm.response`. The tree is the island's own.
const SCRIPT = "[data-editor='javascript'] .cm-content";
const SCRIPT_LIST = ".cm-tooltip-autocomplete";

async function scriptOffered(): Promise<string[]> {
  return browser.execute(
    (list: string) =>
      [...document.querySelectorAll(`${list} .cm-completionLabel`)].map((label) => label.textContent ?? ""),
    SCRIPT_LIST,
  );
}

async function retypeScript(text: string): Promise<void> {
  await $(SCRIPT).click();
  await browser.keys([MOD, "a"]);
  await browser.keys(Key.Backspace);
  await typeKeys(text);
}

describe("the script list", () => {
  before(async () => {
    await open("Profile");
    await $("#request-tab-scripts").click();
  });

  it("givenATestScript_whenPmDotResIsTyped_thenResponseIsOffered", async () => {
    await $("#script-phase-test").click();
    await retypeScript("pm.res");
    await expect($(SCRIPT_LIST)).toBeDisplayed();
    expect(await scriptOffered()).toContain("response");
    await shoot("suggest-script-pm");
    await browser.keys(Key.Escape);
  });

  it("givenAPreRequestScript_whenPmDotIsTyped_thenResponseIsAbsent", async () => {
    await $("#script-phase-prerequest").click();
    await retypeScript("pm.re");
    await expect($(SCRIPT_LIST)).toBeDisplayed();
    const offered = await scriptOffered();
    expect(offered).toContain("request");
    expect(offered).not.toContain("response");
    await browser.keys(Key.Escape);
  });
});
