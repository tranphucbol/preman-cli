import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { $, $$, browser, expect } from "@wdio/globals";

import { invoke, open, pickItem, rightClick, row, tabState, waitForTree } from "../support.js";

// Agents driving the window over MCP (record 099): the status bar's chip, the Agents and
// Environments sections, and the tab tools, each called the way an agent calls them, over HTTP
// with the token, against the real engine and a throwaway copy of the fixture. What an agent
// writes stays a draft until the reader saves it (record 100), so the files are read to prove it.
const FIXTURE_ROW_COUNT = 7;
const DEEP_ECHO_FILE = "postman/collections/payment/nested/Deep Echo.request.yaml";
const AGENT_MADE_FILE = "postman/collections/payment/nested/Agent Made.request.yaml";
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
  writeCollection: boolean;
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

/** The throwaway copy the window shows, as the agent sees it. */
async function workspaceRoot(): Promise<string> {
  const listed = await call("list_workspaces");
  const known = (Array.isArray(listed.json) ? listed.json : []) as { root: string; open: boolean }[];
  const shown = known.find((each) => each.open);
  if (!shown) throw new Error(`no open workspace in ${listed.text}`);
  return shown.root;
}

/** Types into the tree's filter the way a keystroke reaches the page: a value and an `input` event. */
async function filter(text: string): Promise<void> {
  await browser.execute((value: string) => {
    const field = document.querySelector<HTMLInputElement>("#tree-filter");
    if (!field) throw new Error("no #tree-filter");
    field.value = value;
    field.dispatchEvent(new Event("input", { bubbles: true }));
  }, text);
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
      writeCollection: true,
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

  it("givenTheEnvironmentsSection_whenARowIsClicked_thenItShowsItsVariablesAndOnlyItsRadioSendsWithIt", async () => {
    await $("#sidebar-environments [data-environment='']").moveTo();
    await $("#sidebar-environments [data-environment=''] [role=radio]").click();
    await expect($("#environment-select")).toHaveText(expect.stringContaining("No environment"));
    // The row shows the table and leaves the environment the window sends with alone.
    await $("#sidebar-environments [data-environment='LOCAL'] [data-variables]").click();
    await expect($("#variables-pane")).toBeDisplayed();
    await expect($("#variables-environment")).toHaveText(expect.stringContaining("LOCAL"));
    await expect($("#sidebar-environments [data-environment='LOCAL']")).toHaveAttribute("data-viewed", "");
    await expect($("#sidebar-environments [data-environment='LOCAL'] [role=radio]")).toHaveAttribute(
      "aria-checked",
      "false",
    );
    await expect($("#environment-select")).toHaveText(expect.stringContaining("No environment"));
    await shoot("env-1-shown-not-chosen");
    // The pane offers what the row did not do.
    await $("#variables-use").click();
    await expect($("#environment-select")).toHaveText(expect.stringContaining("LOCAL"));
    await expect($("#variables-use")).not.toBeExisting();
    await shoot("env-2-used-from-the-pane");
    await $("#sidebar-environments [data-environment='']").moveTo();
    await $("#sidebar-environments [data-environment=''] [role=radio]").click();
    await $("#sidebar-environments [data-environment='LOCAL']").moveTo();
    await $("#sidebar-environments [data-environment='LOCAL'] [role=radio]").click();
    await expect($("#sidebar-environments [data-environment='LOCAL'] [role=radio]")).toHaveAttribute(
      "aria-checked",
      "true",
    );
    await expect($("#environment-select")).toHaveText(expect.stringContaining("LOCAL"));
    await $("#variables-close").click();
    await expect($("#variables-pane")).not.toBeExisting();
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
    await expect($("#mcp-chip")).toHaveText("MCP · 1 agent");
    await expect($(`[data-agent='${AGENT}'] [data-agent-state]`)).toHaveAttribute("data-agent-state", "recent");
    await expect($("[data-topic='Deep Echo'] + * > [data-call='open_request']")).toExist();
    await shoot("2-opened-in-background");
  });

  it("givenAFolderThatIsNotThere_whenAnAgentOpensFromIt_thenItIsRefusedWithWhatTheCollectionHolds", async () => {
    const refused = await call("open_request", { collection: "payment", folder: "missing", request: "Ping" });
    expect(refused.isError).toBe(true);
    expect(refused.text).toContain('no folder "missing"');
    expect(refused.text).toContain("nested (folder)");
    // The call says it failed; its request counts the failures beside its calls.
    await expect($("[data-call='open_request'][data-refused]")).toHaveText(expect.stringContaining("failed"));
    await expect($("[data-topic='Ping'] [data-failed]")).toHaveText("1 failed");
  });

  it("givenAnAgentsTab_whenItReadsAndEditsIt_thenTheDraftChangesUnsavedAndAStaleRevisionIsRefused", async () => {
    const read = await call("read_tab", { tab: "Deep Echo" });
    expect(read.isError).toBe(false);
    const { text, revision } = read.json as { text: string; revision: string };
    expect(text).toContain("name: Deep Echo");
    const edited = await call("edit_tab", {
      tab: "Deep Echo",
      revision,
      edits: [
        { old_text: "name: Deep Echo", new_text: "name: Deep Echo\ndescription: edited by an agent" },
        { old_text: '"text": "deep"', new_text: '"text": "deep, from an agent"' },
      ],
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
    // The form shows the draft, not the file: the message is the agent's.
    await expect($("#request-editor .cm-content")).toHaveText(expect.stringContaining("deep, from an agent"));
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

  it("givenANewName_whenAnAgentCreatesARequest_thenItIsADraftRowNoFileHoldsAndATakenNameIsRefused", async () => {
    const created = await call("create_request", {
      collection: "payment",
      folder: "nested",
      name: "Agent Made",
      protocol: "http",
    });
    expect(created.isError).toBe(false);
    expect(created.json).toMatchObject({ path: "payment/nested/Agent Made", shown: "background", draft: true });
    await expect(row("Agent Made")).toHaveAttribute("data-scratch", "new");
    await expect(tab("Agent Made")).toExist();
    expect(existsSync(join(await workspaceRoot(), AGENT_MADE_FILE))).toBe(false);
    const taken = await call("create_request", { collection: "payment", name: "Ping", protocol: "grpc" });
    expect(taken.isError).toBe(true);
    expect(taken.text).toContain('already holds "Ping"');
    await shoot("4-new-draft");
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
    // payment, nested, Deep Echo (edited) and Agent Made (drafted).
    await browser.waitUntil(async () => (await $$("[role=treeitem]").length) === 4, {
      timeoutMsg: "the held filter did not narrow the tree",
    });
    await shoot("5-held-filter");
    // The typed filter narrows the agent's rows further.
    await filter("Deep");
    await browser.waitUntil(async () => (await $$("[role=treeitem]").length) === 3, {
      timeoutMsg: "the text filter did not narrow the held rows",
    });
    await filter("");
    await $("#held-filter").click();
    await waitForTree(FIXTURE_ROW_COUNT + 1);
  });

  it("givenAFoldedCollection_whenAnAgentReveals_thenItUnfoldsAndSelectsTheRequest", async () => {
    await $("#fold-all").click();
    await browser.waitUntil(async () => (await $$("[role=treeitem]").length) === 1);
    // The folded collection still says an agent holds something inside it.
    await expect($("[role=treeitem] [data-agent-mark]")).toExist();
    await shoot("6-folded-roll-up");
    const revealed = await call("reveal", { collection: "payment", folder: "nested", request: "Deep Echo" });
    expect(revealed.isError).toBe(false);
    await expect(row("Deep Echo")).toHaveAttribute("aria-selected", "true");
  });

  it("givenAnAgentsEditedTab_whenItSendsIt_thenTheRunAnswersAndTheFileIsUntouched", async () => {
    const file = join(await workspaceRoot(), DEEP_ECHO_FILE);
    const before = readFileSync(file, "utf8");
    expect(before).not.toContain("edited by an agent");
    const sent = await call("send_tab", { tab: "Deep Echo", wait_seconds: 20 });
    expect(sent.text).toContain("runId");
    expect(readFileSync(file, "utf8")).toBe(before);
    await expect(row("Deep Echo")).toHaveAttribute("data-scratch", "edited");
    await expect(tab("Deep Echo").$("[data-testid=tab-agent]")).toHaveAttribute("aria-label", `Edited by ${AGENT}`);
    await expect($("[data-call='send_tab']")).toExist();
    await shoot("7-sent");
  });

  it("givenAnAgentsDraft_whenTheReaderSavesItToTheCollection_thenTheFileIsWrittenAndTheRowIsPlain", async () => {
    const file = join(await workspaceRoot(), AGENT_MADE_FILE);
    await rightClick("Agent Made");
    await shoot("8-draft-menu");
    await pickItem("Save to collection");
    await browser.waitUntil(() => existsSync(file), { timeoutMsg: "the draft was not written" });
    expect(readFileSync(file, "utf8")).toContain("name: Agent Made");
    await expect(row("Agent Made")).not.toHaveAttribute("data-scratch");
  });

  it("givenAnAgentsEdit_whenTheReaderDiscardsIt_thenTheTabShowsTheFileAgain", async () => {
    await rightClick("Deep Echo");
    await pickItem("Discard draft");
    // Asked first: nothing else holds the agent's text.
    await expect($("#ask-dialog")).toHaveText(expect.stringContaining("Discard the draft of Deep Echo?"));
    await $("#ask-submit").click();
    await expect(row("Deep Echo")).not.toHaveAttribute("data-scratch");
    const read = await call("read_tab", { tab: "Deep Echo" });
    expect((read.json as { text: string }).text).not.toContain("edited by an agent");
  });

  it("givenCollectionWritesTurnedOff_whenAnAgentAsksForTheCollection_thenItIsRefused", async () => {
    const status = await invoke<McpStatus>("mcp_status");
    await invoke<McpStatus>("save_mcp_settings", { settings: { ...status?.settings, writeCollection: false } });
    const refused = await call("create_request", {
      collection: "payment",
      name: "Straight In",
      protocol: "http",
      mode: "collection",
    });
    expect(refused.isError).toBe(true);
    expect(refused.text).toContain("keeps agents out of the collection");
    await invoke<McpStatus>("save_mcp_settings", { settings: { ...status?.settings, writeCollection: true } });
  });

  it("givenTheChip_whenClicked_thenTheAgentsSectionOpens", async () => {
    await $("#section-agents").click();
    await expect($("#section-agents")).toHaveAttribute("aria-expanded", "false");
    await $("#mcp-chip").click();
    await expect($("#section-agents")).toHaveAttribute("aria-expanded", "true");
    await expect($(`[data-agent='${AGENT}']`)).toBeDisplayed();
    // The window stays where it is: the document is no taller than the window, and no ancestor of
    // the section, the overflow-hidden ones included, was scrolled to bring it up.
    const moved = await browser.execute(() => {
      const page = document.documentElement;
      const scrolled: string[] = page.scrollHeight > page.clientHeight ? [`document ${page.scrollHeight}`] : [];
      for (let node = document.querySelector("#sidebar-agents"); node; node = node.parentElement) {
        if (node.scrollTop !== 0) scrolled.push(`${node.id || node.tagName} ${node.scrollTop}`);
      }
      return scrolled;
    });
    expect(moved).toEqual([]);
    await shoot("9-agents-section");
  });

  it("givenAnAgentsCalls_whenTheAgentsSectionShows_thenTheyFoldUnderEachRequestAndUnderTheAgent", async () => {
    const topic = $("[data-topic='Deep Echo']");
    await expect(topic).toHaveText(expect.stringMatching(/Deep Echo\s*\d+ calls/));
    const calls = await $$("[data-call]").length;
    await topic.$("[aria-expanded]").click();
    await expect(topic.$("[aria-expanded]")).toHaveAttribute("aria-expanded", "false");
    await browser.waitUntil(async () => (await $$("[data-call]").length) < calls);
    await shoot("9-agents-folded-request");
    await $(`[data-agent='${AGENT}']`).click();
    await expect($(`[data-agent='${AGENT}']`)).toHaveAttribute("aria-expanded", "false");
    await expect($("[data-topic]")).not.toBeExisting();
    await $(`[data-agent='${AGENT}']`).click();
    await expect($("[data-topic='Deep Echo']")).toExist();
  });

  it("givenTheServerTurnedOff_whenTheAgentsSectionShows_thenTheChipGoesAndTheSectionPointsToSettings", async () => {
    const status = await invoke<McpStatus>("mcp_status");
    await invoke<McpStatus>("save_mcp_settings", { settings: { ...status?.settings, enabled: false } });
    await expect($("#mcp-chip")).not.toExist();
    await expect($("#agents-open-settings")).toBeDisplayed();
    await $("#agents-open-settings").click();
    await expect($("#settings")).toHaveAttribute("data-tab", "mcp");
    await expect($("#mcp-open-tabs-background")).toExist();
    // A tab that opens in the background never brings the window forward.
    await expect($("#mcp-allow-focus")).toBeDisabled();
    await expect($("#mcp-write-collection")).toBeEnabled();
    await shoot("10-settings-window");
  });
});
