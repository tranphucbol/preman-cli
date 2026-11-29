import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";

import { $, $$, browser, expect } from "@wdio/globals";
import { Key } from "webdriverio";

import { invoke, open, waitForTree } from "../support.js";

// Settings' four sections against a real workspace and the app's own log and processes: what
// Electron's Diagnostics, Resources and Protos tabs show, read from the Tauri shell instead.
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const FIXTURE_ROW_COUNT = 7;
const MARKER = "e2e diagnostics marker";
// One reading a second (resources.rs): two of them, with room for a slow first one.
const SAMPLE_TIMEOUT_MS = 5_000;
// `gap-2` in the row: a button beside the text and not across the pane from it.
const GAP_BESIDE_PX = 8;

interface SharedProtoRoot {
  configured: string | null;
  defaultRoot: string;
}

async function openSettings(tab: string): Promise<void> {
  if (!(await $("#settings").isExisting())) await browser.keys([Key.Command, ","]);
  await $(`#settings-tab-${tab}`).click();
  await expect($("#settings")).toHaveAttribute("data-tab", tab);
}

async function processLabels(): Promise<string[]> {
  return $$("#resources tbody tr[data-pid] th").map((cell) => cell.getText());
}

describe("settings", () => {
  before(async () => {
    await waitForTree(FIXTURE_ROW_COUNT);
  });

  it("givenCmdComma_whenEscapeIsPressed_thenSettingsCloseOnAppearance", async () => {
    await browser.keys([Key.Command, ","]);
    await expect($("#settings")).toHaveAttribute("data-tab", "appearance");
    expect(await $$("[role=tablist][aria-label='Settings sections'] [role=tab]").map((tab) => tab.getText())).toEqual([
      "Appearance",
      "Protos",
      "Diagnostics",
      "Resources",
    ]);
    await browser.keys(Key.Escape);
    await expect($("#settings")).not.toExist();
  });

  it("givenTheDiagnosticsTab_whenRead_thenItNamesTheVersionsTheEngineAndTheLog", async () => {
    await openSettings("diagnostics");
    await expect($("#diagnostics-versions")).toHaveText(
      expect.stringMatching(/^preman \S+ · Tauri 2\.\S+ · WebView \S+$/),
    );
    await expect($("#diagnostics-engine-root")).toHaveText(WORKSPACE);
    await expect($("#diagnostics-engine-state")).toHaveText("Running");
    await expect($("#diagnostics-log-file")).toHaveText(expect.stringMatching(/preman\.log$/));
  });

  it("givenTheLogStreamed_whenALineIsWritten_thenItArrivesAndCanBeFound", async () => {
    await openSettings("diagnostics");
    await $("#diagnostics-stream").click();
    await expect($("#diagnostics-stream")).toHaveAttribute("aria-pressed", "true");
    // The tail first: the launch wrote its start line.
    await browser.waitUntil(async () => Number(await $("#diagnostics-log").getAttribute("data-lines")) > 0, {
      timeoutMsg: "the tail never arrived",
    });
    await expect($("#log-caption")).toHaveText(expect.stringContaining("Streaming."));
    await invoke("page_error", { message: MARKER });
    await expect($("#diagnostics-log")).toHaveText(expect.stringContaining(MARKER));

    await $("#log-find").click();
    await $("#log-search").setValue(MARKER);
    await expect($("#log-search-count")).toHaveText("1/1");
    await browser.keys(Key.Escape);
    await expect($("#log-search")).not.toExist();
    // Escape closed the search, not the settings.
    await expect($("#settings")).toExist();

    await $("#diagnostics-stream").click();
    await expect($("#log-caption")).toHaveText(expect.stringContaining("Stopped."));
    await $("#log-clear").click();
    await expect($("#diagnostics-log")).not.toExist();
  });

  it("givenTheDiagnosticsTab_whenLaidOut_thenItsRowsAreElectrons", async () => {
    await openSettings("diagnostics");
    // Updates is drawn with Diagnostics' rows: one term column for both sections, and the check
    // beside the headline rather than at the far edge.
    const running = await $("#update-running").getLocation("x");
    expect(running).toBe(await $("#diagnostics-versions").getLocation("x"));
    const status = await $("#update-status");
    const headlineEnd = (await status.getLocation("x")) + (await status.getSize("width"));
    const gap = (await $("#update-check").getLocation("x")) - headlineEnd;
    expect(gap).toBeLessThanOrEqual(GAP_BESIDE_PX);

    await $("#diagnostics-stream").click();
    await browser.waitUntil(async () => Number(await $("#diagnostics-log").getAttribute("data-lines")) > 0, {
      timeoutMsg: "the tail never arrived",
    });
    const layout = await browser.execute(() => {
      const log = document.querySelector("#diagnostics-log");
      const edge = document.querySelector("[role=separator][aria-label='Resize the log']");
      return {
        // The edge sits in the box's own frame, under the log, as Electron's does.
        edgeBesideLog: edge?.parentElement === log?.parentElement,
        valueNow: edge?.getAttribute("aria-valuenow"),
        height: log?.getBoundingClientRect().height,
      };
    });
    expect(layout.edgeBesideLog).toBe(true);
    expect(Number(layout.valueNow)).toBe(layout.height);

    await $("#log-find").click();
    await $("#log-search").setValue("info");
    await browser.waitUntil(
      async () => (await $$("#diagnostics-log .bg-match, #diagnostics-log .bg-match-active").length) > 0,
      {
        timeoutMsg: "nothing was banded",
      },
    );
    // Banded in spans, never `mark`, whose own style recolours the text; and the field leads with
    // its glyph, as Electron's `Field` does.
    expect(await $$("#diagnostics-log mark").length).toBe(0);
    expect(
      await browser.execute(() => document.querySelector("#log-search")?.parentElement?.querySelector("svg") !== null),
    ).toBe(true);
    await browser.keys(Key.Escape);
    await $("#diagnostics-stream").click();
    await $("#log-clear").click();
    await expect($("#diagnostics-log")).not.toExist();
  });

  it("givenTheResourcesTab_whenOpen_thenTheShellTheEngineAndTheWindowAreSampled", async () => {
    await openSettings("resources");
    const table = $("#resources");
    await table.waitForExist({ timeout: SAMPLE_TIMEOUT_MS });
    const first = await table.getAttribute("data-taken-at");
    await browser.waitUntil(async () => (await table.getAttribute("data-taken-at")) !== first, {
      timeout: SAMPLE_TIMEOUT_MS,
      timeoutMsg: "no second reading",
    });
    const labels = await processLabels();
    expect(labels[0]).toBe("Main");
    expect(labels).toContain(`Engine — ${basename(WORKSPACE)}`);
    expect(labels).toContain("Window");
    await expect($("#resources tfoot")).toHaveText(expect.stringContaining("Total"));
  });

  it("givenTheProtosTab_whenTheRootIsMoved_thenTheWorkspaceReopensAndTheDefaultComesBack", async () => {
    await openSettings("protos");
    const field = $("#settings-shared-proto-root");
    // The button that resets the field sits on its row, as Electron's does.
    expect(await $("#settings-default-proto-root").getLocation("y")).toBe(await field.getLocation("y"));
    const moved = mkdtempSync(join(tmpdir(), "preman-live-root-"));
    await field.setValue(moved);
    await $("#settings-tab-protos").click();
    await browser.waitUntil(async () => (await invoke<SharedProtoRoot>("shared_proto_root"))?.configured === moved, {
      timeoutMsg: "the moved root was never saved",
    });
    // The engine was stopped and the window opened the workspace again on a new one, which closes
    // the overlay as Electron's new engine port does.
    await expect($("#settings")).not.toExist();
    await waitForTree(FIXTURE_ROW_COUNT);
    await openSettings("protos");
    await expect($("#settings-shared-proto-root")).toHaveValue(moved);
    await expect($("#settings-default-proto-root")).toBeEnabled();
    await $("#settings-default-proto-root").click();
    await browser.waitUntil(async () => (await invoke<SharedProtoRoot>("shared_proto_root"))?.configured === null, {
      timeoutMsg: "the default never came back",
    });
    await waitForTree(FIXTURE_ROW_COUNT);
    await openSettings("protos");
    await expect($("#settings-default-proto-root")).toBeDisabled();
    await browser.keys(Key.Escape);
  });

  it("givenAnEditor_whenCmdFIsPressed_thenItsFindBarOpens", async () => {
    await open("Ping");
    await $("[data-editor='json-template'] .cm-content").click();
    await browser.keys([Key.Command, "f"]);
    const bar = $("[data-editor='json-template'] [role=search][aria-label=Find]");
    await expect(bar).toBeDisplayed();
    await browser.keys(Key.Escape);
    await expect(bar).not.toExist();
  });
});
