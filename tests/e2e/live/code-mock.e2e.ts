import { cpSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { $, $$, browser, expect } from "@wdio/globals";

import { closeAll, closeSettings, invoke, pick, waitForTree } from "../support.js";

// A Postman code mock on the real engine (record 126): the spec copies the HTTP fixture's cart-api
// mock (config.yaml with the scenarios default, slow and flaky, and default.js keeping the cart in
// pm.state) into the workspace, starts it from its pane and calls it from node.
const HERE = dirname(fileURLToPath(import.meta.url));
const CART_FIXTURE = resolve(HERE, "..", "..", "fixtures", "http-ws", "postman", "mocks", "cart-api");
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const CART = join(WORKSPACE, "postman", "mocks", "cart-api");
const FIXTURE_ROW_COUNT = 7;
const CALL_SELECTOR = "#mock-calls [role=option]";
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;
const SETTLE_MS = 400;
const ROOMY_WINDOW = { width: 1400, height: 860 };
const RELOAD_TIMEOUT_MS = 15_000;
// Out of the default (47825) and below the OS's ephemeral range, as agents.e2e.ts picks one.
const MCP_PORT_FLOOR = 20_000;
const MCP_PORT_SPAN = 10_000;
const MCP_HEADERS = { "Content-Type": "application/json", Accept: "application/json, text/event-stream" };
const AGENT = "e2e-code-mock-agent";

interface McpStatus {
  settings: Record<string, unknown>;
  token: string;
}

async function address(): Promise<string> {
  const text = await $("#code-mock-address").getText();
  if (!text.startsWith("http://")) throw new Error(`no address on the pane: "${text}"`);
  return text;
}

async function refused(url: string): Promise<boolean> {
  try {
    await fetch(url, { signal: AbortSignal.timeout(2_000) });
    return false;
  } catch {
    return true;
  }
}

async function addItem(url: string, sku: string, scenario?: string): Promise<Response> {
  const headers: Record<string, string> = { "content-type": "application/json" };
  if (scenario) headers["x-mock-scenario"] = scenario;
  return fetch(`${url}/cart/items`, { method: "POST", headers, body: JSON.stringify({ sku, qty: 1 }) });
}

async function shoot(name: string): Promise<void> {
  if (!SCREENSHOT_DIR) return;
  mkdirSync(SCREENSHOT_DIR, { recursive: true });
  await browser.execute(() => {
    for (const animation of document.getAnimations()) {
      if (animation.effect?.getComputedTiming().iterations !== Infinity) animation.finish();
    }
  });
  await browser.pause(SETTLE_MS);
  await browser.saveScreenshot(join(SCREENSHOT_DIR, `${name}.png`));
}

async function shootElement(selector: string, name: string): Promise<void> {
  if (!SCREENSHOT_DIR) return;
  await browser.pause(SETTLE_MS);
  await $(selector).saveScreenshot(join(SCREENSHOT_DIR, `${name}.png`));
}

// Where each path starts, rounded to the pixel: one value when the method column holds every row.
async function pathEdges(selector: string): Promise<number[]> {
  return browser.execute(
    (query) => [...document.querySelectorAll(query)].map((each) => Math.round(each.getBoundingClientRect().left)),
    selector,
  );
}

// How far the first row the list shows sticks out above it: 0 when no row is cut at the top.
async function clippedAtTop(): Promise<number> {
  return browser.execute((query) => {
    const list = document.querySelector("#mock-calls");
    if (!list) return -1;
    const top = list.getBoundingClientRect().top;
    const rows = [...document.querySelectorAll(query)].map((each) => each.getBoundingClientRect());
    const first = rows.filter((row) => row.bottom > top + 1).sort((a, b) => a.top - b.top)[0];
    return first ? Math.max(0, Math.round(top - first.top)) : 0;
  }, CALL_SELECTOR);
}

async function theme(id: string): Promise<void> {
  await $("#open-settings").click();
  await pick("#settings-theme", id);
  await closeSettings();
}

describe("a code mock", () => {
  let original: { width: number; height: number };

  before(async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    original = await browser.getWindowSize();
    await browser.setWindowSize(ROOMY_WINDOW.width, ROOMY_WINDOW.height);
    cpSync(CART_FIXTURE, CART, { recursive: true });
    await $("#sidebar-code-mock-cart-api").waitForDisplayed({
      timeoutMsg: "the copied mock never reached the sidebar",
    });
  });

  after(async () => {
    await closeAll();
    await browser.setWindowSize(original.width, original.height);
  });

  it("givenAMockFolder_whenTheSidebarListsIt_thenItsEndpointsShowUnderIt", async () => {
    await expect($("#sidebar-mock")).toHaveText(expect.stringContaining("Mocks"));
    await expect($("#sidebar-code-mock-cart-api")).toHaveText(expect.stringContaining("cart-api"));
    const endpoints = await $$("#sidebar-mock [data-endpoint]").map((each) => each.getAttribute("data-endpoint"));
    expect(endpoints).toEqual(["POST /cart/items", "GET /cart", "POST /checkout"]);
    expect(new Set(await pathEdges("#sidebar-mock [data-endpoint] [data-path]")).size).toBe(1);
    await expect($("[data-code-mock='cart-api']")).toHaveAttribute("aria-label", "cart-api: Stopped");
  });

  it("givenTheMock_whenOpenedAndStarted_thenItListensAndShowsItsScript", async () => {
    await $("[data-code-mock='cart-api']").click();
    await expect($("#code-mock-pane")).toBeDisplayed();
    await expect($("#code-mock-state")).toHaveText("Stopped");
    await expect($("#code-mock-pane .cm-content")).toHaveText(expect.stringContaining("@endpoint POST /cart/items"));
    const scenarios = await $$("#code-mock-pane [id^='code-mock-scenario-']").map((each) => each.getText());
    expect(scenarios.map((each) => each.trim())).toEqual(["default", "slow", "flaky"]);
    await expect($("#code-mock-header")).toHaveText("x-mock-scenario: default");
    await $("#code-mock-pane button[aria-label='Start mock']").click();
    await expect($("#code-mock-state")).toHaveText("Listening");
    expect(await address()).toMatch(/^http:\/\/127\.0\.0\.1:\d+$/);
    await expect($("[data-code-mock='cart-api']")).toHaveAttribute(
      "aria-label",
      expect.stringContaining("cart-api: Listening on http://127.0.0.1:"),
    );
  });

  it("givenAListeningMock_whenNodeCallsIt_thenTheScriptAnswersAndKeepsTheCart", async () => {
    const url = await address();
    const added = await addItem(url, "tea");
    expect(added.status).toBe(201);
    expect(added.headers.get("x-preman-mock")).toBe("script");
    expect(added.headers.get("x-preman-mock-scenario")).toBe("default");
    expect(await added.json()).toEqual({ items: 1 });

    const cart = await fetch(`${url}/cart`);
    expect(await cart.json()).toEqual({ items: [{ sku: "tea", qty: 1 }] });

    const flaky = await addItem(url, "milk", "flaky");
    expect(flaky.status).toBe(503);
    expect(await flaky.json()).toEqual({
      error: { message: "Service Unavailable", statusCode: 503 },
      scenario: "flaky",
    });

    await browser.waitUntil(async () => (await $$(CALL_SELECTOR).length) === 3, {
      timeoutMsg: "the three calls never reached the pane",
    });
    await expect($("#code-mock-count")).toHaveText("3 calls");
    expect(await $$(CALL_SELECTOR)[0].getText()).toContain("flaky");
    await $$(CALL_SELECTOR)[2].click();
    await expect($("#mock-call-target")).toHaveText("/cart/items");
    await $("#mock-side-log").click();
    await expect($("#mock-call-notes")).toHaveText(expect.stringContaining('pm.state set "cart" (shared)'));
    await expect($("#mock-call-notes")).toHaveText(expect.stringContaining("added tea"));
    expect(new Set(await pathEdges(`${CALL_SELECTOR} [data-path]`)).size).toBe(1);
  });

  it("givenTheStateView_whenShown_thenTheCartIsKeptWithTheCallThatSetIt", async () => {
    await $("#code-mock-view-state").click();
    await expect($("#code-mock-state-view [data-key='cart']")).toBeDisplayed();
    await $("#code-mock-state-view [data-key='cart']").click();
    await expect($("#code-mock-state-key")).toHaveText("cart");
    await expect($("#code-mock-state-set-by")).toHaveText(expect.stringContaining("set by POST /cart/items"));
    await expect($("#code-mock-state-view .cm-content")).toHaveText(expect.stringContaining('"sku": "tea"'));
  });

  it("givenTheEndpointsView_whenShown_thenEachCountsItsCalls", async () => {
    await $("#code-mock-view-endpoints").click();
    await expect($("#code-mock-endpoints [data-endpoint='POST /cart/items']")).toHaveAttribute("data-calls", "2");
    await expect($("#code-mock-endpoints [data-endpoint='GET /cart']")).toHaveAttribute("data-calls", "1");
    await expect($("#code-mock-endpoints [data-endpoint='POST /checkout']")).toHaveAttribute("data-calls", "0");
    await $("#code-mock-view-calls").click();
  });

  it("givenTheScriptChangesOnDisk_whenSaved_thenTheNextCallGetsTheNewHandler", async () => {
    const url = await address();
    const script = join(CART, "default.js");
    const before = readFileSync(script, "utf8");
    writeFileSync(script, before.replace('error: "Not found"', 'error: "Nothing here"'));
    await browser.waitUntil(
      async () => {
        const answer = await fetch(`${url}/nowhere`);
        return ((await answer.json()) as { error?: string }).error === "Nothing here";
      },
      { timeout: RELOAD_TIMEOUT_MS, timeoutMsg: "the running mock never took the saved script" },
    );
    const cart = await fetch(`${url}/cart`);
    expect(await cart.json()).toEqual({ items: [{ sku: "tea", qty: 1 }] });
  });

  it("givenThePane_whenPictured_thenLightAndDarkAreSaved", async () => {
    for (const [id, name] of [
      ["catppuccin-light", "light"],
      ["catppuccin-dark", "dark"],
    ]) {
      await theme(id);
      await $("[data-code-mock='cart-api']").click();
      await $("#code-mock-view-calls").click();
      // The oldest call, the first item added, is the last row.
      const rows = await $$(CALL_SELECTOR).getElements();
      await rows[rows.length - 1].click();
      await expect($("#mock-call-target")).toHaveText("/cart/items");
      await browser.waitUntil(async () => (await clippedAtTop()) === 0, {
        timeoutMsg: "the first call shown is cut at the list's top edge",
      });
      await shoot(`code-mock-calls-${name}`);
      await $("#code-mock-view-state").click();
      await $("#code-mock-state-view [data-key='cart']").click();
      await expect($("#code-mock-state-set-by")).toBeDisplayed();
      await shoot(`code-mock-state-${name}`);
      await $("#code-mock-state-view button[aria-label='Clear session']").click();
      await expect($("#ask-dialog")).toBeDisplayed();
      await shoot(`code-mock-clear-confirm-${name}`);
      await $("#ask-cancel").click();
      await expect($("#ask-dialog")).not.toBeExisting();
      await $("#code-mock-view-log").click();
      await expect($("#code-mock-lines")).toBeDisplayed();
      await shoot(`code-mock-log-${name}`);
      await $("#code-mock-view-endpoints").click();
      await expect($("#code-mock-endpoints")).toBeDisplayed();
      await shoot(`code-mock-endpoints-${name}`);
      await shootElement("#code-mock-scenarios", `code-mock-scenarios-${name}`);
      await shootElement("#sidebar-mock", `sidebar-mocks-${name}`);
      await $("#code-mock-view-calls").click();
    }
  });

  it("givenTheStateView_whenAKeyIsDeletedAndTheSessionCleared_thenTheScriptSeesThem", async () => {
    const url = await address();
    await $("#code-mock-view-state").click();
    await $("#code-mock-state-view [data-key='cart']").click();
    await $("#code-mock-state-view button[aria-label='Delete key']").click();
    await expect($("#code-mock-state-view [data-key='cart']")).not.toBeExisting();
    expect(await (await fetch(`${url}/cart`)).json()).toEqual({ items: [] });

    expect((await addItem(url, "rice")).status).toBe(201);
    await expect($("#code-mock-state-view [data-key='cart']")).toBeDisplayed();
    await $("#code-mock-state-view button[aria-label='Clear session']").click();
    await expect($("#ask-dialog")).toHaveText(expect.stringContaining("Clear session shared?"));
    await $("#ask-cancel").click();
    await expect($("#code-mock-state-view [data-key='cart']")).toBeDisplayed();
    await $("#code-mock-state-view button[aria-label='Clear session']").click();
    await $("#ask-submit").click();
    await expect($("#code-mock-state-view [data-key]")).not.toBeExisting();
    expect(await (await fetch(`${url}/cart`)).json()).toEqual({ items: [] });
    await $("#code-mock-view-calls").click();
  });

  it("givenAListeningMock_whenStopped_thenItsPortRefuses", async () => {
    const url = await address();
    await $("#code-mock-pane button[aria-label='Stop mock']").click();
    await expect($("#code-mock-state")).toHaveText("Stopped");
    await expect($("[data-code-mock='cart-api']")).toHaveAttribute("aria-label", "cart-api: Stopped");
    expect(await refused(`${url}/cart`)).toBe(true);
    for (const [id, name] of [
      ["catppuccin-light", "light"],
      ["catppuccin-dark", "dark"],
    ]) {
      await theme(id);
      await $("[data-code-mock='cart-api']").click();
      await expect($("#code-mock-state")).toHaveText("Stopped");
      await shoot(`code-mock-stopped-${name}`);
    }
  });

  it("givenAnAgent_whenItRunsTheCodeMockOverMcp_thenItReadsItsCallsAndStateAndClearsThem", async () => {
    const before = await invoke<McpStatus>("mcp_status");
    const port = MCP_PORT_FLOOR + Math.floor(Math.random() * MCP_PORT_SPAN);
    const status = await invoke<McpStatus>("save_mcp_settings", {
      settings: { ...before?.settings, enabled: true, port, allowRun: true },
    });
    const endpoint = `http://127.0.0.1:${port}/mcp`;
    const mcpLog: { tool: string; arguments: Record<string, unknown>; answer: unknown }[] = [];
    let next = 0;
    const mcp = async (tool: string, args: Record<string, unknown>): Promise<Record<string, unknown>> => {
      next += 1;
      const response = await fetch(endpoint, {
        method: "POST",
        headers: { ...MCP_HEADERS, Authorization: `Bearer ${status?.token ?? ""}`, "x-preman-client": AGENT },
        body: JSON.stringify({
          jsonrpc: "2.0",
          id: next,
          method: "tools/call",
          params: { name: tool, arguments: args },
        }),
      });
      const body = (await response.json()) as { result: { isError?: boolean; content: { text: string }[] } };
      const text = body.result.content.map((part) => part.text).join("\n");
      if (body.result.isError) throw new Error(`${tool} failed: ${text}`);
      const answer = JSON.parse(text) as Record<string, unknown>;
      mcpLog.push({ tool, arguments: args, answer });
      return answer;
    };
    const listed = (await mcp("list_workspaces", {})) as unknown as { root: string; open: boolean }[];
    const workspace = listed.find((each) => each.open)?.root ?? "";

    const mocks = (await mcp("list_mocks", { workspace })).codeMocks as { mock: string }[];
    expect(mocks.map((each) => each.mock)).toEqual(["cart-api"]);
    const started = await mcp("start_mock", { workspace, mock: "cart-api", port: 0, scenario: "default" });
    expect(started.state).toBe("listening");
    await expect($("#code-mock-state")).toHaveText("Listening");
    const url = started.url as string;
    expect((await addItem(url, "agent-tea")).status).toBe(201);
    expect((await addItem(url, "agent-tea", "flaky")).status).toBe(503);
    let calls: { id: number; path: string }[] = [];
    await browser.waitUntil(async () => {
      calls = ((await mcp("list_mock_calls", { workspace, mock: "cart-api" })).calls ?? []) as typeof calls;
      return calls.length >= 2;
    });
    const read = await mcp("read_mock_call", { workspace, mock: "cart-api", id: calls[calls.length - 1].id });
    expect(read.body).toBe('{"sku":"agent-tea","qty":1}');
    const state = (await mcp("read_mock_state", { workspace, mock: "cart-api" })).values as { key: string }[];
    expect(state.map((each) => each.key)).toContain("cart");
    expect((await mcp("clear_mock_state", { workspace, mock: "cart-api", key: "cart" })).deleted).toBe(1);
    expect(await (await fetch(`${url}/cart`)).json()).toEqual({ items: [] });
    expect((await mcp("stop_mock", { workspace, mock: "cart-api" })).state).toBe("stopped");
    await expect($("#code-mock-state")).toHaveText("Stopped");
    expect(await refused(`${url}/cart`)).toBe(true);
    if (SCREENSHOT_DIR)
      writeFileSync(join(SCREENSHOT_DIR, "code-mock-mcp.log.json"), `${JSON.stringify(mcpLog, null, 2)}\n`);
  });
});
