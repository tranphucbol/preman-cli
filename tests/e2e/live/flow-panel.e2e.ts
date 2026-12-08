import { mkdirSync, writeFileSync } from "node:fs";
import { createServer, type IncomingMessage, type Server, type ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";
import { join } from "node:path";

import { $, browser, expect } from "@wdio/globals";
import { closeAll, closeSettings, pick, waitForTree } from "../support.js";

// The Input | Output panel under a request card, with an answer as long as a refund service's:
// its tree stays inside the panel's box and scrolls there.
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const FIXTURE_ROW_COUNT = 7;
const FLOW_ID = "postman/flows/panel.flow";
const ORDER = "0rder001";
const OUTPUT = "0utput01";
const RUN_TIMEOUT_MS = 30_000;
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;

const REQUEST = `$kind: http-request
name: Get Order
url: "{{http_url}}/order"
method: GET
order: 50
`;

/**
 * An answer shaped as the user's: a status, a null return code, then forty fields, a fifth of
 * them null, at the depth the tree opens by itself.
 */
const ANSWER = {
  status: "OK",
  returnCode: null,
  returnMessage: null,
  ...Object.fromEntries(
    Array.from({ length: 40 }, (_, index) => [`field_${index}`, index % 5 === 0 ? null : `value-${index}`]),
  ),
};

type Json = Record<string, unknown>;

function route(request: IncomingMessage, response: ServerResponse): void {
  request.resume();
  request.on("end", () => {
    const text = JSON.stringify(ANSWER);
    response.writeHead(200, {
      "content-type": "application/json",
      "content-length": Buffer.byteLength(text),
      server: "refund-core",
    });
    response.end(text);
  });
}

function panelFlow(): string {
  const flow: Json = {
    version: 1,
    name: "Panel",
    flow: {
      nodes: {
        [ORDER]: {
          type: "task/http-request@2",
          pos: { x: 0, y: 0 },
          config: {
            element: { name: "Get Order", method: "GET", path: "postman/collections/orders/Get Order.request.yaml" },
            environment: "",
            parseBody: "auto",
            requestVariables: [],
            trackGlobalEnvironment: true,
            ignoreTestResults: false,
          },
          ui: { data: {}, namedInputsExpanded: false },
        },
        [OUTPUT]: {
          type: "ev/output@2",
          pos: { x: 420, y: 0 },
          config: { outputs: [{ id: "o0rdr001", key: "order", typeDef: { type: "any" } }] },
          ui: { data: {}, namedInputsExpanded: false },
        },
      },
      connections: {
        c0nn0001: { source: ORDER, sourcePort: "success", target: OUTPUT, targetPort: "outputs|o0rdr001" },
      },
      io: { o0rdr001: { type: "output", name: "order", typeDef: { type: "any" } } },
    },
  };
  return JSON.stringify(flow, null, "\t");
}

async function shoot(name: string): Promise<void> {
  if (!SCREENSHOT_DIR) return;
  mkdirSync(SCREENSHOT_DIR, { recursive: true });
  await browser.saveScreenshot(join(SCREENSHOT_DIR, `${name}.png`));
}

async function pressHeader(id: string): Promise<void> {
  const at = await browser.execute((node) => {
    const rect = document.querySelector(`[data-node="${node}"]`)!.getBoundingClientRect();
    return { x: Math.round(rect.left + rect.width / 2), y: Math.round(rect.top + 4) };
  }, id);
  await browser.action("pointer").move(at).pause(100).down().up().perform();
}

describe("the Input | Output panel under a card, with a long answer", () => {
  let server: Server;

  before(async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    server = createServer(route);
    await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
    const origin = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
    const postman = join(WORKSPACE, "postman");
    mkdirSync(join(postman, "collections", "orders"), { recursive: true });
    writeFileSync(join(postman, "collections", "orders", "Get Order.request.yaml"), REQUEST);
    mkdirSync(join(postman, "environments"), { recursive: true });
    writeFileSync(
      join(postman, "environments", "QC.environment.yaml"),
      `name: QC\nvalues:\n  - key: http_url\n    value: '${origin}'\n`,
    );
    mkdirSync(join(postman, "flows"), { recursive: true });
    writeFileSync(join(WORKSPACE, FLOW_ID), panelFlow());
    await $(`[data-flow="${FLOW_ID}"]`).waitForExist({ timeoutMsg: "the panel flow never reached the Flows section" });
  });

  after(async () => {
    await closeAll();
    await new Promise<void>((done) => server.close(() => done()));
  });

  it("givenALongAnswerAndTheDrawerOpen_whenItsOutputIsShown_thenTheTreeScrollsInsideThePanelAboveTheToolbar", async () => {
    await $(`[data-flow="${FLOW_ID}"]`).click();
    await pick("#environment-select", "QC");
    await $("#flow-run").click();
    await browser.waitUntil(async () => (await $("#flow-stop").getText()).startsWith("Completed"), {
      timeout: RUN_TIMEOUT_MS,
      timeoutMsg: "the run never completed",
    });
    await expect($("#flow-drawer")).toBeDisplayed();
    await pressHeader(ORDER);
    await expect($("#flow-io-panel")).toBeExisting();
    await $("#flow-io-output").click();
    await browser.waitUntil(async () => (await measure()).loaded, { timeoutMsg: "the answer's tree never filled in" });
    const shown = await measure();
    expectContained(shown);
    expect(shown.scrollHeight).toBeGreaterThan(shown.clientHeight);
    await shoot("flow-panel-drawer");
    // Scrolled to its end, the last field shows inside the panel, and still nothing below it.
    await browser.execute(() => {
      const scroll = document.querySelector<HTMLElement>("#flow-io-panel [data-io-scroll]")!;
      scroll.scrollTop = scroll.scrollHeight;
    });
    const scrolled = await measure();
    expectContained(scrolled);
    expect(scrolled.lastField).not.toBeNull();
    expect(scrolled.lastField!.top).toBeGreaterThanOrEqual(scrolled.scroll.top);
    expect(scrolled.lastField!.bottom).toBeLessThanOrEqual(scrolled.scroll.bottom + 1);
    await shoot("flow-panel-scrolled");
  });

  it("givenTheDrawerClosed_whenThePanelIsShown_thenItTakesTheRoomTheDrawerLeft", async () => {
    const before = await measure();
    await $("#flow-drawer-close").click();
    await expect($("#flow-drawer")).not.toBeExisting();
    await browser.waitUntil(async () => (await measure()).clientHeight > before.clientHeight, {
      timeoutMsg: "the panel never grew into the room the drawer left",
    });
    expectContained(await measure());
    await shoot("flow-panel-no-drawer");
  });
});

