import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { $, browser, expect } from "@wdio/globals";
import { closeAll, closeSettings, invoke, open, waitForTree } from "../support.js";

// The method picker's "Not loaded" row against the real engine: where the proto fails, the line
// with a caret under the column, and the ways on - open, reveal, retry (record 085). The spec
// file has its own copy of the workspace (wdio.live.conf.ts).
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const RESOURCES_FILE = join(WORKSPACE, ".postman", "resources.yaml");
const FIXTURE_ROW_COUNT = 7;
const ECHO_METHOD = "test.echo.EchoService.Echo";
const PING_METHOD = "test.echo.EchoService.Ping";
const LAST_DECLARED = "../src/main/proto/echo/common.proto";
const BROKEN_SPEC = "../src/main/proto/echo/broken.proto";
const BROKEN_FILE = join(WORKSPACE, "src", "main", "proto", "echo", "broken.proto");
// Line 4 is a message without a name, indented with a tab: the caret has to land on the `{`
// after the tab is widened.
const BROKEN_LINE = 4;
const BROKEN_PROTO = 'syntax = "proto3";\npackage test.broken;\n\n\tmessage {\n';
const FIXED_PROTO =
  'syntax = "proto3";\npackage test.broken;\nmessage Ping {}\nservice Fixed {\n  rpc Call (Ping) returns (Ping);\n}\n';
const FIXED_METHOD = "test.broken.Fixed.Call";
const NOT_LOADED = "Not loaded";
// Every spec file starts its own app: the first proto compile meets a cold engine.
const COLD_PROTOS_TIMEOUT_MS = 30_000;
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;

/** The method paths (or, for a proto row, the file) the picker offers, in order. */
function methodRows(): Promise<string[]> {
  return browser.execute(() =>
    [...document.querySelectorAll("#method-picker-rows [role=option]")].map(
      (row) => row.getAttribute("data-id")?.split("#").pop() ?? "",
    ),
  );
}

function groupHeadings(): Promise<string[]> {
  return browser.execute(() =>
    [...document.querySelectorAll("#method-picker-rows [data-group]")].map(
      (heading) => heading.getAttribute("data-group") ?? "",
    ),
  );
}

function excerpt(part: "text" | "caret"): Promise<string> {
  return browser.execute(
    (which: string) =>
      document.querySelector(`#method-picker-failure-excerpt [data-excerpt=${which}]`)?.textContent ?? "",
    part,
  );
}

async function launches(): Promise<string[]> {
  return (await invoke<string[]>("e2e_launches")) ?? [];
}

