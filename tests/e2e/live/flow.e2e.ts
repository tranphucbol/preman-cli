import { cpSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createServer, type IncomingMessage, type Server, type ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { $, $$, browser, expect } from "@wdio/globals";
import { closeAll, closeSettings, pick, waitForTree } from "../support.js";

// `login-profile.flow` run by the real engine against a server of the spec's own. The live
// workspace is a copy of tests/fixtures/ws, which has no flows: the spec copies the HTTP
// fixture's flow, its requests and its environment in, and the watcher brings them to the page.
// The admin scenario is pointed at the server, so it passes; the guest scenario keeps the
// fixture's port 9, where nothing listens, so its Login fails to connect.
const HERE = dirname(fileURLToPath(import.meta.url));
const HTTP_FIXTURE = resolve(HERE, "..", "..", "fixtures", "http-ws", "postman");
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const FIXTURE_ROW_COUNT = 7;
const FLOW_ID = "postman/flows/login-profile.flow";
const FLOW_FILE = join(WORKSPACE, FLOW_ID);
const UNREACHABLE = "http://127.0.0.1:9";
const ADMIN_URL = '"value": "http://127.0.0.1:9"';
const TOKEN = "jwt-123";
/** Pads the profile past the 512 bytes a flow event carries, so its last key is only in the whole. */
const ABOUT = "Keeps the payment core running. ".repeat(24);
const SIGNATURE = "sig-0123456789abcdef";
/** What a body handle looks like; a value never does. */
const BODY_HANDLE = /"?body-\d+"?/;
const NODES = 5;
const RUN_TIMEOUT_MS = 30_000;
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;

function reply(response: ServerResponse, status: number, body: unknown, cookie = false): void {
  const text = JSON.stringify(body);
  response.writeHead(status, {
    "content-type": "application/json",
    "content-length": Buffer.byteLength(text),
    ...(cookie ? { "set-cookie": "sid=session-abc; Path=/" } : {}),
  });
  response.end(text);
}

/** The two routes the flow calls, as the CLI's flow cases serve them. */
function route(request: IncomingMessage, response: ServerResponse): void {
  request.resume();
  request.on("end", () => {
    const url = new URL(request.url ?? "/", "http://localhost");
    if (url.pathname === "/login") {
      reply(response, 200, { reason_code: "SUCCESSFUL", data: { token: TOKEN } }, true);
    } else if (url.pathname === "/profile" && request.headers.authorization === `Bearer ${TOKEN}`) {
      reply(response, 200, {
        return_code: "OK",
        query: Object.fromEntries(url.searchParams),
        about: ABOUT,
        signature: SIGNATURE,
      });
    } else if (url.pathname === "/profile") {
      reply(response, 401, { return_code: "UNAUTHENTICATED" });
    } else {
      reply(response, 404, { return_code: "NOT_FOUND" });
    }
  });
}

async function shoot(name: string): Promise<void> {
  if (!SCREENSHOT_DIR) return;
  mkdirSync(SCREENSHOT_DIR, { recursive: true });
  await browser.saveScreenshot(join(SCREENSHOT_DIR, `${name}.png`));
}

/** Pick a scenario in the Run options and close them again. */
async function runAs(scenario: string): Promise<void> {
  await $("#flow-run-options").click();
  await pick("#flow-scenario", scenario);
  await $("#flow-run-options").click();
  await expect($("#flow-run-panel")).not.toBeExisting();
  await $("#flow-run").click();
}

async function nodeStates(): Promise<string[]> {
  return browser.execute(() =>
    [...document.querySelectorAll<HTMLElement>("#flow-canvas [data-node]")].map((node) => node.dataset.state ?? ""),
  );
}

describe("a flow run by the real engine", () => {
  let server: Server;

  before(async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    server = createServer(route);
    await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
    const origin = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
    const postman = join(WORKSPACE, "postman");
    cpSync(join(HTTP_FIXTURE, "collections", "admin"), join(postman, "collections", "admin"), { recursive: true });
    cpSync(
      join(HTTP_FIXTURE, "environments", "QC.environment.yaml"),
      join(postman, "environments", "QC.environment.yaml"),
    );
    mkdirSync(join(postman, "flows"), { recursive: true });
    const flow = readFileSync(join(HTTP_FIXTURE, "flows", "login-profile.flow"), "utf8");
    // The first match is the admin scenario's; guest keeps the unreachable port.
    writeFileSync(FLOW_FILE, flow.replace(ADMIN_URL, `"value": "${origin}"`));
    await $(`[data-flow="${FLOW_ID}"]`).waitForExist({ timeoutMsg: "the copied flow never reached the Flows section" });
  });

  after(async () => {
    await closeAll();
    await new Promise<void>((done) => server.close(() => done()));
  });

  it("givenTheAdminScenario_whenRun_thenEveryNodeEndsOkAndTheStopSentenceSaysCompleted", async () => {
    expect(readFileSync(FLOW_FILE, "utf8")).toContain(UNREACHABLE);
    await $(`[data-flow="${FLOW_ID}"]`).click();
    await expect($$("#flow-canvas [data-node]")).toBeElementsArrayOfSize(NODES);
    await pick("#environment-select", "QC");
    await runAs("sc0admin");
    await expect($("#flow-drawer")).toBeDisplayed();
    await browser.waitUntil(async () => (await $("#flow-stop").getText()).startsWith("Completed"), {
      timeout: RUN_TIMEOUT_MS,
      timeoutMsg: "the admin run never completed",
    });
    expect(await nodeStates()).toEqual(Array(NODES).fill("done"));
    await expect($$("#flow-log [data-seq]")).toBeElementsArrayOfSize(NODES);
    await shoot("flow-live-passed");

    const at = await browser.execute(() => {
      const rect = document.querySelector('[data-node="pr0f1le1"]')!.getBoundingClientRect();
      return { x: Math.round(rect.left + rect.width / 2), y: Math.round(rect.top + 4) };
    });
    await browser.action("pointer").move(at).down().up().perform();
    await expect($("#flow-io-panel")).toBeExisting();
    await $("#flow-io-output").click();
    const panel = () => browser.execute(() => document.querySelector("#flow-io-panel")?.textContent ?? "");
    await browser.waitUntil(async () => (await panel()).includes(SIGNATURE), {
      timeoutMsg: "the Output panel never showed the whole profile",
    });
    expect(await panel()).toContain("signature");
    expect(await panel()).not.toMatch(BODY_HANDLE);
    await browser.keys("Escape");
  });

  it("givenTheGuestScenario_whenRun_thenLoginFailsAndTheStopSentenceNamesIt", async () => {
    await runAs("sc0guest");
    await browser.waitUntil(async () => (await $("#flow-stop").getText()).startsWith("Login failed"), {
      timeout: RUN_TIMEOUT_MS,
      timeoutMsg: "the guest run never failed at Login",
    });
    await expect($('[data-node="l0gin001"]')).toHaveAttribute("data-state", "failed");
    // The card carries the red and the way to fix it; the sentence is read, so it stays ink.
    await expect($("#flow-stop")).not.toHaveElementClass("text-danger");
    await expect($('[data-node="l0gin001"] [data-error-open]')).toHaveText("Open request");
    // The run ended at Login, so the canvas pans it clear of the drawer and the canvas's edges.
    await browser.waitUntil(
      () =>
        browser.execute(() => {
          const card = document.querySelector('[data-node="l0gin001"]')!.getBoundingClientRect();
          const canvas = document.querySelector("#flow-canvas")!.getBoundingClientRect();
          return card.left >= canvas.left && card.top >= canvas.top;
        }),
      { timeoutMsg: "the failed card was never panned into view" },
    );
    // A card the browser scrolled into sight moves the view, never the canvas box: a scrolled
    // box would draw the cards away from where presses land.
    const scrolled = await browser.execute(() => {
      const canvas = document.querySelector<HTMLElement>("#flow-canvas")!;
      return canvas.scrollLeft + canvas.scrollTop;
    });
    expect(scrolled).toBe(0);
    await shoot("flow-live-failed");
    const at = await browser.execute(() => {
      const rect = document.querySelector('[data-node="l0gin001"]')!.getBoundingClientRect();
      return { x: Math.round(rect.left + rect.width / 2), y: Math.round(rect.top + 4) };
    });
    await browser.action("pointer").move(at).down().up().perform();
    await expect($("#flow-inspector-title")).toHaveText("Login");
    await expect($("#flow-tab-last-run")).toHaveAttribute("aria-selected", "true");
    await expect($("#flow-inspector [data-firing]")).toHaveText(expect.stringContaining("ECONNREFUSED"));
    // The side panel narrows the canvas; the page hears of it a frame later.
    await browser.waitUntil(() =>
      browser.execute(() => {
        const canvas = document.querySelector<HTMLElement>("#flow-canvas");
        return !!canvas && Math.abs(Number(canvas.dataset.width) - canvas.clientWidth) < 1;
      }),
    );
    await shoot("flow-live-failed-inspector");
  });

  it("givenTwoRuns_whenThePickerIsOpened_thenBothAreThereNewestFirst", async () => {
    await $("#flow-run-picker").click();
    await expect($("#flow-run-picker-list")).toBeDisplayed();
    const labels = await browser.execute(() =>
      [...document.querySelectorAll<HTMLElement>("#flow-run-picker-list [role=option]")].map(
        (option) => option.textContent ?? "",
      ),
    );
    expect(labels.length).toBeGreaterThanOrEqual(2);
    expect(labels[0]).toContain("failed");
    expect(labels.some((label) => label.includes("passed"))).toBe(true);
    await browser.keys("Escape");
  });

  it("givenARunOfAnEarlierVersion_whenABlockIsAdded_thenTheDrawerSaysSoAndNoBannerDoes", async () => {
    const editor = () => browser.execute(() => document.querySelector("#flow-editor")?.textContent ?? "");
    await $("#flow-add-block").click();
    await $('#flow-blocks [data-kind="preman/delay@1"]').click();
    await browser.waitUntil(() => readFileSync(FLOW_FILE, "utf8").includes("preman/delay@1"), {
      timeoutMsg: "the Delay block never reached the file",
    });
    // The new block opens the side panel, which leaves the drawer narrow: there the tag folds
    // into the shown run's name in the picker. Closing the panel gives it room beside the picker.
    await expect($("#flow-run-earlier")).not.toBeExisting();
    await expect($("#flow-run-picker")).toHaveText(expect.stringContaining("earlier version"));
    await $("#flow-rail-inspector").click();
    await expect($("#flow-run-earlier")).toBeDisplayed();
    await expect($("#flow-run-earlier")).toHaveText("Earlier version");
    await expect($("#flow-run-earlier")).toHaveAttribute("title", expect.stringContaining("earlier version"));
    expect(await editor()).not.toContain("This run ran an earlier version");
    await shoot("flow-run-earlier");
    await $("#flow-drawer-close").click();
    await expect($("#flow-run-earlier")).not.toBeExisting();
    expect(await editor()).not.toContain("earlier version");
    await $("#flow-undo").click();
    await browser.waitUntil(() => !readFileSync(FLOW_FILE, "utf8").includes("preman/delay@1"), {
      timeoutMsg: "undo never took the Delay block out of the file",
    });
  });
});