type Box = { top: number; bottom: number; left: number; right: number };

/** The panel, its scrolling value and what floats over the canvas, in screen pixels. */
async function measure() {
  return browser.execute(() => {
    const box = (element: Element | null) => {
      if (!element) return null;
      const rect = element.getBoundingClientRect();
      return { top: rect.top, bottom: rect.bottom, left: rect.left, right: rect.right };
    };
    const panel = document.querySelector("#flow-io-panel")!;
    const scroll = panel.querySelector<HTMLElement>("[data-io-scroll]")!;
    const rows = [...panel.querySelectorAll("[data-io-value] *")];
    const last = rows.filter((row) => row.textContent?.startsWith("field_39")).at(-1) ?? null;
    const below = box(panel)!;
    const under = document.elementFromPoint((below.left + below.right) / 2, below.bottom + 4);
    return {
      panel: box(panel)!,
      scroll: box(scroll)!,
      scrollHeight: scroll.scrollHeight,
      clientHeight: scroll.clientHeight,
      toolbar: box(document.querySelector("#flow-toolbar")),
      drawer: box(document.querySelector("#flow-drawer")),
      loaded: panel.textContent?.includes("field_39") ?? false,
      lastField: box(last),
      underIsPanel: under?.closest("#flow-io-panel") != null,
    };
  });
}

/**
 * The value scrolls inside the panel's box, and the box ends above the toolbar and the drawer:
 * nothing of the tree lies under what floats over the canvas.
 */
function expectContained(shown: Awaited<ReturnType<typeof measure>>): void {
  const inside = (inner: Box, outer: Box) => inner.top >= outer.top - 1 && inner.bottom <= outer.bottom + 1;
  expect(inside(shown.scroll, shown.panel)).toBe(true);
  expect(shown.underIsPanel).toBe(false);
  if (shown.toolbar) expect(shown.panel.bottom).toBeLessThanOrEqual(shown.toolbar.top + 1);
  if (shown.drawer) expect(shown.panel.bottom).toBeLessThanOrEqual(shown.drawer.top + 1);
}
