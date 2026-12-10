import { cpSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createServer, type IncomingMessage, type Server, type ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { $, $$, browser, expect } from "@wdio/globals";
import { closeAll, closeSettings, pick, waitForTree } from "../support.js";

// A Request block added to a new flow, its request picked from the card: the way a user starts
// a flow of their own. The live workspace is a copy of tests/fixtures/ws, so the picker lists its
// gRPC requests; the spec adds the HTTP fixture's admin collection and its QC environment, pointed
// at a server of its own, so the picked Login runs.
const HERE = dirname(fileURLToPath(import.meta.url));
const HTTP_FIXTURE = resolve(HERE, "..", "..", "fixtures", "http-ws", "postman");
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;
const FIXTURE_ROW_COUNT = 7;
const FLOW_NAME = "Pick one";
const REQUEST_KIND = "task/http-request@2";
const PICKER = "#flow-field-element";
const PICKER_LIST = `${PICKER}-list`;
const EMPTY_HTTP_URL = "key: http_url\n    value: ''";
const TOKEN = "jwt-123";
const RUN_TIMEOUT_MS = 30_000;
/** How often the press checks that the element has stopped moving. */
const SETTLE_MS = 150;
/** The gap between a double-click's two presses, well inside any system's double-click time. */
const DOUBLE_CLICK_GAP_MS = 50;
const ECHO = "Echo";

function reply(response: ServerResponse, status: number, body: unknown): void {
  const text = JSON.stringify(body);
  response.writeHead(status, {
    "content-type": "application/json",
    "content-length": Buffer.byteLength(text),
    "set-cookie": "sid=session-abc; Path=/",
  });
  response.end(text);
}

function route(request: IncomingMessage, response: ServerResponse): void {
  request.resume();
  request.on("end", () => {
    const url = new URL(request.url ?? "/", "http://localhost");
    if (url.pathname === "/login") {
      reply(response, 200, { reason_code: "SUCCESSFUL", data: { token: TOKEN } });
    } else {
      reply(response, 404, { return_code: "NOT_FOUND" });
    }
  });
}

/** Where an element's centre is on screen, rounded to whole pixels. */
async function centre(selector: string): Promise<{ x: number; y: number }> {
  return browser.execute((target: string) => {
    const rect = document.querySelector(target)!.getBoundingClientRect();
    return { x: Math.round(rect.left + rect.width / 2), y: Math.round(rect.top + rect.height / 2) };
  }, selector);
}

/**
 * A real press at an element's centre once it has stopped moving: the canvas acts on pointer
 * events, not clicks, and a new block opens the side panel, which narrows and refits the canvas.
 * The canvas says the width it laid out for; past that, the element must hold still between two
 * looks.
 */
async function press(selector: string): Promise<void> {
  await browser.waitUntil(
    () =>
      browser.execute(() => {
        const canvas = document.querySelector<HTMLElement>("#flow-canvas");
        return !!canvas && Math.abs(Number(canvas.dataset.width) - canvas.clientWidth) < 1;
      }),
    { timeoutMsg: "the canvas never caught up with its width" },
  );
  // waitUntil looks at once, so the first look only records where the element is.
  let last: { x: number; y: number } | undefined;
  await browser.waitUntil(
    async () => {
      const now = await centre(selector);
      const still = last !== undefined && now.x === last.x && now.y === last.y;
      last = now;
      return still;
    },
    { interval: SETTLE_MS, timeoutMsg: `${selector} never stopped moving` },
  );
  await browser.action("pointer").move(last!).down().up().perform();
}

async function shoot(name: string): Promise<void> {
  if (!SCREENSHOT_DIR) return;
  mkdirSync(SCREENSHOT_DIR, { recursive: true });
  await browser.saveScreenshot(join(SCREENSHOT_DIR, `${name}.png`));
}

async function optionTexts(): Promise<string[]> {
  return browser.execute(
    (list: string) => [...document.querySelectorAll<HTMLElement>(`${list} [role=option]`)].map((row) => row.innerText),
    PICKER_LIST,
  );
}

describe("a request picked on a new flow's card", () => {
  let server: Server;

  before(async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    server = createServer(route);
    await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
    const origin = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
    const postman = join(WORKSPACE, "postman");
    cpSync(join(HTTP_FIXTURE, "collections", "admin"), join(postman, "collections", "admin"), { recursive: true });
    const environment = readFileSync(join(HTTP_FIXTURE, "environments", "QC.environment.yaml"), "utf8");
    if (!environment.includes(EMPTY_HTTP_URL)) throw new Error("the QC fixture no longer has an empty http_url");
    writeFileSync(
      join(postman, "environments", "QC.environment.yaml"),
      environment.replace(EMPTY_HTTP_URL, `key: http_url\n    value: '${origin}'`),
    );
    await $('[role=treeitem][data-node-id="postman/collections/admin"]').waitForExist({
      timeoutMsg: "the copied collection never reached the tree",
    });
  });

  after(async () => {
    await closeAll();
    await new Promise<void>((done) => server.close(() => done()));
  });

  it("givenARequestBlockOnANewFlow_whenItsEmptyBoxIsPressed_thenThePickerOpensFilteredAndOnScreen", async () => {
    await $("#sidebar-new-flow").click();
    await $("#ask-name").setValue(FLOW_NAME);
    await $("#ask-submit").click();
    await expect($("#flow-name")).toHaveText(FLOW_NAME);
    await expect($(`[data-flow*="${FLOW_NAME}"]`)).toBeExisting();

    await $("#flow-add-block").click();
    await $(`#flow-blocks [data-kind="${REQUEST_KIND}"]`).click();
    await expect($$("#flow-canvas [data-node]")).toBeElementsArrayOfSize(1);
    // The engine's words name the node by id; the page says what to do, by the node's title.
    await expect($("#flow-compile")).toHaveText("1 problem");
    await expect($("#flow-inspector [data-problem-line]")).toHaveText("Pick a request to run");
    await expect($("#flow-editor")).not.toHaveText(expect.stringContaining('required field "element"'));

    await press("[data-pick-request]");
    await expect($(PICKER_LIST)).toBeDisplayed();
    expect(await browser.execute((list: string) => document.activeElement?.closest(list) !== null, PICKER_LIST)).toBe(
      true,
    );

    const rows = await optionTexts();
    expect(rows.some((row) => row.startsWith("Login") && row.includes("POST") && row.includes("admin"))).toBe(true);
    expect(rows.some((row) => row.startsWith("Echo") && row.includes("gRPC"))).toBe(true);
    const fits = await browser.execute((list: string) => {
      const rect = document.querySelector(list)!.getBoundingClientRect();
      return rect.left >= 0 && rect.right <= window.innerWidth && rect.bottom <= window.innerHeight;
    }, PICKER_LIST);
    expect(fits).toBe(true);

    // Words in any order, over the name and the verb and place beside it.
    await browser.keys("post login");
    await browser.waitUntil(async () => (await optionTexts()).length === 1, {
      timeoutMsg: "the filter never narrowed the list to Login",
    });
    expect((await optionTexts())[0]).toMatch(/^Login/);
  });

  it("givenTheFilteredPicker_whenLoginIsPicked_thenTheCardNamesItTheProblemClearsAndTheFlowRuns", async () => {
    await browser.keys("Enter");
    await expect($(PICKER_LIST)).not.toBeExisting();
    const box = $("#flow-canvas [data-open-request]");
    await expect(box).toHaveText(expect.stringContaining("POST"));
    await expect(box).toHaveText(expect.stringContaining("Login"));
    await expect($("#flow-compile")).not.toHaveText(expect.stringContaining("problem"));
    await expect($("[data-pick-request]")).not.toBeExisting();
    const file = await $(`[data-flow*="${FLOW_NAME}"]`).getAttribute("data-flow");
    const saved = readFileSync(join(WORKSPACE, file ?? ""), "utf8");
    expect(saved).toContain('"path": "postman/collections/admin/Login.request.yaml"');

    await pick("#environment-select", "QC");
    await $("#flow-run").click();
    await browser.waitUntil(async () => (await $("#flow-stop").getText()).startsWith("Completed"), {
      timeout: RUN_TIMEOUT_MS,
      timeoutMsg: "the picked request never ran",
    });
  });

  it("givenTheSidePanelPicker_whenAGrpcRequestIsPicked_thenTheCardSaysGrpcAndTheFlowStillCompiles", async () => {
    await $(PICKER).click();
    await expect($(PICKER_LIST)).toBeDisplayed();
    // Echo, and Deep Echo in the nested folder; the highlight is on the first.
    await browser.keys("echo grpc");
    await browser.waitUntil(async () => (await optionTexts()).length === 2, {
      timeoutMsg: "the filter never narrowed the list to the two gRPC echoes",
    });
    expect((await optionTexts())[0]).toMatch(/^Echo/);
    await browser.keys("Enter");
    const box = $("#flow-canvas [data-open-request]");
    await expect(box).toHaveText(expect.stringContaining("gRPC"));
    await expect(box).toHaveText(expect.stringContaining("Echo"));
    await expect($("#flow-compile")).not.toHaveText(expect.stringContaining("problem"));
  });

  it("givenAPickedRequest_whenItsBoxIsPressedOnce_thenOnlyTheCardIsSelectedAndADoubleClickOpensIt", async () => {
    const box = "#flow-canvas [data-open-request]";
    await press(box);
    await expect($("#flow-canvas [data-node]")).toHaveAttribute("data-selected", "true");
    // A tab opening is asynchronous, so a single press is given the time one would take.
    await browser.pause(SETTLE_MS);
    await expect($(`[role=tab][title="${ECHO}"]`)).not.toBeExisting();
    await shoot("flow-pick-pressed");

    // The embedded WebDriver's pointer is synthetic and raises no `dblclick`: its two presses are
    // two single presses, which must not open it either, and the spec raises the `dblclick`.
    const at = await centre(box);
    await browser.action("pointer").move(at).down().up().pause(DOUBLE_CLICK_GAP_MS).down().up().perform();
    await browser.pause(SETTLE_MS);
    await expect($(`[role=tab][title="${ECHO}"]`)).not.toBeExisting();
    await browser.execute((query) => {
      document.querySelector(query)!.dispatchEvent(new MouseEvent("dblclick", { bubbles: true, cancelable: true }));
    }, box);
    await expect($(`[role=tab][aria-selected=true][title="${ECHO}"]`)).toBeDisplayed();
    await shoot("flow-pick-double-clicked");
  });
});
