import { join } from "node:path";

import { $, $$, browser, expect } from "@wdio/globals";

import { invoke, open, row, tabState, waitForTree } from "../support.js";

// Agents driving the window over MCP (record 099): the status bar's chip, the Agents and
// Environments sections, and the tab tools, each called the way an agent calls them, over HTTP
// with the token, against the real engine and a throwaway copy of the fixture.
const FIXTURE_ROW_COUNT = 7;
const AGENT = "e2e-agent";
// Out of the default (47825) and below the OS's ephemeral range.
const MCP_PORT_FLOOR = 20_000;
const MCP_PORT_SPAN = 10_000;
const MCP_HEADERS = { "Content-Type": "application/json", Accept: "application/json, text/event-stream" };
const OUTPUT_DIR = process.env.PREMAN_SCREENSHOT_DIR;
const SETTLE_MS = 400;

interface McpSettings {
  enabled: boolean;
  port: number;
  allowRun: boolean;
  allowEdit: boolean;
  openTabs: "background" | "switch" | "agent";
  allowFocus: boolean;
}

interface McpStatus {
  settings: McpSettings;
  token: string;
}

interface Called {
  isError: boolean;
  text: string;
  json: Record<string, unknown> | unknown[] | null;
}

let url = "";
let token = "";
let next = 0;

async function call(name: string, args: Record<string, unknown> = {}): Promise<Called> {
  next += 1;
  const response = await fetch(url, {
    method: "POST",
    headers: { ...MCP_HEADERS, Authorization: `Bearer ${token}`, "x-preman-client": AGENT },
    body: JSON.stringify({ jsonrpc: "2.0", id: next, method: "tools/call", params: { name, arguments: args } }),
  });
  const body = (await response.json()) as { result: { isError?: boolean; content: { text: string }[] } };
  const text = body.result.content.map((part) => part.text).join("\n");
  return { isError: body.result.isError === true, text, json: parsed(text) };
}

function parsed(text: string): Called["json"] {
  try {
    return JSON.parse(text) as Called["json"];
  } catch {
    return null;
  }
}

async function shoot(name: string): Promise<void> {
  if (!OUTPUT_DIR) return;
  await browser.pause(SETTLE_MS);
  await browser.saveScreenshot(join(OUTPUT_DIR, `agents-${name}.png`));
}

function tab(title: string): ReturnType<typeof $> {
  return $(`#tab-strip [role=tab][title="${title}"]`);
}

