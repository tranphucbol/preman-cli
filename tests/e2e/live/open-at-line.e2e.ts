import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { $, browser, expect } from "@wdio/globals";
import { closeAll, closeSettings, invoke, open, waitForTree } from "../support.js";

// Every place a proto failure says where it is offers to open the file there: the Protos pane's
// failed row, the request's proto chip and the response's failure (record 093). The label names
// the place only when an editor will go to it; the e2e build stands one in with
// `e2e_line_editor` and takes the open down instead of starting it. The spec file has its own copy
// of the workspace (wdio.live.conf.ts).
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const FIXTURE_ROW_COUNT = 7;
const COMMON_SPEC = "../src/main/proto/echo/common.proto";
const ECHO_SPEC = "../src/main/proto/echo/echo.proto";
const COMMON_FILE = join(WORKSPACE, "src", "main", "proto", "echo", "common.proto");
// A field without its semicolon: the compile fails on the closing brace, line 5. echo.proto
// imports it, so Echo fails there too.
const BROKEN_COMMON = 'syntax = "proto3";\npackage test.echo;\nmessage Broken {\n  string text = 1\n}\n';
const BROKEN_LINE = 5;
const EDITOR = "VS Code";
const AT_PLACE = new RegExp(`^Open common\\.proto at ${BROKEN_LINE}:(\\d+)$`);
// Every spec file starts its own app: the first proto compile meets a cold engine.
const COLD_PROTOS_TIMEOUT_MS = 30_000;
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;

async function launches(): Promise<string[]> {
  return (await invoke<string[]>("e2e_launches")) ?? [];
}

async function lineEditor(name: string | null): Promise<void> {
  await invoke("e2e_line_editor", { name });
}

/** Clicks `selector` and returns what the app was asked to open. */
async function clickOpen(selector: string): Promise<string | undefined> {
  const before = (await launches()).length;
  await $(selector).click();
  await browser.waitUntil(async () => (await launches()).length === before + 1, {
    timeoutMsg: `${selector} never asked for the file`,
  });
  return (await launches()).at(-1);
}

function attribute(selector: string, name: string): Promise<string> {
  return browser.execute(
    (target: string, key: string) => document.querySelector(target)?.getAttribute(key) ?? "",
    selector,
    name,
  );
}

async function screenshot(name: string): Promise<void> {
  if (!SCREENSHOT_DIR) return;
  mkdirSync(SCREENSHOT_DIR, { recursive: true });
  await browser.saveScreenshot(join(SCREENSHOT_DIR, name));
}

/** The column the label names, read off `selector`. */
async function column(selector: string): Promise<string> {
  const label = await $(selector).getText();
  const match = AT_PLACE.exec(label);
  expect(match).not.toBeNull();
  return match?.[1] ?? "";
}

async function openProtosOn(spec: string): Promise<string> {
  await $("#request-manage-protos").click();
  await expect($("#protos-pane")).toBeDisplayed();
  return unfold(spec);
}

/** The Open button of a failed row in the open pane, unfolding the row first. */
async function unfold(spec: string): Promise<string> {
  await browser.waitUntil(async () => (await attribute(`[data-spec="${spec}"]`, "data-state")) === "failed", {
    timeout: COLD_PROTOS_TIMEOUT_MS,
    timeoutMsg: `${spec} never failed`,
  });
  const toggle = $(`[data-spec-toggle="${spec}"]`);
  if ((await toggle.getAttribute("aria-expanded")) !== "true") await toggle.click();
  const button = `[data-spec="${spec}"] [data-open-file]`;
  await expect($(button)).toBeDisplayed();
  return button;
}

async function closeProtos(): Promise<void> {
  await $("#protos-close").click();
  await expect($("#protos-pane")).not.toBeExisting();
}

describe("opening a proto failure at its place", () => {
  let original = "";

  before(async () => {
    expect(WORKSPACE).not.toBe("");
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    original = readFileSync(COMMON_FILE, "utf8");
    writeFileSync(COMMON_FILE, BROKEN_COMMON);
  });

  after(async () => {
    writeFileSync(COMMON_FILE, original);
    await lineEditor(null);
    await closeAll();
  });

  it("givenNoEditorThatTakesALine_whenAFailedProtoIsOpenedFromTheProtosPane_thenTheLabelPromisesNoPlaceAndTheFileOpensAtItsTop", async () => {
    await lineEditor(null);
    await open("Echo");
    const button = await openProtosOn(COMMON_SPEC);
    await expect($(button)).toHaveText("Open common.proto");
    expect(await attribute(button, "title")).toBe(`Opens ${COMMON_FILE} in its default app`);
    await screenshot("open-at-line-protos-pane-default-app.png");
    expect(await clickOpen(button)).toBe(`open ${COMMON_FILE}`);
    await closeProtos();
  });

  it("givenAnEditorThatTakesALine_whenAFailedProtoIsOpenedFromTheProtosPane_thenItOpensAtTheLineAndColumn", async () => {
    await lineEditor(EDITOR);
    const button = await openProtosOn(COMMON_SPEC);
    await expect($(button)).toHaveText(AT_PLACE);
    const at = await column(button);
    expect(await attribute(button, "title")).toBe(
      `Opens ${COMMON_FILE} in ${EDITOR} at line ${BROKEN_LINE}, column ${at}`,
    );
    // echo.proto compiles; its failure is in the import, so its row opens the import.
    const echo = await unfold(ECHO_SPEC);
    await expect($(echo)).toHaveText(`Open common.proto at ${BROKEN_LINE}:${at}`);
    await screenshot("open-at-line-protos-pane.png");
    expect(await clickOpen(button)).toBe(`open ${COMMON_FILE}:${BROKEN_LINE}:${at}`);
    await closeProtos();
  });

  it("givenEchosChipOnAFailingImport_whenOpenIsPressed_thenThePopoverClosesAndTheImportOpensAtTheLine", async () => {
    await expect($("#request-proto")).toHaveAttribute("data-health", "danger", { wait: COLD_PROTOS_TIMEOUT_MS });
    await $("#request-proto").click();
    await expect($("#proto-popover")).toBeDisplayed();
    await expect($("#proto-open-file")).toHaveText(AT_PLACE);
    const at = await column("#proto-open-file");
    await screenshot("open-at-line-proto-chip.png");
    expect(await clickOpen("#proto-open-file")).toBe(`open ${COMMON_FILE}:${BROKEN_LINE}:${at}`);
    await expect($("#proto-popover")).not.toBeExisting();
  });

  it("givenASendThatFailsToLoadItsProto_whenOpenIsPressedOnTheFailure_thenTheFileOpensAtTheLine", async () => {
    await $("#request-send").click();
    await expect($("#response-failure")).toBeDisplayed();
    await expect($("#response-failure-open")).toHaveText(AT_PLACE);
    const at = await column("#response-failure-open");
    await screenshot("open-at-line-response-failure.png");
    expect(await clickOpen("#response-failure-open")).toBe(`open ${COMMON_FILE}:${BROKEN_LINE}:${at}`);
  });

  it("givenTheEditorGoneAgain_whenTheFailureIsShownAfresh_thenTheLabelDropsThePlace", async () => {
    await lineEditor(null);
    const button = await openProtosOn(COMMON_SPEC);
    await expect($(button)).toHaveText("Open common.proto");
    expect(await clickOpen(button)).toBe(`open ${COMMON_FILE}`);
    await closeProtos();
  });
});