describe("the method picker's Not loaded row", () => {
  let resources = "";

  before(async () => {
    expect(WORKSPACE).not.toBe("");
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    resources = readFileSync(RESOURCES_FILE, "utf8");
    writeFileSync(BROKEN_FILE, BROKEN_PROTO);
    writeFileSync(
      RESOURCES_FILE,
      resources.replace(`    - ${LAST_DECLARED}\n`, `    - ${LAST_DECLARED}\n    - ${BROKEN_SPEC}\n`),
    );
  });

  after(async () => {
    writeFileSync(RESOURCES_FILE, resources);
    rmSync(BROKEN_FILE, { force: true });
    await closeAll();
  });

  it("givenAProtoThatDoesNotLoad_whenItsRowIsActive_thenTheLineShowsWithACaretAndTheOpenActionSaysWhere", async () => {
    await open("Echo");
    await expect($("#request-method-path")).toHaveValue(ECHO_METHOD);
    await $("#request-pick-method").click();
    await browser.waitUntil(async () => (await methodRows()).length === 3, {
      timeout: COLD_PROTOS_TIMEOUT_MS,
      timeoutMsg: "the broken proto never got its row",
    });
    expect(await methodRows()).toEqual([ECHO_METHOD, PING_METHOD, BROKEN_FILE]);
    expect(await groupHeadings()).toContain(NOT_LOADED);
    // A method row says nothing more.
    await expect($("#method-picker-failure")).not.toBeExisting();

    await browser.keys(["ArrowDown", "ArrowDown"]);
    await expect($(`#method-picker-rows [data-kind=proto][aria-selected=true]`)).toBeExisting();
    await expect($("#method-picker-failure")).toBeDisplayed();
    await expect($("#method-picker-failure-message")).toHaveText(
      expect.stringContaining(`line ${BROKEN_LINE}, column`),
    );
    await expect($("#method-picker-failure-place")).toHaveText(
      expect.stringContaining(`${BROKEN_FILE}:${BROKEN_LINE}:`),
    );

    // The tab is four spaces wide, and the caret sits under the `{` the loader stopped at.
    const line = await excerpt("text");
    const caret = await excerpt("caret");
    expect(line).toBe("    message {");
    expect(caret.trimEnd()).toBe(`${" ".repeat(line.indexOf("{"))}^`);

    // No editor that takes a line stands in yet: the file would open at its top, and the label
    // promises no more than that (record 093).
    await expect($("#method-picker-open-file")).toHaveText(expect.stringMatching(/^Open broken\.proto\s*⌘↵$/));
    await expect($("#method-picker-reveal-file")).toBeDisplayed();
    await expect($("#method-picker-retry")).toBeDisplayed();
    // The filter keeps the focus: the picker is a command palette and its keys still apply.
    await expect($("#method-picker-input")).toBeFocused();

    if (SCREENSHOT_DIR) {
      mkdirSync(SCREENSHOT_DIR, { recursive: true });
      await browser.saveScreenshot(join(SCREENSHOT_DIR, "method-picker-not-loaded.png"));
    }
  });

  it("givenTheActiveNotLoadedRow_whenOpenedOrRevealed_thenTheFileIsHandedOnAndThePickerStays", async () => {
    // The e2e build takes the file down instead of starting an editor or a file manager.
    const before = (await launches()).length;
    await $("#method-picker-open-file").click();
    await browser.waitUntil(async () => (await launches()).length === before + 1, {
      timeoutMsg: "the open was never asked for",
    });
    expect((await launches()).at(-1)).toBe(`open ${BROKEN_FILE}`);

    // With an editor that takes a line, the label names the place and the open goes there. The
    // picker asks the shell when its failure shows, so the row is shown afresh.
    await invoke("e2e_line_editor", { name: "VS Code" });
    await $("#method-picker-input").click();
    await browser.keys("ArrowUp");
    await browser.keys("ArrowDown");
    await expect($("#method-picker-rows [data-kind=proto][aria-selected=true]")).toBeExisting();
    const label = new RegExp(`^Open broken\\.proto at ${BROKEN_LINE}:(\\d+)\\s*⌘↵$`);
    await expect($("#method-picker-open-file")).toHaveText(expect.stringMatching(label));
    const column = label.exec(await $("#method-picker-open-file").getText())?.[1];
    expect(column).toBeDefined();
    if (SCREENSHOT_DIR) {
      await browser.saveScreenshot(join(SCREENSHOT_DIR, "method-picker-open-at-line.png"));
    }
    await $("#method-picker-open-file").click();
    await browser.waitUntil(async () => (await launches()).length === before + 2, {
      timeoutMsg: "the open at the line was never asked for",
    });
    expect((await launches()).at(-1)).toBe(`open ${BROKEN_FILE}:${BROKEN_LINE}:${column}`);
    await invoke("e2e_line_editor", { name: null });

    // WebDriver's click focuses the button after the page's mousedown has kept the filter focused,
    // which a mouse never does: give the keys back to the filter, where a person's would be.
    await $("#method-picker-input").click();
    await expect($("#method-picker-rows [data-kind=proto][aria-selected=true]")).toBeExisting();
    await browser.keys(["Alt", "Enter"]);
    await browser.waitUntil(async () => (await launches()).length === before + 3, {
      timeoutMsg: "Alt+Enter never revealed the file",
    });
    expect((await launches()).at(-1)).toBe(`reveal ${BROKEN_FILE}`);
    await expect($("#method-picker")).toBeDisplayed();
  });

  it("givenTheProtoFixedOnDisk_whenRetried_thenTheRowBecomesItsMethods", async () => {
    // The open picker asks nothing by itself: only Retry (Shift+Enter on the row) reads the fix.
    writeFileSync(BROKEN_FILE, FIXED_PROTO);
    await browser.keys(["Shift", "Enter"]);
    await browser.waitUntil(async () => (await methodRows()).includes(FIXED_METHOD), {
      timeout: COLD_PROTOS_TIMEOUT_MS,
      timeoutMsg: "the fixed proto's method never arrived",
    });
    expect(await methodRows()).not.toContain(BROKEN_FILE);
    expect(await groupHeadings()).not.toContain(NOT_LOADED);
    await expect($("#method-picker-failure")).not.toBeExisting();
    await expect($("#method-picker")).toBeDisplayed();
  });

  it("givenTheProtoBrokenThenFixedAgain_whenRetryIsClicked_thenTheRowBecomesItsMethodsAgain", async () => {
    writeFileSync(BROKEN_FILE, BROKEN_PROTO);
    await $("#method-picker-input").click();
    await browser.keys(["ArrowDown", "ArrowDown", "ArrowDown"]);
    // The fixed proto's method is a row like any other: no failure below it, so no Retry there.
    await expect($("#method-picker-retry")).not.toBeExisting();
    await browser.keys("Escape");
    await expect($("#method-picker")).not.toBeExisting();
    await $("#request-pick-method").click();
    await browser.waitUntil(async () => (await methodRows()).includes(BROKEN_FILE), {
      timeout: COLD_PROTOS_TIMEOUT_MS,
      timeoutMsg: "reopened, the broken proto never got its row back",
    });
    await browser.keys(["ArrowDown", "ArrowDown"]);
    writeFileSync(BROKEN_FILE, FIXED_PROTO);
    await $("#method-picker-retry").click();
    await browser.waitUntil(async () => (await methodRows()).includes(FIXED_METHOD), {
      timeout: COLD_PROTOS_TIMEOUT_MS,
      timeoutMsg: "the clicked Retry never read the fix",
    });
    expect(await groupHeadings()).not.toContain(NOT_LOADED);
    await $("#method-picker-input").click();
    await browser.keys("Escape");
    await expect($("#method-picker")).not.toBeExisting();
  });
});
