import { readFileSync } from "node:fs";
import { join } from "node:path";

import { $, browser, expect } from "@wdio/globals";
import { Key } from "webdriverio";

import { MOD, open, pick, pickItem, rightClick, waitForTree } from "../support.js";

// The completion lists, against a real engine (record 121): the names the workspace defines are
// offered after `{{`, each once with the scope that wins, and accepting one writes the token.
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const ECHO_FILE = join(WORKSPACE, "postman", "collections", "payment", "Echo.request.yaml");
const FIXTURE_ROW_COUNT = 7;
const MESSAGE = "#request-editor [data-editor='json-template'] .cm-content";
const LIST = ".cm-tooltip-autocomplete";
const SCRIPT = "#request-editor [data-editor='javascript'] .cm-content";
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;
// The list ignores a key that comes in the first moments after it opened.
const LIST_SETTLE_MS = 200;
const DISK_TIMEOUT_MS = 10_000;
const OLD_TEXT = '"text": "{{greeting}} {{$guid}}"';
/** A native input's list: rendered by the page, beside the input it serves. */
const FIELD_LIST = "[role=listbox][id^='suggest-list-']";
const AUTHORITY = "#request-authority";
const METADATA_VALUE = "input[aria-label='metadata entry value']";
const TOKEN_FIELD = "#auth-credential-token";
const METADATA_TOKEN = /value: ["']?\{\{trans_id\}\}/;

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

async function fieldOffered(): Promise<{ label: string; detail: string }[]> {
  return browser.execute((list: string) => {
    return [...document.querySelectorAll(`${list} [role=option]`)].map((option) => ({
      label: option.children[0]?.textContent ?? "",
      detail: option.children[1]?.textContent ?? "",
    }));
  }, FIELD_LIST);
}

async function focusedId(): Promise<string> {
  return browser.execute(() => document.activeElement?.id ?? "");
}

/** Empties a native input and types `text` a key at a time. */
async function retypeField(selector: string, text: string): Promise<void> {
  await $(selector).click();
  await browser.keys([MOD, "a"]);
  await browser.keys(Key.Backspace);
  for (const key of text) await browser.keys(key);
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

  it("givenTheEchoMessage_whenANewKeyIsStarted_thenItsMissingFieldsAreOffered", async () => {
    // closeBrackets closes each quote and brace as it opens, and typing the closer steps over it.
    await retype('{"text": "a", "');
    await expect($(LIST)).toBeDisplayed();
    const labels = (await offered()).map((option) => option.label).sort();
    // The fields of EchoRequest the message does not have yet, as Send's JSON names them.
    expect(labels).toEqual(["amount", "mode", "trans_id"]);
    await shoot("completion-message-fields");
  });

  it("givenTheModeValue_whenItsQuoteIsTyped_thenTheModeValuesAreOffered", async () => {
    await retype('{"mode": "');
    await expect($(LIST)).toBeDisplayed();
    const labels = (await offered()).map((option) => option.label);
    expect(labels).toEqual(expect.arrayContaining(["SUCCEED", "BUSINESS_FAIL"]));
    for (const key of "SU") await browser.keys(key);
    await expect($(LIST)).toHaveText(expect.stringContaining("SUCCEED"));
    await browser.pause(LIST_SETTLE_MS);
    await browser.keys("Enter");
    await expect($(LIST)).not.toBeExisting();
    await expect($(MESSAGE)).toHaveText('{"mode": "SUCCEED"}');
  });

  it("givenTheAuthorityField_whenDoubleBracesAreTyped_thenTheListOffersGrpcUrl", async () => {
    await retypeField(AUTHORITY, "{{grp");
    await expect($(FIELD_LIST)).toBeDisplayed();
    // LOCAL's grpc_url is the fixture's only name holding "grp", in any layer.
    expect(await fieldOffered()).toEqual([{ label: "grpc_url", detail: "environment" }]);
    expect(await $(AUTHORITY).getAttribute("aria-controls")).toBe(await $(FIELD_LIST).getAttribute("id"));
    await shoot("completion-field");
    await browser.keys("Escape");
    await expect($(FIELD_LIST)).not.toBeExisting();
    expect(await focusedId()).toBe("request-authority");
  });

  it("givenTheList_whenItsRowIsClicked_thenTheFieldKeepsFocusUntilTheInsert", async () => {
    await retypeField(AUTHORITY, "{{grp");
    await $(`${FIELD_LIST} [role=option]`).click();
    await expect($(FIELD_LIST)).not.toBeExisting();
    expect(await focusedId()).toBe("request-authority");
    expect(await $(AUTHORITY).getValue()).toBe("{{grpc_url}}");
    await browser.keys("Enter");
  });

  it("givenAHeaderValueCell_whenANameIsAccepted_thenTheCellCommitsTheToken", async () => {
    await $("#request-tab-params").click();
    await retypeField(METADATA_VALUE, "{{tra");
    await expect($(FIELD_LIST)).toHaveText(expect.stringContaining("trans_id"));
    await browser.keys("Enter");
    await expect($(FIELD_LIST)).not.toBeExisting();
    expect(await $(METADATA_VALUE).getValue()).toBe("{{trans_id}}");
    // Leaving the cell commits what it holds, as it commits a typed value.
    await $("#request-tab-params").click();
    await expect($("#request-editor")).toHaveAttribute("data-dirty", "true");
    await $("#request-save").click();
    await expect($("#request-editor")).toHaveAttribute("data-dirty", "false");
    expect(readFileSync(ECHO_FILE, "utf8")).toMatch(METADATA_TOKEN);
  });

  it("givenAnAuthCredential_whenANameIsAcceptedFromItsList_thenTheFieldHoldsTheToken", async () => {
    // A gRPC request has no Auth tab; its collection does, and the same credential fields.
    await rightClick("payment");
    await pickItem("Edit collection");
    await expect($("#group-editor")).toBeDisplayed();
    await $("#group-tab-auth").click();
    await pick("#auth-type", "bearer");
    await retypeField(TOKEN_FIELD, "{{gre");
    await expect($(FIELD_LIST)).toHaveText(expect.stringContaining("greeting"));
    // This Enter is the list's: the field keeps the focus and has not committed yet.
    await browser.keys("Enter");
    expect(await $(TOKEN_FIELD).getValue()).toBe("{{greeting}}");
    expect(await focusedId()).toBe("auth-credential-token");
    await expect($(FIELD_LIST)).not.toBeExisting();
  });

  it("givenATokenInAnAuthCredential_whenItsPillIsClicked_thenTheTokenBoxOpens", async () => {
    // The field's own Enter commits and leaves it, so the pill shows.
    await browser.keys("Enter");
    const pill = $(`#group-editor [data-token-from]`);
    await expect(pill).toBeExisting();
    const at = await pill.getLocation();
    const size = await pill.getSize();
    await browser
      .action("pointer")
      .move({ x: Math.round(at.x + size.width / 2), y: Math.round(at.y + size.height / 2) })
      .down()
      .up()
      .perform();
    await expect($("#token-box")).toBeDisplayed();
    await expect($("#token-box")).toHaveAttribute("data-token", "greeting");
    await shoot("completion-auth-token-box");
    await browser.keys("Escape");
    await expect($("#token-box")).not.toBeExisting();
  });

  it("givenTheEchoBeforeInvokeScript_whenEnvironmentGetQuoteIsTyped_thenTransIdIsOffered", async () => {
    await open("Echo");
    await $("#request-tab-scripts").click();
    await $("#script-phase-beforeInvoke").click();
    await $(SCRIPT).click();
    await browser.keys([MOD, "a"]);
    await browser.keys(Key.Backspace);
    // closeBrackets closes the parenthesis and the quote, so the caret lands between the quotes.
    for (const key of "pm.environment.get('tr") await browser.keys(key);
    await expect($(LIST)).toHaveText(expect.stringContaining("trans_id"));
    const options = await offered();
    // LOCAL's names only, and only trans_id holds "tr": Enter below can pick no other row.
    expect(options).toEqual([{ label: "trans_id", detail: "environment" }]);
    await shoot("completion-script-names");
    await browser.pause(LIST_SETTLE_MS);
    await browser.keys("Enter");
    await expect($(LIST)).not.toBeExisting();
    await expect($(SCRIPT)).toHaveText("pm.environment.get('trans_id')");
  });
});
