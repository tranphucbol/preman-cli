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
// The height the panel's value scrolls in, in world pixels, whatever room the canvas leaves.
const SCROLL_HEIGHT = 288;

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

  it("givenALongAnswerAndTheDrawerOpen_whenItsOutputIsShown_thenTheTreeScrollsInsideTheFullPanelUnderTheCard", async () => {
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

  it("givenTheDrawerClosed_whenThePanelIsShown_thenItKeepsItsSize", async () => {
    const before = await measure();
    await $("#flow-drawer-close").click();
    await expect($("#flow-drawer")).not.toBeExisting();
    const after = await measure();
    expectContained(after);
    expect(after.clientHeight).toBe(before.clientHeight);
    await shoot("flow-panel-no-drawer");
  });

  it("givenTheCardsPanel_whenTwoRowsAreSelected_thenTheirKeysAndValuesAreTheSelection", async () => {
    const selected = await selectRows("#flow-io-panel [data-io-value]");
    expect(selected.userSelect).toBe("text");
    // A request's output is its whole response: its status, then its status text.
    expect(selected.text).toContain("status");
    expect(selected.text).toContain("200");
    expect(selected.text).toContain("statusText");
    await shootSelection("flow-select-panel");
  });

  it("givenTheCardsPanel_whenADragStartsInItsTree_thenNeitherTheCanvasNorTheCardMoves", async () => {
    const before = await placement();
    const start = await browser.execute(() => {
      const value = document.querySelector("#flow-io-panel [data-json-scalar]")!.getBoundingClientRect();
      return { x: Math.round(value.left + 2), y: Math.round(value.top + value.height / 2) };
    });
    await browser
      .action("pointer")
      .move(start)
      .down()
      .move({ x: start.x - 160, y: start.y + 90, duration: 200 })
      .up()
      .perform();
    expect(await placement()).toEqual(before);
    await expect($("#flow-io-panel")).toBeExisting();
  });

  it("givenATreeRow_whenDoubleClicked_thenItsWholeValueIsSelected", async () => {
    const text = await browser.execute(() => {
      const scalar = [...document.querySelectorAll("#flow-io-panel [data-json-scalar]")].find(
        (span) => span.textContent === "value-1",
      )!;
      scalar.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
      return window.getSelection()?.toString() ?? "";
    });
    expect(text).toBe("value-1");
  });

  it("givenAnObjectsCountRow_whenClicked_thenItFoldsButNotWhileTextIsSelected", async () => {
    const root = "#flow-io-panel [data-io-value] [data-json-fold]";
    await selectRows("#flow-io-panel [data-io-value]");
    await $(root).click();
    await expect($(root)).toHaveAttribute("data-json-fold", "true");
    await browser.execute(() => window.getSelection()?.removeAllRanges());
    await $(root).click();
    await expect($(root)).toHaveAttribute("data-json-fold", "false");
    await $(root).click();
    await expect($(root)).toHaveAttribute("data-json-fold", "true");
  });

  it("givenLastRunInTheSidePanel_whenTwoRowsAreSelected_thenTheirKeysAndValuesAreTheSelection", async () => {
    if (!(await $("#flow-inspector").isExisting())) await pressHeader(ORDER);
    await $("#flow-tab-last-run").click();
    const tree = "#flow-inspector [data-packet-value]";
    await browser.waitUntil(async () => (await $(tree).getText()).includes("field_39"), {
      timeoutMsg: "Last run never showed the answer",
    });
    const selected = await selectRows(tree);
    expect(selected.userSelect).toBe("text");
    // Last run shows the whole response: its status, then its status text.
    expect(selected.text).toContain("200");
    expect(selected.text).toContain("statusText");
    await shootSelection("flow-select-last-run");
  });
});

/**
 * Selects from the first value row's key to the end of the second, the way a drag across them
 * does: carets found at screen points, then one selection between them. WebDriver's pointer is
 * synthetic here and starts no native selection, so the points stand in for the hand.
 */
