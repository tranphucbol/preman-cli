import { cpSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { $, $$, browser, expect } from "@wdio/globals";

import { closeAll, closeSettings, invoke, open, pick, waitForTree } from "../support.js";
import { workspaceCopy } from "../wdio.live.conf.js";

// The mock server on the real engine (record 122): the spec copies the HTTP fixture's admin
// collection, saves examples beside Login, Side Login and Callback Login, starts the listener in
// the engine host and calls it from node, as a test or a webhook sender would.
const HERE = dirname(fileURLToPath(import.meta.url));
const HTTP_FIXTURE = resolve(HERE, "..", "..", "fixtures", "http-ws", "postman");
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const FIXTURE_ROW_COUNT = 7;
const ADMIN = join(WORKSPACE, "postman", "collections", "admin");
const CALL_SELECTOR = "#mock-calls [role=option]";
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;
const SETTLE_MS = 400;
const STOP_TIMEOUT_MS = 15_000;
const ROOMY_WINDOW = { width: 1400, height: 860 };

function example(request: string, name: string, body: string): void {
  const folder = join(ADMIN, ".resources", `${request}.resources`, "examples");
  mkdirSync(folder, { recursive: true });
  writeFileSync(join(folder, `${name}.example.yaml`), body);
}

const SIGNED_IN = `$kind: http-example
name: Signed in
request:
  method: POST
  url: "{{http_url}}/login"
response:
  statusCode: 200
  headers:
    content-type: application/json
  body:
    type: json
    content: '{"token":"t-1"}'
order: 1000
`;

const WRONG_PASSWORD = `$kind: http-example
name: Wrong password
request:
  method: POST
  url: "{{http_url}}/login"
response:
  statusCode: 401
  body:
    type: json
    content: '{"error":"wrong password"}'
order: 2000
`;

// A request no example answers yet: the spec saves its first example from a captured call.
const PAYMENT_HOOK_ID = "postman/collections/admin/Payment Hook.request.yaml";
const PAYMENT_HOOK_EXAMPLES = join(ADMIN, ".resources", "Payment Hook.resources", "examples");

function paymentHook(url: string): string {
  return `$kind: http-request
name: Payment Hook
url: "${url}/hooks/payment"
method: POST
body:
  type: json
  content: '{"event":"payment.succeeded"}'
auth:
  type: noauth
order: 9000
`;
}

// Out of the default (47825) and below the OS's ephemeral range, as agents.e2e.ts picks one.
const MCP_PORT_FLOOR = 20_000;
const MCP_PORT_SPAN = 10_000;
const MCP_HEADERS = { "Content-Type": "application/json", Accept: "application/json, text/event-stream" };
const AGENT = "e2e-mock-agent";

interface McpStatus {
  settings: Record<string, unknown>;
  token: string;
}

/** Each tool call the spec made and what it answered, written out as the run's log. */
const mcpLog: { tool: string; arguments: Record<string, unknown>; answer: unknown }[] = [];

function log(name: string, text: string): void {
  if (!SCREENSHOT_DIR) return;
  mkdirSync(SCREENSHOT_DIR, { recursive: true });
  writeFileSync(join(SCREENSHOT_DIR, name), text);
}

async function callRow(text: string): Promise<WebdriverIO.Element> {
  for (const each of await $$(CALL_SELECTOR)) {
    if ((await each.getText()).includes(text)) return each;
  }
  throw new Error(`no call showing ${text}`);
}

function profile(name: string): string {
  return `$kind: http-example
name: ${name}
request:
  method: GET
  url: "{{http_url}}/profile"
response:
  statusCode: 200
  body:
    type: json
    content: '{"name":"${name}"}'
`;
}

async function address(): Promise<string> {
  const text = await $("#mock-address").getText();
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

async function theme(id: string): Promise<void> {
  await $("#open-settings").click();
  await pick("#settings-theme", id);
  await closeSettings();
}

describe("the mock server", () => {
  let original: { width: number; height: number };

  before(async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    original = await browser.getWindowSize();
    await browser.setWindowSize(ROOMY_WINDOW.width, ROOMY_WINDOW.height);
    const postman = join(WORKSPACE, "postman");
    cpSync(join(HTTP_FIXTURE, "collections", "admin"), ADMIN, { recursive: true });
    cpSync(
      join(HTTP_FIXTURE, "environments", "QC.environment.yaml"),
      join(postman, "environments", "QC.environment.yaml"),
    );
    example("Login", "Signed in", SIGNED_IN);
    example("Login", "Wrong password", WRONG_PASSWORD);
    example("Side Login", "Side", profile("Side"));
    example("Callback Login", "Callback", profile("Callback"));
    writeFileSync(join(ADMIN, "Payment Hook.request.yaml"), paymentHook("{{http_url}}"));
    await browser.waitUntil(async () => (await $$("[role=treeitem]").length) > FIXTURE_ROW_COUNT, {
      timeoutMsg: "the copied collection never reached the tree",
    });
  });

  after(async () => {
    await closeAll();
    await browser.setWindowSize(original.width, original.height);
  });

  it("givenSavedExamples_whenStarted_thenItListensOnAPortTheSystemPicked", async () => {
    await expect($("#sidebar-mock-row")).toHaveAttribute("data-mock-state", "Stopped");
    await $("#sidebar-mock-row").click();
    await expect($("#mock-pane")).toBeDisplayed();
    await expect($("#mock-port")).toHaveValue("");
    await $("#mock-start").click();
    await expect($("#mock-state")).toHaveText("Listening");
    const url = await address();
    expect(url).toMatch(/^http:\/\/127\.0\.0\.1:\d+$/);
    await expect($("#sidebar-mock-row")).toHaveAttribute("data-mock-state", "Listening");
    await expect($("#sidebar-mock-row")).toHaveText(expect.stringContaining(url.slice("http://".length)));
    await expect($("#mock-no-calls")).toHaveText(expect.stringContaining(url));
  });

  it("givenAListeningMock_whenNodePostsLogin_thenTheSavedExampleAnswersAndTheCallIsListed", async () => {
    const url = await address();
    const answer = await fetch(`${url}/login?debug=1`, {
      method: "POST",
      headers: { "content-type": "application/json", "x-trace": "t-9" },
      body: JSON.stringify({ user: "ada", password: "secret" }),
    });
    expect(answer.status).toBe(200);
    expect(answer.headers.get("x-preman-mock")).toBe("example");
    expect(answer.headers.get("x-preman-mock-route")).toContain("Login.resources/examples/Signed%20in.example.yaml");
    expect(await answer.json()).toEqual({ token: "t-1" });

    const ambiguous = await fetch(`${url}/profile`);
    expect(ambiguous.status).toBe(500);
    expect(ambiguous.headers.get("x-preman-mock")).toBe("ambiguous");
    const missed = await fetch(`${url}/hooks/payment`, { method: "POST", body: "{}" });
    expect(missed.status).toBe(404);
    expect(missed.headers.get("x-preman-mock")).toBe("no-match");

    await browser.waitUntil(async () => (await $$(CALL_SELECTOR).length) === 3, {
      timeoutMsg: "the three calls never reached the pane",
    });
    await expect($("#mock-count")).toHaveText("3 calls");
    const login = await $$(CALL_SELECTOR)[2].getText();
    expect(login).toContain("/login?debug=1");
    expect(login).toContain("Login, Signed in");
    expect(await $$(CALL_SELECTOR)[1].getText()).toContain("Ambiguous");
    expect(await $$(CALL_SELECTOR)[0].getText()).toContain("No route");

    await $$(CALL_SELECTOR)[2].click();
    await expect($("#mock-call-target")).toHaveText("/login?debug=1");
    await expect($("#mock-exchange")).toHaveText(expect.stringContaining("x-trace"));
    await expect($("#mock-exchange")).toHaveText(expect.stringContaining('"user":"ada"'));
    await $("#mock-side-response").click();
    await expect($("#mock-exchange")).toHaveText(expect.stringContaining("t-1"));
    await $("#mock-side-request").click();
  });

  it("givenTheCallsPane_whenPictured_thenLightAndDarkAreSaved", async () => {
    await theme("catppuccin-light");
    await $("#sidebar-mock-row").click();
    await $$(CALL_SELECTOR)[2].click();
    await expect($("#mock-exchange")).toHaveText(expect.stringContaining("x-trace"));
    await shoot("mock-calls-light");
    await $("#mock-view-routes").click();
    await expect($("[data-conflict]")).toBeDisplayed();
    await shoot("mock-routes-light");
    await theme("catppuccin-dark");
    await $("#sidebar-mock-row").click();
    await $("#mock-view-calls").click();
    await $$(CALL_SELECTOR)[2].click();
    await expect($("#mock-exchange")).toHaveText(expect.stringContaining("x-trace"));
    await shoot("mock-calls-dark");
    await $("#mock-view-routes").click();
    await expect($("[data-conflict]")).toBeDisplayed();
    await shoot("mock-routes-dark");
    await $("#mock-view-calls").click();
  });

  it("givenTheRoutesView_whenShown_thenTheConflictAndTheJournalAreNamed", async () => {
    const url = await address();
    await $("#mock-view-routes").click();
    await expect($("#mock-routes")).toBeDisplayed();
    await expect($("#mock-count")).toHaveText("3 routes from 3 requests");
    await expect($("[data-conflict]")).toHaveText(
      expect.stringContaining("Side Login and Callback Login both answer GET /profile"),
    );
    expect(await $$("#mock-routes [data-route]").length).toBe(4);
    expect(await $$("[data-picked='Conflict']").length).toBe(2);
    await expect($("#mock-journal")).toHaveText(`Tests read calls from ${url}/__preman/calls.`);
    await $("#mock-view-calls").click();
  });

  it("givenACapturedCall_whenOpenedAsRequest_thenItsDraftSendsTheSameCall", async () => {
    const url = await address();
    await $$(CALL_SELECTOR)[2].click();
    await $("#mock-open-request").click();
    await expect($("#mock-pane")).not.toExist();
    await expect($("#request-send")).toBeDisplayed();
    await $("#request-send").click();
    await expect($("#response-pane[data-status='done']")).toBeDisplayed();
    const journal = await fetch(`${url}/__preman/calls?path=/login`);
    const { calls } = (await journal.json()) as { calls: { query: string; body: string }[] };
    if (calls.length !== 2) {
      throw new Error(`the draft's call never reached the mock: ${await $("#response-pane").getText()}`);
    }
    expect(calls[1].query).toBe("debug=1");
    expect(calls[1].body).toBe(calls[0].body);
  });

  it("givenANoRouteCall_whenSavedAsExample_thenTheExampleAnswersTheNextCall", async () => {
    await theme("catppuccin-light");
    await $("#sidebar-mock-row").click();
    const url = await address();
    await (await callRow("/hooks/payment")).click();
    await expect($("#mock-call-target")).toHaveText("/hooks/payment");
    await $("#mock-save-example").click();
    await expect($("#ask-dialog")).toBeDisplayed();
    await expect($("#example-name")).toHaveValue("POST hooks payment");
    await expect($("#example-status")).toHaveValue("200");
    await pick("#example-request", PAYMENT_HOOK_ID);
    await $("#example-name").setValue("Paid");
    await $("#example-status").setValue("201");
    await shoot("save-example-dialog-light");
    await $("#ask-submit").click();
    await expect($("#ask-dialog")).not.toExist();
    await expect($("#mock-saved")).toHaveText("Saved \u201cPaid\u201d to admin/Payment Hook.");
    await shoot("save-example-saved-light");

    const file = join(PAYMENT_HOOK_EXAMPLES, "Paid.example.yaml");
    const saved = readFileSync(file, "utf8");
    expect(saved).toContain("$kind: http-example\nname: Paid\n");
    expect(saved).toContain("statusCode: 201");

    await $("#mock-view-routes").click();
    await browser.waitUntil(async () => (await $$("#mock-routes [data-route]").length) === 5, {
      timeoutMsg: "the saved example never reached the routes",
    });
    await shoot("save-example-routes-light");
    await $("#mock-view-calls").click();

    const answer = await fetch(`${url}/hooks/payment`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ event: "payment.succeeded" }),
    });
    expect(answer.status).toBe(201);
    expect(answer.headers.get("x-preman-mock")).toBe("example");
    const route = answer.headers.get("x-preman-mock-route") ?? "";
    expect(route).toContain("Payment%20Hook.resources/examples/Paid.example.yaml");
    log(
      "save-example-run.log",
      [
        `# ${file.slice(WORKSPACE.length + 1)}`,
        saved,
        `# POST ${url}/hooks/payment`,
        `${answer.status} x-preman-mock: ${answer.headers.get("x-preman-mock")}`,
        `x-preman-mock-route: ${route}`,
        await answer.text(),
        "",
      ].join("\n"),
    );
  });

  it("givenATakenName_whenSavedAsExample_thenTheDialogRefusesItAndOffersAnother", async () => {
    await theme("catppuccin-dark");
    await $("#sidebar-mock-row").click();
    await (await callRow("No route")).click();
    await $("#mock-save-example").click();
    await pick("#example-request", PAYMENT_HOOK_ID);
    await $("#example-name").setValue("Paid");
    await $("#ask-submit").click();
    await expect($("#example-refusal")).toHaveText(expect.stringContaining('pick another name, such as "Paid 2"'));
    await expect($("#ask-dialog")).toBeDisplayed();
    await shoot("save-example-refused-dark");
    await $("#example-name").setValue("Paid 2");
    await $("#example-status").setValue("202");
    await $("#ask-submit").click();
    await expect($("#mock-saved")).toHaveText("Saved \u201cPaid 2\u201d to admin/Payment Hook.");
    await shoot("save-example-saved-dark");
    await $("#mock-view-routes").click();
    await browser.waitUntil(async () => (await $$("#mock-routes [data-route]").length) === 6, {
      timeoutMsg: "the second example never reached the routes",
    });
    await shoot("save-example-routes-dark");
    await $("#mock-view-calls").click();
    const url = await address();
    const named = await fetch(`${url}/hooks/payment`, {
      method: "POST",
      headers: { "x-mock-response-name": "Paid 2" },
    });
    expect(named.status).toBe(202);
  });

  it("givenASentRequest_whenItsResponseIsSavedAsExample_thenTheFileHoldsIt", async () => {
    const url = await address();
    writeFileSync(join(ADMIN, "Payment Hook.request.yaml"), paymentHook(url));
    await $("#mock-close").click();
    await open("Payment Hook");
    await browser.waitUntil(async () => (await $("#request-url").getValue()).includes(url), {
      timeoutMsg: "the request never read its new URL",
    });
    await $("#request-send").click();
    await expect($("#response-pane[data-status='done']")).toBeDisplayed();
    await $("#response-save-example").click();
    await expect($("#example-request")).toHaveText("admin/Payment Hook");
    await expect($("#example-status")).not.toExist();
    await expect($("#example-name")).toHaveValue("201 Payment Hook");
    await $("#example-name").setValue("Sent from the app");
    await shoot("response-save-example-dark");
    await $("#ask-submit").click();
    await expect($("#response-save-example")).toHaveText("Saved");
    const saved = readFileSync(join(PAYMENT_HOOK_EXAMPLES, "Sent from the app.example.yaml"), "utf8");
    expect(saved).toContain(`url: ${url}/hooks/payment`);
    expect(saved).toContain("statusCode: 201");
    expect(saved).toContain('content: \'{"event":"payment.succeeded"}\'');
  });

  it("givenAListeningMock_whenStopped_thenItsPortRefuses", async () => {
    await $("#sidebar-mock-row").click();
    const url = await address();
    await $("#mock-stop").click();
    await expect($("#mock-state")).toHaveText("Stopped");
    await expect($("#sidebar-mock-row")).toHaveAttribute("data-mock-state", "Stopped");
    expect(await refused(`${url}/login`)).toBe(true);
  });

  it("givenAnAgent_whenItStartsTheMockOverMcp_thenItListsReadsAndStopsIt", async () => {
    const before = await invoke<McpStatus>("mcp_status");
    const port = MCP_PORT_FLOOR + Math.floor(Math.random() * MCP_PORT_SPAN);
    const status = await invoke<McpStatus>("save_mcp_settings", {
      settings: { ...before?.settings, enabled: true, port, allowRun: true },
    });
    const endpoint = `http://127.0.0.1:${port}/mcp`;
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

    expect((await mcp("mock_status", { workspace })).state).toBe("stopped");
    const started = await mcp("start_mock", { workspace });
    expect(started.state).toBe("listening");
    await expect($("#mock-state")).toHaveText("Listening");
    const called = await fetch(`${started.url as string}/login`, {
      method: "POST",
      headers: { "content-type": "application/json", authorization: "Bearer s3cret" },
      body: JSON.stringify({ user: "agent" }),
    });
    expect(called.status).toBe(200);
    let calls: { id: number; path: string }[] = [];
    await browser.waitUntil(async () => {
      calls = ((await mcp("list_mock_calls", { workspace })).calls ?? []) as { id: number; path: string }[];
      return calls.length === 1;
    });
    expect(calls[0].path).toBe("/login");
    const read = await mcp("read_mock_call", { workspace, id: calls[0].id });
    expect(read.body).toBe('{"user":"agent"}');
    expect(JSON.stringify(read.headers)).not.toContain("s3cret");
    expect((await mcp("stop_mock", { workspace })).state).toBe("stopped");
    await expect($("#mock-state")).toHaveText("Stopped");
    expect(await refused(`${started.url as string}/login`)).toBe(true);
    log("mock-mcp.log.json", `${JSON.stringify(mcpLog, null, 2)}\n`);
  });

  it("givenAListeningMock_whenItsWorkspaceIsClosed_thenItStops", async () => {
    await $("#mock-start").click();
    await expect($("#mock-state")).toHaveText("Listening");
    const url = await address();
    await $("#mock-close").click();
    const other = workspaceCopy();
    await invoke("e2e_answer_dialog", { answer: [other] });
    await invoke("e2e_menu", { id: "open-workspace" });
    await waitForTree(FIXTURE_ROW_COUNT);
    expect(await refused(`${url}/login`)).toBe(false);
    await invoke("forget_workspace", { root: WORKSPACE });
    await browser.waitUntil(() => refused(`${url}/login`), {
      timeout: STOP_TIMEOUT_MS,
      timeoutMsg: "the mock kept listening after its workspace was closed",
    });
  });
});
