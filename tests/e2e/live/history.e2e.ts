import { basename } from "node:path";

import { $, $$, browser, expect } from "@wdio/globals";
import { Key } from "webdriverio";

import { closeSettings, invoke, open, waitForTree } from "../support.js";

// What the app sent, kept in the profile's history.sqlite (record 095): the user's sends and an
// agent's through MCP, read back in the History overlay, the response pane's picker and Settings.
// Nothing listens on the fixture's gRPC port, so every send is a transport failure, which history
// keeps as it keeps a success.
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const FIXTURE_ROW_COUNT = 7;
const ECHO_METHOD = "test.echo.EchoService.Echo";
const AGENT = "E2E Agent";
const PURPOSE = "check the echo service answers";
const AGENT_WAIT_SECONDS = 20;
const ROW_SELECTOR = "#history-list [role=option]";

// Out of the default (47825) and below the OS's ephemeral range.
const MCP_PORT_FLOOR = 20_000;
const MCP_PORT_SPAN = 10_000;
const MCP_HEADERS = { "Content-Type": "application/json", Accept: "application/json, text/event-stream" };

interface McpSettings {
  enabled: boolean;
  port: number;
  allowRun: boolean;
  allowEdit: boolean;
}

interface McpStatus {
  settings: McpSettings;
  token: string;
  activity: { tool: string; outcome: string; client?: string }[];
}

interface HistoryRow {
  id: number;
  kind: string;
  name: string;
  agent?: string;
}

async function rowTexts(): Promise<string[]> {
  return $$(ROW_SELECTOR).map((row) => row.getText());
}

async function waitForRows(count: number, message: string): Promise<void> {
  await browser.waitUntil(async () => (await $$(ROW_SELECTOR).length) >= count, { timeoutMsg: message });
}

async function rows(source: string): Promise<HistoryRow[]> {
  return (await invoke<HistoryRow[]>("history_list", { query: { root: WORKSPACE, source } })) ?? [];
}

async function sendEcho(): Promise<void> {
  await $("#request-send").click();
  await expect($("#response-pane[data-status='done']")).toBeDisplayed();
}

describe("request history", () => {
  before(async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
  });

  it("givenTwoSends_whenTheResponseShows_thenThePickerNamesTheLatestOfTwo", async () => {
    await open("Echo");
    await expect($("#request-method-path")).toHaveValue(ECHO_METHOD);
    await sendEcho();
    await sendEcho();
    await expect($("#response-history")).toHaveText(expect.stringContaining("2 of 2"));
    await $("#response-history").click();
    const menu = $("[role=menu]");
    await expect(menu).toBeDisplayed();
    await expect(menu).toHaveText(expect.stringContaining("Open in History"));
    await browser.keys(Key.Escape);
  });

  it("givenASend_whenHistoryOpens_thenTheEntryShowsWhatWasSent", async () => {
    await $("#open-history").click();
    await expect($("#history-pane")).toBeDisplayed();
    await expect($("#history-meta")).toHaveText(expect.stringContaining(basename(WORKSPACE)));
    await waitForRows(2, "the two sends were never listed");
    expect((await rowTexts()).every((text) => text.includes("Echo") && text.includes("You"))).toBe(true);
    await $$(ROW_SELECTOR)[0].click();
    await expect($("#history-entry")).toBeDisplayed();
    await expect($("#history-url")).toHaveText(expect.stringContaining(ECHO_METHOD));
    await expect($("#history-facts")).toBeDisplayed();
    await expect($("#history-agent")).not.toExist();
  });

  it("givenAnAgentRunThroughMcp_whenHistoryIsFiltered_thenTheRunNamesTheAgentAndItsPurpose", async () => {
    const port = MCP_PORT_FLOOR + Math.floor(Math.random() * MCP_PORT_SPAN);
    await invoke("save_mcp_settings", { settings: { enabled: true, port, allowRun: true, allowEdit: false } });
    const status = await invoke<McpStatus>("mcp_status");
    const call = JSON.stringify({
      jsonrpc: "2.0",
      id: 1,
      method: "tools/call",
      params: { name: "run", arguments: { request: "Echo", purpose: PURPOSE, wait_seconds: AGENT_WAIT_SECONDS } },
    });
    const answered = await fetch(`http://127.0.0.1:${port}/mcp`, {
      method: "POST",
      headers: { ...MCP_HEADERS, Authorization: `Bearer ${status?.token}`, "X-Preman-Client": AGENT },
      body: call,
    });
    expect(answered.status).toBe(200);
    await browser.waitUntil(async () => (await rows("agents")).some((row) => row.agent === AGENT), {
      timeoutMsg: "the agent's run was never kept as the agent's",
    });

    await $$("[aria-label='Sent by'] button")[2].click();
    await waitForRows(1, "the agent's run was never listed");
    const texts = await rowTexts();
    expect(texts.every((text) => text.includes(AGENT))).toBe(true);
    await $$(ROW_SELECTOR)[0].click();
    await expect($("#history-agent")).toHaveText(expect.stringContaining(AGENT));
    await expect($("#history-agent")).toHaveText(expect.stringContaining(PURPOSE));
    await $$("[aria-label='Sent by'] button")[0].click();
  });

  it("givenAnAgentsCalls_whenTheMcpTabOpens_thenRecentActivityListsThem", async () => {
    await $("#history-close").click();
    await expect($("#history-pane")).not.toExist();
    await browser.keys([Key.Command, ","]);
    await $("#settings-tab-mcp").click();
    await expect($("#mcp-activity")).toHaveText(expect.stringContaining("run"));
    await expect($("#mcp-activity")).toHaveText(expect.stringContaining(AGENT));
    const status = await invoke<McpStatus>("mcp_status");
    await invoke("save_mcp_settings", { settings: { ...status?.settings, enabled: false } });
  });

  it("givenTheHistoryTab_whenAWorkspaceIsCleared_thenItsEntriesAreGone", async () => {
    await $("#settings-tab-history").click();
    await expect($("#history-enabled")).toBeSelected();
    await expect($("#history-file")).toHaveText(expect.stringContaining("history.sqlite"));
    await expect($("#history-workspaces")).toHaveText(expect.stringContaining(basename(WORKSPACE)));
    const cleared = await invoke("history_clear", { root: WORKSPACE });
    expect(cleared).not.toBeNull();
    expect(await rows("all")).toEqual([]);
    await browser.keys(Key.Escape);
    await expect($("#settings")).not.toExist();
  });
});