async function selectRows(tree: string) {
  return browser.execute((selector) => {
    const root = document.querySelector(selector)!;
    const rows = [...root.querySelectorAll("[data-json-scalar]")].map((value) => value.closest("div")!);
    rows[0].scrollIntoView({ block: "nearest" });
    const first = rows[0].getBoundingClientRect();
    const second = rows[1].querySelector("[data-json-scalar]")!.getBoundingClientRect();
    const indent = parseFloat(getComputedStyle(rows[0]).paddingLeft);
    const start = document.caretRangeFromPoint(first.left + indent + 14, first.top + first.height / 2);
    const end = document.caretRangeFromPoint(second.right - 1, second.top + second.height / 2);
    const selection = window.getSelection()!;
    selection.removeAllRanges();
    if (start && end)
      selection.setBaseAndExtent(start.startContainer, start.startOffset, end.startContainer, end.startOffset);
    const style = getComputedStyle(rows[0]) as CSSStyleDeclaration & { webkitUserSelect?: string };
    return { text: selection.toString(), userSelect: style.userSelect || style.webkitUserSelect };
  }, tree);
}

/**
 * Shoots the window with the selection drawn in. The Linux driver snapshots WebKitGTK without
 * its selection highlighting, so the selection's own boxes are laid over it, in the fill the
 * page's `::selection` uses, for the shot only.
 */
async function shootSelection(name: string): Promise<void> {
  await browser.execute(() => {
    const selection = window.getSelection();
    if (!selection || selection.rangeCount === 0) return;
    for (const rect of selection.getRangeAt(0).getClientRects()) {
      const mark = document.createElement("div");
      mark.dataset.testSelection = "true";
      Object.assign(mark.style, {
        position: "fixed",
        left: `${rect.left}px`,
        top: `${rect.top}px`,
        width: `${rect.width}px`,
        height: `${rect.height}px`,
        background: "var(--color-match-active)",
        pointerEvents: "none",
        zIndex: "2147483647",
      });
      document.body.append(mark);
    }
  });
  await shoot(name);
  await browser.execute(() => document.querySelectorAll("[data-test-selection]").forEach((mark) => mark.remove()));
}

/** Where the canvas has panned to and where Get Order's card stands, in screen pixels. */
async function placement() {
  return browser.execute((node) => {
    const card = document.querySelector(`[data-node="${node}"]`)!.getBoundingClientRect();
    return { zoom: document.querySelector("#flow-canvas")!.getAttribute("data-zoom"), x: card.left, y: card.top };
  }, ORDER);
}

type Box = { top: number; bottom: number; left: number; right: number };

/** The panel, its scrolling value, its card and the zoom, in screen pixels. */
async function measure() {
  return browser.execute((node) => {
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
      loaded: panel.textContent?.includes("field_39") ?? false,
      lastField: box(last),
      underIsPanel: under?.closest("#flow-io-panel") != null,
      card: box(document.querySelector(`[data-node="${node}"]`))!,
      zoom: Number(document.querySelector("#flow-canvas")!.getAttribute("data-zoom")),
    };
  }, ORDER);
}

/**
 * The value scrolls inside the panel's box, and the box hangs under its card at its full size
 * without covering it, though the toolbar or the drawer floats over its lower part.
 */
function expectContained(shown: Awaited<ReturnType<typeof measure>>): void {
  const inside = (inner: Box, outer: Box) => inner.top >= outer.top - 1 && inner.bottom <= outer.bottom + 1;
  expect(inside(shown.scroll, shown.panel)).toBe(true);
  expect(shown.panel.top).toBeGreaterThanOrEqual(shown.card.bottom);
  expect(shown.underIsPanel).toBe(false);
  expect(Math.abs(shown.scroll.bottom - shown.scroll.top - SCROLL_HEIGHT * shown.zoom)).toBeLessThanOrEqual(1);
}