describe("agents driving the window", () => {
  before(async () => {
    await waitForTree(FIXTURE_ROW_COUNT);
    const before = await invoke<McpStatus>("mcp_status");
    const port = MCP_PORT_FLOOR + Math.floor(Math.random() * MCP_PORT_SPAN);
    const settings: McpSettings = {
      ...(before?.settings as McpSettings),
      enabled: true,
      port,
      allowRun: true,
      allowEdit: true,
      openTabs: "background",
      allowFocus: false,
    };
    const status = await invoke<McpStatus>("save_mcp_settings", { settings });
    token = status?.token ?? "";
    url = `http://127.0.0.1:${port}/mcp`;
  });

  it("givenTheServerOn_whenNoAgentCalled_thenTheChipIsIdleAndTheAgentsSectionSaysSo", async () => {
    await expect($("#mcp-chip")).toHaveAttribute("data-tone", "idle");
    await expect($("#mcp-chip")).toHaveText("MCP");
    // The chip sits at the right of the status bar, before the console's toggle.
    const order = await browser.execute(() => {
      const chip = document.querySelector("#mcp-chip");
      const toggle = document.querySelector("#toggle-console");
      return chip && toggle ? chip.compareDocumentPosition(toggle) & Node.DOCUMENT_POSITION_FOLLOWING : 0;
    });
    expect(order).not.toBe(0);
    await expect($("#agents-empty")).toHaveText("No agent has called preman yet.");
    await expect($("#section-collections")).toHaveAttribute("aria-expanded", "true");
    await expect($("#section-environments")).toHaveAttribute("aria-expanded", "true");
    await expect($("#section-agents")).toHaveAttribute("aria-expanded", "true");
    await shoot("1-idle");
  });

  it("givenTheEnvironmentsSection_whenARowIsClicked_thenTheWindowSendsWithIt", async () => {
    await $("#sidebar-environments [data-environment='LOCAL'] [role=radio]").click();
    await expect($("#sidebar-environments [data-environment='LOCAL'] [role=radio]")).toHaveAttribute(
      "aria-checked",
      "true",
    );
    await expect($("#environment-select")).toHaveText(expect.stringContaining("LOCAL"));
    await $("#sidebar-environments [data-environment=''] [role=radio]").click();
    await expect($("#environment-select")).toHaveText(expect.stringContaining("No environment"));
  });

  it("givenAFolderPath_whenAnAgentOpensARequest_thenItsTabOpensBehindTheReadersAndCarriesTheMark", async () => {
    await open("Ping");
    const opened = await call("open_request", { collection: "payment", folder: "nested", request: "Deep Echo" });
    expect(opened.isError).toBe(false);
    expect(opened.json).toMatchObject({ shown: "background", path: "payment/nested/Deep Echo" });
    await expect(tab("Deep Echo")).toExist();
    // The reader's tab keeps its place.
    expect((await tabState()).active).toBe("Ping");
    await expect(tab("Deep Echo").$("[data-testid=tab-agent]")).toHaveAttribute("aria-label", `Opened by ${AGENT}`);
    await expect(row("Deep Echo").$("[data-agent-mark]")).toExist();
    await expect($("#mcp-chip")).toHaveAttribute("data-tone", "recent");
    await expect($("#mcp-chip")).toHaveText("MCP 1");
    await expect($(`[data-agent='${AGENT}']`)).toExist();
    await expect($("[data-call='open_request']")).toHaveText(expect.stringContaining("Deep Echo"));
    await shoot("2-opened-in-background");
  });

  it("givenAFolderThatIsNotThere_whenAnAgentOpensFromIt_thenItIsRefusedWithWhatTheCollectionHolds", async () => {
    const refused = await call("open_request", { collection: "payment", folder: "missing", request: "Ping" });
    expect(refused.isError).toBe(true);
    expect(refused.text).toContain('no folder "missing"');
    expect(refused.text).toContain("nested (folder)");
    await expect($("[data-call='open_request'][data-refused]")).toExist();
  });

  it("givenAnAgentsTab_whenItReadsAndEditsIt_thenTheDraftChangesUnsavedAndAStaleRevisionIsRefused", async () => {
    const read = await call("read_tab", { tab: "Deep Echo" });
    expect(read.isError).toBe(false);
    const { text, revision } = read.json as { text: string; revision: string };
    expect(text).toContain("name: Deep Echo");
    const edited = await call("edit_tab", {
      tab: "Deep Echo",
      revision,
      edits: [{ old_text: "name: Deep Echo", new_text: "name: Deep Echo\ndescription: edited by an agent" }],
    });
    expect(edited.isError).toBe(false);
    expect(edited.json).toMatchObject({ dirty: true });
    await expect(tab("Deep Echo").$("[data-testid=tab-agent]")).toHaveAttribute("aria-label", `Edited by ${AGENT}`);
    const stale = await call("edit_tab", {
      tab: "Deep Echo",
      revision,
      edits: [{ old_text: "Deep", new_text: "Shallow" }],
    });
    expect(stale.isError).toBe(true);
    expect(stale.text).toContain("changed since revision");
    await tab("Deep Echo").click();
    await shoot("3-edited-draft");
  });

  it("givenTheActiveTab_whenAnAgentReadsIt_thenItIsTheOneTheReaderIsOn", async () => {
    const read = await call("read_tab", { tab: "active" });
    expect(read.json).toMatchObject({ tab: expect.stringContaining("Deep Echo"), active: true, dirty: true });
    const tabs = await call("list_tabs");
    const listed = tabs.json as { title: string; agent: string | null }[];
    expect(listed.map((each) => each.title)).toEqual(["Ping", "Deep Echo"]);
    expect(listed.find((each) => each.title === "Ping")?.agent).toBeNull();
  });

  it("givenANewName_whenAnAgentCreatesARequest_thenItIsInTheTreeAndATakenNameIsRefused", async () => {
    const created = await call("create_request", {
      collection: "payment",
      folder: "nested",
      name: "Agent Made",
      protocol: "http",
    });
    expect(created.isError).toBe(false);
    expect(created.json).toMatchObject({ path: "payment/nested/Agent Made", shown: "background" });
    await expect(row("Agent Made")).toExist();
    await expect(tab("Agent Made")).toExist();
    const taken = await call("create_request", { collection: "payment", name: "Ping", protocol: "grpc" });
    expect(taken.isError).toBe(true);
    expect(taken.text).toContain('already holds "Ping"');
  });

  it("givenTheReadersTab_whenAnAgentClosesIt_thenItIsRefusedButItsOwnCleanTabCloses", async () => {
    const refused = await call("close_tab", { tab: "Ping" });
    expect(refused.isError).toBe(true);
    expect(refused.text).toContain("is the user's tab");
    const closed = await call("close_tab", { tab: "Agent Made" });
    expect(closed.isError).toBe(false);
    await expect(tab("Agent Made")).not.toExist();
  });

  it("givenAnEnvironmentName_whenAnAgentSelectsIt_thenThePickerAndTheSectionShowIt", async () => {
    const unknown = await call("select_environment", { environment: "PROD" });
    expect(unknown.isError).toBe(true);
    expect(unknown.text).toContain("LOCAL");
    const chosen = await call("select_environment", { environment: "LOCAL" });
    expect(chosen.isError).toBe(false);
    await expect($("#environment-select")).toHaveText(expect.stringContaining("LOCAL"));
    await expect($("#sidebar-environments [data-environment='LOCAL'] [role=radio]")).toHaveAttribute(
      "aria-checked",
      "true",
    );
  });

  it("givenRowsAnAgentHolds_whenTheHeldFilterIsOn_thenOnlyThoseAndTheirFoldersShow", async () => {
    await $("#held-filter").click();
    await browser.waitUntil(async () => (await $$("[role=treeitem]").length) === 3, {
      timeoutMsg: "the held filter did not narrow the tree",
    });
    await shoot("4-held-filter");
    await $("#held-filter").click();
    await waitForTree(FIXTURE_ROW_COUNT + 1);
  });

  it("givenAFoldedCollection_whenAnAgentReveals_thenItUnfoldsAndSelectsTheRequest", async () => {
    await $("#fold-all").click();
    await browser.waitUntil(async () => (await $$("[role=treeitem]").length) === 1);
    // The folded collection still says an agent holds something inside it.
    await expect($("[role=treeitem] [data-agent-mark]")).toExist();
    await shoot("5-folded-roll-up");
    const revealed = await call("reveal", { collection: "payment", folder: "nested", request: "Deep Echo" });
    expect(revealed.isError).toBe(false);
    await expect(row("Deep Echo")).toHaveAttribute("aria-selected", "true");
  });

  it("givenAnAgentsTab_whenItSendsIt_thenTheDraftIsSavedAndTheRunAnswers", async () => {
    const sent = await call("send_tab", { tab: "Deep Echo", wait_seconds: 20 });
    expect(sent.text).toContain("runId");
    await expect(tab("Deep Echo").$("[data-testid=tab-agent]")).toHaveAttribute("aria-label", `Opened by ${AGENT}`);
    await expect($("[data-call='send_tab']")).toExist();
    await shoot("6-sent");
  });

  it("givenTheChip_whenClicked_thenTheAgentsSectionOpens", async () => {
    await $("#section-agents").click();
    await expect($("#section-agents")).toHaveAttribute("aria-expanded", "false");
    await $("#mcp-chip").click();
    await expect($("#section-agents")).toHaveAttribute("aria-expanded", "true");
    await expect($(`[data-agent='${AGENT}']`)).toBeDisplayed();
    await shoot("7-agents-section");
  });

  it("givenTheServerTurnedOff_whenTheAgentsSectionShows_thenTheChipGoesAndTheSectionPointsToSettings", async () => {
    const status = await invoke<McpStatus>("mcp_status");
    await invoke<McpStatus>("save_mcp_settings", { settings: { ...status?.settings, enabled: false } });
    await expect($("#mcp-chip")).not.toExist();
    await expect($("#agents-open-settings")).toBeDisplayed();
    await $("#agents-open-settings").click();
    await expect($("#settings")).toHaveAttribute("data-tab", "mcp");
    await expect($("#mcp-open-tabs-background")).toExist();
    await shoot("8-settings-window");
  });
});
