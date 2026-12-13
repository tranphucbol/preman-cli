import { cpSync, mkdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { $, $$, browser, expect } from "@wdio/globals";

import { closeAll, closeSettings, invoke, pick, waitForTree } from "../support.js";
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

  it("givenAListeningMock_whenStopped_thenItsPortRefuses", async () => {
    await $("#sidebar-mock-row").click();
    const url = await address();
    await $("#mock-stop").click();
    await expect($("#mock-state")).toHaveText("Stopped");
    await expect($("#sidebar-mock-row")).toHaveAttribute("data-mock-state", "Stopped");
    expect(await refused(`${url}/login`)).toBe(true);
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
