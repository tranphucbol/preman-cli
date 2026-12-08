import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";

import { $, $$, browser, expect } from "@wdio/globals";
import { Key } from "webdriverio";

import { MOD, invoke, open, pick, waitForTree } from "../support.js";

// Settings' views against a real workspace and the app's own log and processes: what Electron's
// Diagnostics, Resources and Protos tabs showed, read from the Tauri shell and laid out as
// record 095 draws them, a side list of views and rows of a label beside its controls.
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const FIXTURE_ROW_COUNT = 7;
const MARKER = "e2e diagnostics marker";
// One reading a second (resources.rs): two of them, with room for a slow first one.
const SAMPLE_TIMEOUT_MS = 5_000;
// `gap-2` in the row: a button beside the text and not across the pane from it.
const GAP_BESIDE_PX = 8;
const THEME_COUNT = 43;

// Out of the default (47825) and below the OS's ephemeral range.
const MCP_PORT_FLOOR = 20_000;
const MCP_PORT_SPAN = 10_000;
const MCP_HEADERS = { "Content-Type": "application/json", Accept: "application/json, text/event-stream" };
const listWorkspaces = JSON.stringify({
  jsonrpc: "2.0",
  id: 1,
  method: "tools/call",
  params: { name: "list_workspaces", arguments: {} },
});

interface McpStatus {
  settings: { enabled: boolean; port: number };
  token: string;
}

interface SharedProtoRoot {
  configured: string | null;
  defaultRoot: string;
}

async function openSettings(tab: string): Promise<void> {
  if (!(await $("#settings").isExisting())) await browser.keys([MOD, ","]);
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
    await browser.keys([MOD, ","]);
    await expect($("#settings")).toHaveAttribute("data-tab", "appearance");
    expect(await $$("[role=tablist][aria-label='Settings sections'] [role=tab]").map((tab) => tab.getText())).toEqual([
      "Appearance",
      "Protos",
      "MCP",
      "History",
      "Flows",
      "Updates",
      "Command line",
      "Diagnostics",
      "Resources",
    ]);
    await expect($("#settings-title")).toHaveText("Appearance");
    await browser.keys(Key.Escape);
    await expect($("#settings")).not.toExist();
  });

  it("givenTheSideList_whenTheArrowKeysArePressed_thenTheViewFollowsAndWraps", async () => {
    await openSettings("appearance");
    await $("#settings-tab-appearance").click();
    await browser.keys(Key.ArrowDown);
    await expect($("#settings")).toHaveAttribute("data-tab", "protos");
    await expect($("#settings-tab-protos")).toBeFocused();
    await browser.keys(Key.ArrowUp);
    await browser.keys(Key.ArrowUp);
    await expect($("#settings")).toHaveAttribute("data-tab", "resources");
    await expect($("#settings-title")).toHaveText("Resources");
    await browser.keys(Key.Home);
    await expect($("#settings")).toHaveAttribute("data-tab", "appearance");
    await browser.keys(Key.Escape);
  });

  it("givenTheThemeList_whenTypedInto_thenTheMatchIsPickedFromTheKeyboard", async () => {
    await openSettings("appearance");
    const trigger = $("#settings-theme");
    const before = await trigger.getAttribute("value");
    await trigger.click();
    const options = "#settings-theme-list [role=option]";
    await expect($$(options)).toBeElementsArrayOfSize(THEME_COUNT);
    // Dark themes, one separator, light themes: the split is the one grouping the list needs.
    await expect($$("#settings-theme-list [role=separator]")).toBeElementsArrayOfSize(1);
    // The list takes the focus once it has mounted; keys sent before that reach the trigger,
    // whose Enter opens the list again. Under load (several apps in the headless box) that came
    // late enough to lose the typing.
    await browser.waitUntil(() =>
      browser.execute(() => document.activeElement?.closest("#settings-theme-list") != null),
    );
    await browser.keys(["s", "o", "l"]);
    await browser.keys(Key.Enter);
    await expect($("#settings-theme-list")).not.toBeExisting();
    await expect(trigger).toBeFocused();
    const picked = await trigger.getAttribute("value");
    expect(picked).not.toBe(before);
    expect(picked).toMatch(/^solarized-/);
    await pick("#settings-theme", before ?? "preman-dark");
    await browser.keys(Key.Escape);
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
    // Every view is drawn in one row shape: the value column starts on the same edge in Updates
    // and in Diagnostics, and the check sits beside the headline rather than at the far edge.
    // The column, not the value: a group of controls sits inset in a panel, a lone value bare.
    const columnEdge = (selector: string) =>
      browser.execute(
        (sel) => document.querySelector(sel)?.closest("section > div:last-child")?.getBoundingClientRect().left,
        selector,
      );
    await openSettings("updates");
    const running = await columnEdge("#update-running");
    await openSettings("diagnostics");
    expect(running).toBeDefined();
    expect(running).toBe(await columnEdge("#diagnostics-versions"));
    await openSettings("updates");
    const status = await $("#update-status");
    const headlineEnd = (await status.getLocation("x")) + (await status.getSize("width"));
    const gap = (await $("#update-check").getLocation("x")) - headlineEnd;
    expect(gap).toBeLessThanOrEqual(GAP_BESIDE_PX);

    await openSettings("diagnostics");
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
    // The buttons that change the field sit on its row, as Electron's reset does.
    expect(await $("#settings-default-proto-root").getLocation("y")).toBe(await field.getLocation("y"));
    expect(await $("#settings-choose-proto-root").getLocation("y")).toBe(await field.getLocation("y"));
    await expect($("#settings-proto-root-source")).toHaveText(expect.stringContaining("Using the default"));
    const moved = mkdtempSync(join(tmpdir(), "preman-live-root-"));
    await field.setValue(moved);
    // Leaving the field does not apply it: re-opening the workspace waits for Enter.
    await $("#settings-tab-protos").click();
    expect((await invoke<SharedProtoRoot>("shared_proto_root"))?.configured).toBeNull();
    await field.click();
    await browser.keys(Key.Enter);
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

  it("givenTheMcpTab_whenTheServerIsTurnedOn_thenAnAgentWithTheTokenListsTheWorkspace", async () => {
    await openSettings("mcp");
    await expect($("#mcp-enabled")).not.toBeSelected();
    await expect($("#mcp-state")).toHaveAttribute("data-state", "off");
    // A port of the spec's own, so a preman the developer has open keeps the default one.
    const port = MCP_PORT_FLOOR + Math.floor(Math.random() * MCP_PORT_SPAN);
    await $("#mcp-port").clearValue();
    await $("#mcp-port").setValue(String(port));
    await $("#settings-tab-mcp").click();
    await browser.waitUntil(async () => (await invoke<McpStatus>("mcp_status"))?.settings.port === port, {
      timeoutMsg: "the port was never saved",
    });
    // A typed value has no button to say it worked; the heading says it for a moment.
    await expect($("#settings-saved")).toHaveText("Saved");
    await expect($("#mcp-access-while-off")).toBeDisplayed();
    await $("#mcp-enabled").click();
    await expect($("#mcp-state")).toHaveAttribute("data-state", "listening");
    await expect($("#mcp-access-while-off")).not.toExist();
    await expect($("#mcp-snippet")).toHaveText(expect.stringContaining(`http://127.0.0.1:${port}/mcp`));
    // The page never shows the token; only Copy reveals it.
    const status = await invoke<McpStatus>("mcp_status");
    await expect($("#mcp-snippet")).not.toHaveText(expect.stringContaining(status?.token ?? "?"));
    await $("#mcp-client-codex").click();
    await expect($("#mcp-snippet")).toHaveText(expect.stringContaining("[mcp_servers.preman]"));
    await $("#mcp-transport-stdio").click();
    await expect($("#mcp-snippet")).toHaveText(expect.stringContaining('args = ["--mcp"]'));
    await expect($("#mcp-copy-snippet")).toHaveText("Copy");

    const url = `http://127.0.0.1:${port}/mcp`;
    const refused = await fetch(url, { method: "POST", headers: MCP_HEADERS, body: listWorkspaces });
    expect(refused.status).toBe(401);
    const answered = await fetch(url, {
      method: "POST",
      headers: { ...MCP_HEADERS, Authorization: `Bearer ${status?.token}` },
      body: listWorkspaces,
    });
    expect(answered.status).toBe(200);
    expect(await answered.text()).toContain(basename(WORKSPACE));

    await $("#mcp-enabled").click();
    await expect($("#mcp-state")).toHaveAttribute("data-state", "off");
    await browser.keys(Key.Escape);
  });

  it("givenTheMcpToken_whenRegenerateIsPressed_thenItAsksFirstAndCancelKeepsIt", async () => {
    await openSettings("mcp");
    await expect($("#mcp-enabled")).toHaveAttribute("role", "switch");
    const before = (await invoke<McpStatus>("mcp_status"))?.token;
    await $("#mcp-regenerate-token").click();
    await expect($("#ask-submit")).toHaveText("Regenerate");
    await $("#ask-cancel").click();
    expect((await invoke<McpStatus>("mcp_status"))?.token).toBe(before);
    await $("#mcp-regenerate-token").click();
    await $("#ask-submit").click();
    await browser.waitUntil(async () => (await invoke<McpStatus>("mcp_status"))?.token !== before, {
      timeoutMsg: "the token was never regenerated",
    });
    await browser.keys(Key.Escape);
  });

  it("givenAnEditor_whenCmdFIsPressed_thenItsFindBarOpens", async () => {
    await open("Ping");
    await $("[data-editor='json-template'] .cm-content").click();
    await browser.keys([MOD, "f"]);
    const bar = $("[data-editor='json-template'] [role=search][aria-label=Find]");
    await expect(bar).toBeDisplayed();
    await browser.keys(Key.Escape);
    await expect(bar).not.toExist();
  });
});
