import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { $, $$, browser, expect } from "@wdio/globals";
import { Key } from "webdriverio";
import { MOD, ROW_SELECTOR, closeAll, closeSettings, intents, loadSample, row, waitForTree } from "../support.js";

// The shell's `flows` sample: the http-ws catalog plus the rows of tests/fixtures/http-ws's flows,
// whose documents and recorded run are committed under crates/preman-protocol/fixtures.
const FLOWS_NODES = 14;
const FLOWS_TREE_ROWS = 10;
const FIXTURE_ROW_COUNT = 7;
const FLOW_FILES = 4;
const FLOW_ID = "postman/flows/login-profile.flow";
const NODES = 5;
/** Postman's Data group, in the order its palette lists it. */
const DATA_KINDS = [
  "TYPE_STRING",
  "preman/bool@1",
  "TYPE_NUMBER",
  "preman/null@1",
  "value/reference@2",
  "preman/now@1",
  "preman/date@1",
  "preman/date-time@1",
  "preman/list@1",
  "preman/record@1",
  "preman/create-variable@1",
  "preman/get-variable@1",
  "preman/template@1",
  "portal/config@1",
];
const EDGES = 6;
/** The least zoom Fit picks, `FIT_MIN_ZOOM` in `apps/web/src/model/flow/view.rs`. */
const FIT_MIN_ZOOM = 0.8;
const REQUEST_KIND = "task/http-request@2";
const DENIED_ID = "postman/collections/admin/Denied.request.yaml";
/** The recorded run plays an event every 40 ms; a cancel sent right away lands before its end. */
const RUN_TIMEOUT_MS = 10_000;
const DRAG_STEP_MS = 60;
const RIGHT_BUTTON = 2;
/** How far into the canvas's corner a press lands on nothing. */
const EMPTY_INSET = 24;
const ALONG_WIRE = 0.3;
/** A sideways pan that takes any card on screen past the canvas's left edge. */
const PAST_THE_EDGE = 2000;
/** Profile's request variable that Login's response feeds. */
const PROFILE_TOKEN = "requestVariables|v0tok001";
const PROFILE = "pr0f1le1";
const VARIABLE_PREFIX = "requestVariables|";
/** Profile's http_url variable, which reads Start's input. */
const PROFILE_URL_ITEM = "v0url002";
/** Where Login's recorded response keeps its token. */
const TOKEN_PATH = "body.data.token";
const TOKEN_VALUE = "jwt-123";
const TOKEN_HOLDER = "body.data";
/** A key only the whole of the recorded Profile response has: its preview ends before it. */
const LATE_KEY = "signature";
/** What a body handle looks like; a value never does. */
const BODY_HANDLE = /"?body-\d+"?/;
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;
/** Fit never zooms below a readable 50%; at this size the whole fixture flow fits at full size. */
const ROOMY_WINDOW = { width: 1600, height: 1000 };

type Point = { x: number; y: number };

/**
 * Waits until the page has seen the canvas's current width: the side panel opening or closing
 * resizes it, and the canvas fits the flow again after, so a point read before then misses.
 */
async function settled(): Promise<void> {
  await browser.waitUntil(
    () =>
      browser.execute(() => {
        const canvas = document.querySelector<HTMLElement>("#flow-canvas");
        return !!canvas && Math.abs(Number(canvas.dataset.width) - canvas.clientWidth) < 1;
      }),
    { timeoutMsg: "the canvas never caught up with its width" },
  );
}

/** The centre of the first element `selector` names, in viewport pixels. */
async function centre(selector: string): Promise<Point> {
  await expect($(selector)).toBeExisting();
  await settled();
  return browser.execute((target: string) => {
    const element = document.querySelector(target);
    if (!element) throw new Error(`no ${target}`);
    const rect = element.getBoundingClientRect();
    return { x: Math.round(rect.left + rect.width / 2), y: Math.round(rect.top + rect.height / 2) };
  }, selector);
}

/** Where a node's header is: a press there grabs the node, not one of its ports. */
async function header(node: string): Promise<Point> {
  await settled();
  return browser.execute((id: string) => {
    const element = document.querySelector(`[data-node="${id}"]`);
    if (!element) throw new Error(`no node ${id}`);
    const rect = element.getBoundingClientRect();
    return { x: Math.round(rect.left + rect.width / 2), y: Math.round(rect.top + 8) };
  }, node);
}

/**
 * A point a third of the way along a connection's line, where a press selects it, once the canvas
 * holds still. Its middle is where the button that removes it shows.
 */
async function onEdge(id: string): Promise<Point> {
  await expect($(`[data-edge-hit="${id}"]`)).toBeExisting();
  await settled();
  return alongEdge(id, ALONG_WIRE);
}

/**
 * The point `share` of the way along a connection, in viewport pixels. It maps the line's own
 * coordinates through its box on screen and the canvas's zoom, not `getScreenCTM`: WebKitGTK leaves
 * the canvas's CSS transform out of that matrix, and the point lands a card away.
 */
async function alongEdge(id: string, share: number): Promise<Point> {
  return browser.execute(
    (edge: string, at: number) => {
      const path = document.querySelector<SVGPathElement>(`[data-edge-hit="${edge}"]`);
      const zoom = Number(document.querySelector<HTMLElement>("#flow-canvas")?.dataset.zoom);
      if (!path || !zoom) throw new Error(`no edge ${edge}`);
      const local = path.getBBox();
      const screen = path.getBoundingClientRect();
      const point = path.getPointAtLength(path.getTotalLength() * at);
      return {
        x: Math.round(screen.left + (point.x - local.x) * zoom),
        y: Math.round(screen.top + (point.y - local.y) * zoom),
      };
    },
    id,
    share,
  );
}

/** A press, a move past the drag threshold, a move to `to` and a release, as a hand drags. */
async function drag(from: Point, to: Point): Promise<void> {
  await browser
    .action("pointer")
    .move({ x: from.x, y: from.y })
    .down()
    .move({ x: from.x + 6, y: from.y + 6, duration: DRAG_STEP_MS })
    .move({ x: to.x, y: to.y, duration: DRAG_STEP_MS * 2 })
    .up()
    .perform();
}

async function press(at: Point): Promise<void> {
  await browser.action("pointer").move({ x: at.x, y: at.y }).down().up().perform();
}

async function focusCanvasAndUndo(): Promise<void> {
  await browser.execute(() => document.querySelector<HTMLElement>("#flow-canvas")?.focus());
  await browser.keys([MOD, "z"]);
}

/** A point on the canvas no card covers: its top left corner, a little in. */
async function emptyCanvas(): Promise<Point> {
  await settled();
  return browser.execute((inset: number) => {
    const canvas = document.querySelector("#flow-canvas");
    if (!canvas) throw new Error("no canvas");
    const rect = canvas.getBoundingClientRect();
    return { x: Math.round(rect.left + inset), y: Math.round(rect.top + inset) };
  }, EMPTY_INSET);
}

/** The open menu's item that reads `label`. */
async function menuItem(label: string): Promise<WebdriverIO.Element> {
  let found: WebdriverIO.Element | undefined;
  await browser.waitUntil(
    async () => {
      for (const item of await $$("[role=menuitem]")) {
        if ((await item.getText()).trim() === label) {
          found = item;
          return true;
        }
      }
      return false;
    },
    { timeoutMsg: `no menu item "${label}"` },
  );
  if (!found) throw new Error(`no menu item "${label}"`);
  return found;
}

/** The open menu's first item that starts with `prefix`. */
async function menuItemStarting(prefix: string): Promise<WebdriverIO.Element> {
  let found: WebdriverIO.Element | undefined;
  await browser.waitUntil(
    async () => {
      for (const item of await $$("[role=menuitem]")) {
        if ((await item.getText()).trim().startsWith(prefix)) {
          found = item;
          return true;
        }
      }
      return false;
    },
    { timeoutMsg: `no menu item starting "${prefix}"` },
  );
  if (!found) throw new Error(`no menu item starting "${prefix}"`);
  return found;
}

/** Where Login's Response handle is, the output a wire is drawn from to feed a variable. */
async function loginResponse(): Promise<Point> {
  return centre('[data-node="l0gin001"] [data-side=output][data-port="success"]');
}

async function variableRows(node: string): Promise<number> {
  return $$(`[data-node="${node}"] [data-item]`).length;
}

/** The centre of the chip on `node` that reads `path`. */
async function chipReading(node: string, path: string): Promise<Point> {
  await settled();
  return browser.execute(
    (id: string, wanted: string) => {
      const chip = [...document.querySelectorAll(`[data-node="${id}"] [data-pick-path]`)].find((element) =>
        element.textContent?.trim().startsWith(wanted),
      );
      if (!chip) throw new Error(`no chip reading ${wanted} on ${id}`);
      const rect = chip.getBoundingClientRect();
      return { x: Math.round(rect.left + rect.width / 2), y: Math.round(rect.top + rect.height / 2) };
    },
    node,
    path,
  );
}

/** Lets the selected card go, and its Input | Output panel with it. */
async function closeIoPanel(): Promise<void> {
  await browser.execute(() => document.querySelector<HTMLElement>("#flow-canvas")?.focus());
  await browser.keys(Key.Escape);
  await expect($("#flow-io-panel")).not.toBeExisting();
}

async function lastFlowEdit(): Promise<Record<string, unknown> | undefined> {
  return (await intents()).filter((intent) => intent.intent === "flow-edit").at(-1);
}

async function edgeCount(count: number): Promise<void> {
  try {
    await browser.waitUntil(async () => (await $$("path[data-edge]").length) === count);
  } catch {
    const drawn = await $$("path[data-edge]").length;
    throw new Error(
      `the canvas drew ${drawn} connections, not ${count}; last edit ${JSON.stringify(await lastFlowEdit())}`,
    );
  }
}

async function nodeState(node: string): Promise<string | null> {
  return $(`[data-node="${node}"]`).getAttribute("data-state");
}

async function textOf(selector: string): Promise<string> {
  return browser.execute((selector) => document.querySelector(selector)?.textContent ?? "", selector);
}

async function ioText(): Promise<string> {
  return textOf("#flow-io-panel");
}

async function shoot(name: string): Promise<void> {
  if (!SCREENSHOT_DIR) return;
  mkdirSync(SCREENSHOT_DIR, { recursive: true });
  await browser.saveScreenshot(join(SCREENSHOT_DIR, `${name}.png`));
}

describe("the flow canvas", () => {
  let original = { width: 0, height: 0 };

  before(async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    await loadSample("flows", FLOWS_NODES);
    await closeAll();
    original = await browser.getWindowSize();
    await browser.setWindowSize(ROOMY_WINDOW.width, ROOMY_WINDOW.height);
  });

  after(async () => {
    await browser.setWindowSize(original.width, original.height);
    await closeAll();
    await loadSample("ws", FIXTURE_ROW_COUNT);
    await waitForTree(FIXTURE_ROW_COUNT);
  });

  it("givenTheFlowsSample_whenTheSidebarIsRead_thenTheFlowsSectionListsEveryFlowAndTheTreeNone", async () => {
    await browser.waitUntil(async () => (await $$("#sidebar-flows [data-flow]").length) === FLOW_FILES, {
      timeoutMsg: "the Flows section never listed the sample's flows",
    });
    expect(await $$(ROW_SELECTOR).length).toBe(FLOWS_TREE_ROWS);
    await expect($("#sidebar-new-flow")).toBeEnabled();
  });

  it("givenAFlowRow_whenClicked_thenItsCanvasDrawsEveryNodeAndConnection", async () => {
    await $(`#sidebar-flows [data-flow="${FLOW_ID}"]`).click();
    await expect($("#flow-editor")).toBeDisplayed();
    await browser.waitUntil(async () => (await $$("[data-node]").length) === NODES, {
      timeoutMsg: "the canvas never drew the flow's nodes",
    });
    await edgeCount(EDGES);
    await expect($("#flow-name")).toHaveText("Login then profile");
    await expect($("[data-node=l0gin001]")).toHaveText(expect.stringContaining("POST"));
    // `Run after` and the one request variable.
    expect(await $$("[data-node=l0gin001] [data-side=input]").length).toBe(2);
    await expect($("#flow-sidebar")).not.toBeExisting();
    await expect($("#flow-drawer")).not.toBeExisting();
    await shoot("flow-build");
  });

  it("givenTheStartCard_whenMeasured_thenItsTitleAndLabelsClearTheStripeByACardsPadding", async () => {
    const gaps = await browser.execute(() => {
      const left = (selector: string): number => document.querySelector(selector)!.getBoundingClientRect().left;
      const stripe = document.querySelector("[data-stripe=st4rt001]")!.getBoundingClientRect().right;
      const labels = [...document.querySelectorAll("[data-node=st4rt001] [data-label]")].map(
        (label) => label.getBoundingClientRect().left - stripe,
      );
      return {
        // Login's header starts with its glyph, a card's padding in from its border.
        padding:
          document.querySelector("[data-title=l0gin001]")!.parentElement!.firstElementChild!.getBoundingClientRect()
            .left - left("[data-node=l0gin001]"),
        title: left("[data-title=st4rt001]") - stripe,
        labels,
      };
    });
    expect(gaps.padding).toBeGreaterThan(0);
    expect(gaps.labels.length).toBeGreaterThan(0);
    // Half a pixel for the zoom's rounding: the gaps are the same length in the flow's units.
    for (const gap of [gaps.title, ...gaps.labels]) expect(gap).toBeGreaterThanOrEqual(gaps.padding - 0.5);
  });

  it("givenTheBlockMenu_whenABlockIsPicked_thenItIsAddedAndUndoTakesItAway", async () => {
    await $("#flow-add-block").click();
    await expect($("#flow-blocks")).toBeDisplayed();
    expect(await $$("#flow-blocks [data-kind]").length).toBeGreaterThan(0);
    await shoot("flow-blocks");
    await $('#flow-blocks [data-kind="output/viewer@1"]').click();
    await expect($("#flow-blocks")).not.toBeExisting();
    await browser.waitUntil(async () => (await $$("[data-node]").length) === NODES + 1, {
      timeoutMsg: "the picked block never became a node",
    });
    expect(((await lastFlowEdit())?.ops as Record<string, unknown>[])[0]).toMatchObject({
      op: "add-node",
      typeId: "output/viewer@1",
    });
    await $("#flow-undo").click();
    await browser.waitUntil(async () => (await $$("[data-node]").length) === NODES, {
      timeoutMsg: "undo never took the block away",
    });
    expect(((await lastFlowEdit())?.ops as Record<string, unknown>[])[0]?.op).toBe("delete-node");
    // The block was selected and inspected; gone, it leaves neither.
    await expect($("#flow-sidebar")).not.toBeExisting();
  });

  it("givenTheBlockMenu_whenOpened_thenLogicTilesSayWhatEachBlockDoes", async () => {
    await $("#flow-add-block").click();
    await expect($('#flow-blocks [role="group"][aria-label="Logic"]')).toBeDisplayed();
    await expect($('#flow-blocks [data-kind="preman/delay@1"]')).toHaveText(
      expect.stringContaining("Wait, then pass the packet on"),
    );
    await expect($('#flow-blocks [data-kind="preman/or@1"]')).toHaveText(
      expect.stringContaining("Pass on whichever branch arrives"),
    );
    await shoot("flow-blocks-logic");
    await browser.keys(Key.Escape);
    await expect($("#flow-blocks")).not.toBeExisting();
  });

  it("givenTheBlockMenu_whenOpened_thenDataTilesFollowPostmansOrder", async () => {
    await $("#flow-add-block").click();
    const kinds = await browser.execute(() =>
      [...document.querySelectorAll('#flow-blocks [role="group"][aria-label="Data"] [data-kind]')].map((tile) =>
        tile.getAttribute("data-kind"),
      ),
    );
    expect(kinds.slice(0, DATA_KINDS.length)).toEqual(DATA_KINDS);
    await expect($('#flow-blocks [data-kind="value/reference@2"]')).toHaveText(
      expect.stringContaining("Select data from the input using a path"),
    );
    await $('#flow-blocks [data-kind="TYPE_STRING"]').scrollIntoView({ block: "start" });
    await shoot("flow-blocks-data");
    await browser.keys(Key.Escape);
    await expect($("#flow-blocks")).not.toBeExisting();
  });

  it("givenANumberBlock_whenItsStepperIsPressed_thenItsValueGoesUpByOne", async () => {
    await $("#flow-add-block").click();
    await $('#flow-blocks [data-kind="TYPE_NUMBER"]').click();
    await browser.waitUntil(async () => (await $$("[data-node]").length) === NODES + 1, {
      timeoutMsg: "the Number block never became a node",
    });
    await settled();
    await $('[data-literal-step="up"]').click();
    await browser.waitUntil(async () => {
      const ops = (await lastFlowEdit())?.ops as Record<string, unknown>[] | undefined;
      return ops?.[0]?.op === "set-field";
    });
    expect(((await lastFlowEdit())?.ops as Record<string, unknown>[])[0]).toMatchObject({
      op: "set-field",
      path: ["value"],
      value: 1,
    });
    await shoot("flow-number");
    await $("#flow-undo").click();
    await $("#flow-undo").click();
    await browser.waitUntil(async () => (await $$("[data-node]").length) === NODES, {
      timeoutMsg: "undo never took the Number block away",
    });
  });

  it("givenABoolBlock_whenItsSwitchIsPressed_thenItTurnsTrue", async () => {
    await $("#flow-add-block").click();
    await $('#flow-blocks [data-kind="preman/bool@1"]').click();
    await browser.waitUntil(async () => (await $$("[data-node]").length) === NODES + 1, {
      timeoutMsg: "the Bool block never became a node",
    });
    await settled();
    const toggle = $('[role="switch"][data-literal]');
    await expect(toggle).toHaveAttribute("aria-checked", "false");
    await toggle.click();
    await browser.waitUntil(async () => {
      const ops = (await lastFlowEdit())?.ops as Record<string, unknown>[] | undefined;
      return ops?.[0]?.op === "set-field";
    });
    expect(((await lastFlowEdit())?.ops as Record<string, unknown>[])[0]).toMatchObject({
      op: "set-field",
      path: ["value"],
      value: true,
    });
    await $("#flow-undo").click();
    await $("#flow-undo").click();
    await browser.waitUntil(async () => (await $$("[data-node]").length) === NODES, {
      timeoutMsg: "undo never took the Bool block away",
    });
  });

  it("givenADelayBlock_whenItsStepperIsPressed_thenItsWaitIsSetOneStepLonger", async () => {
    await $("#flow-add-block").click();
    await $('#flow-blocks [data-kind="preman/delay@1"]').click();
    await browser.waitUntil(async () => (await $$("[data-node]").length) === NODES + 1, {
      timeoutMsg: "the Delay block never became a node",
    });
    await settled();
    const longer = await browser.execute(() => {
      const rect = document.querySelector('[data-step="ms up"]')?.getBoundingClientRect();
      if (!rect) throw new Error("the Delay card has no stepper");
      return { x: Math.round(rect.left + rect.width / 2), y: Math.round(rect.top + rect.height / 2) };
    });
    await press(longer);
    await browser.waitUntil(async () => {
      const ops = (await lastFlowEdit())?.ops as Record<string, unknown>[] | undefined;
      return ops?.[0]?.op === "set-field";
    });
    expect(((await lastFlowEdit())?.ops as Record<string, unknown>[])[0]).toMatchObject({
      op: "set-field",
      path: ["ms"],
      value: 100,
    });
    await shoot("flow-delay");
    await $("#flow-undo").click();
    await $("#flow-undo").click();
    await browser.waitUntil(async () => (await $$("[data-node]").length) === NODES, {
      timeoutMsg: "undo never took the Delay block away",
    });
  });

  it("givenANode_whenDragged_thenAMoveNodeEditIsSent", async () => {
    const from = await header("st4rt001");
    await drag(from, { x: from.x + 40, y: from.y + 24 });
    await browser.waitUntil(async () => {
      const ops = (await lastFlowEdit())?.ops as Record<string, unknown>[] | undefined;
      return ops?.[0]?.op === "move-node" && ops[0].node === "st4rt001";
    });
    expect((await lastFlowEdit())?.nodeId).toBe(FLOW_ID);
  });

  it("givenANodePressed_whenTheSidePanelIsToggled_thenItInspectsTheNodeAndCloses", async () => {
    await press(await header("l0gin001"));
    await expect($("#flow-sidebar #flow-inspector")).toBeDisplayed();
    await expect($("#flow-inspector-title")).toHaveText("Login");
    await expect($("#flow-rail-inspector")).toHaveAttribute("aria-pressed", "true");
    await shoot("flow-selected");
    // WebKit's driver cannot type Alt with Cmd, so the chord is dispatched where focus is.
    await browser.execute(() => {
      const chord = { key: "\\", code: "Backslash", altKey: true, metaKey: true, ctrlKey: true, bubbles: true };
      (document.activeElement ?? document.body).dispatchEvent(new KeyboardEvent("keydown", chord));
    });
    await expect($("#flow-sidebar")).not.toBeExisting();
    await $("#flow-rail-outline").click();
    await expect($("#flow-outline")).toBeDisplayed();
    expect(await $$("#flow-outline [data-outline]").length).toBe(NODES);
    await $("#flow-rail-outline").click();
    await expect($("#flow-sidebar")).not.toBeExisting();
  });

  it("givenAButtonOnTheCanvasFocused_whenKeysArePressed_thenTheyAreTheButtonsAndNotTheCanvass", async () => {
    await press(await header("l0gin001"));
    await expect($("#flow-node-copy")).toBeDisplayed();
    const before = (await intents()).filter((intent) => intent.intent === "flow-edit").length;
    await browser.execute(() => document.querySelector<HTMLElement>("#flow-node-copy")?.focus());
    await browser.keys([Key.Backspace, Key.ArrowRight, Key.Delete]);
    await expect($('[data-node="l0gin001"]')).toBeExisting();
    expect((await intents()).filter((intent) => intent.intent === "flow-edit").length).toBe(before);
    // Escape means nothing to a button, so the canvas still hears it and lets the card go.
    await browser.keys(Key.Escape);
    await expect($("#flow-node-toolbar")).not.toBeExisting();
    if (await $("#flow-sidebar").isExisting()) await $("#flow-rail-inspector").click();
    await expect($("#flow-sidebar")).not.toBeExisting();
  });

  it("givenASelectedCard_whenTheCanvasIsPannedPastIt_thenItsBarGoesWithItAndIsNotHeldOnScreen", async () => {
    await press(await header("l0gin001"));
    await expect($("#flow-node-toolbar")).toBeDisplayed();
    const pan = (dx: number) =>
      browser.execute((x: number) => {
        const canvas = document.querySelector("#flow-canvas")!;
        canvas.dispatchEvent(new WheelEvent("wheel", { deltaX: x, bubbles: true, cancelable: true }));
      }, dx);
    const lefts = () =>
      browser.execute(() => ({
        card: document.querySelector('[data-node="l0gin001"]')!.getBoundingClientRect().left,
        bar: document.querySelector("#flow-node-toolbar")!.getBoundingClientRect().left,
        canvas: document.querySelector("#flow-canvas")!.getBoundingClientRect().left,
      }));
    await pan(PAST_THE_EDGE);
    await browser.waitUntil(async () => (await lefts()).card < (await lefts()).canvas, {
      timeoutMsg: "the pan never took Login past the canvas's left edge",
    });
    const shown = await lefts();
    expect(Math.abs(shown.bar - shown.card)).toBeLessThan(1);
    await shoot("flow-toolbar-panned");
    await pan(-PAST_THE_EDGE);
    await browser.keys(Key.Escape);
    await expect($("#flow-node-toolbar")).not.toBeExisting();
    if (await $("#flow-sidebar").isExisting()) await $("#flow-rail-inspector").click();
  });

  it("givenAConnection_whenSelectedAndDeleted_thenItIsDisconnected", async () => {
    await press(await onEdge("c0nn0006"));
    await expect($("#flow-disconnect")).toBeDisplayed();
    await browser.keys(Key.Delete);
    await edgeCount(EDGES - 1);
    const ops = (await lastFlowEdit())?.ops as Record<string, unknown>[];
    expect(ops[0]).toEqual({ op: "disconnect", connection: "c0nn0006" });
  });

  it("givenAnOutputPort_whenDraggedToAnInput_thenTheNodesAreConnected", async () => {
    const from = await centre('[data-node="pr0f1le1"] [data-side=output][data-port="success"]');
    const to = await centre('[data-node="v1ewer01"] [data-side=input][data-port="value"]');
    await drag(from, to);
    await edgeCount(EDGES);
    const ops = (await lastFlowEdit())?.ops as Record<string, unknown>[];
    expect(ops[0]).toMatchObject({
      op: "connect",
      source: "pr0f1le1",
      sourcePort: "success",
      target: "v1ewer01",
      targetPort: "value",
    });
  });

  it("givenAConnect_whenUndone_thenTheConnectionIsRemovedAgain", async () => {
    await browser.execute(() => document.querySelector<HTMLElement>("#flow-canvas")?.focus());
    await browser.keys([MOD, "z"]);
    await edgeCount(EDGES - 1);
    expect(((await lastFlowEdit())?.ops as Record<string, unknown>[])[0]?.op).toBe("disconnect");
  });

  it("givenAWirePointedAt_whenItsButtonIsPressed_thenItIsRemovedAndUndoBringsItBack", async () => {
    const at = await onEdge("c0nn0005");
    await browser.action("pointer").move({ x: at.x, y: at.y }).perform();
    const button = $('[data-edge-remove="c0nn0005"]');
    await expect(button).toBeDisplayed();
    await shoot("wire-hover");
    await button.click();
    await edgeCount(EDGES - 2);
    expect(((await lastFlowEdit())?.ops as Record<string, unknown>[])[0]).toEqual({
      op: "disconnect",
      connection: "c0nn0005",
    });
    await focusCanvasAndUndo();
    await edgeCount(EDGES - 1);
  });

  it("givenAWire_whenRightClicked_thenItsMenuDeletesIt", async () => {
    const at = await onEdge("c0nn0004");
    // WebKit's driver presses the right button without the menu event a person's click sends.
    await browser.execute(
      (x: number, y: number, button: number) => {
        const target = document.elementFromPoint(x, y);
        if (!target) throw new Error("nothing under the pointer");
        const init = { bubbles: true, cancelable: true, clientX: x, clientY: y, button };
        target.dispatchEvent(new MouseEvent("contextmenu", init));
      },
      at.x,
      at.y,
      RIGHT_BUTTON,
    );
    const item = await menuItem("Delete connection");
    await shoot("wire-menu");
    await item.click();
    await edgeCount(EDGES - 2);
    expect(((await lastFlowEdit())?.ops as Record<string, unknown>[])[0]).toEqual({
      op: "disconnect",
      connection: "c0nn0004",
    });
    await focusCanvasAndUndo();
    await edgeCount(EDGES - 1);
  });

  it("givenAWiresEnd_whenDraggedOffItsInputOntoEmptyCanvas_thenTheWireIsRemoved", async () => {
    const end = await centre(`[data-node="pr0f1le1"] [data-side=input][data-port="${PROFILE_TOKEN}"]`);
    await drag(end, await emptyCanvas());
    await edgeCount(EDGES - 2);
    expect(((await lastFlowEdit())?.ops as Record<string, unknown>[])[0]).toEqual({
      op: "disconnect",
      connection: "c0nn0003",
    });
    await focusCanvasAndUndo();
    await edgeCount(EDGES - 1);
  });

  it("givenAWiresEnd_whenDraggedOntoAnotherInput_thenTheWireMovesThere", async () => {
    const end = await centre(`[data-node="pr0f1le1"] [data-side=input][data-port="${PROFILE_TOKEN}"]`);
    const to = await centre('[data-node="v1ewer01"] [data-side=input][data-port="value"]');
    await drag(end, to);
    await browser.waitUntil(async () => ((await lastFlowEdit())?.ops as unknown[]).length === 2, {
      timeoutMsg: "the wire's end never moved",
    });
    const ops = (await lastFlowEdit())?.ops as Record<string, unknown>[];
    expect(ops[0]).toEqual({ op: "disconnect", connection: "c0nn0003" });
    expect(ops[1]).toMatchObject({ op: "connect", source: "l0gin001", sourcePort: "success", target: "v1ewer01" });
    await edgeCount(EDGES - 1);
    await focusCanvasAndUndo();
    await browser.waitUntil(async () => (await $$('[data-edge-hit="c0nn0003"]').length) === 1, {
      timeoutMsg: "undo never put the wire back on its input",
    });
  });

  it("givenARequestInTheSidebar_whenDroppedOnTheCanvas_thenARequestNodeIsAdded", async () => {
    const from = await centre(`${ROW_SELECTOR}[data-node-id="${DENIED_ID}"]`);
    const canvas = await centre("#flow-canvas");
    await drag(from, { x: canvas.x, y: canvas.y + 80 });
    await browser.waitUntil(async () => (await $$("[data-node]").length) === NODES + 1, {
      timeoutMsg: "the dropped request never became a node",
    });
    const ops = (await lastFlowEdit())?.ops as Record<string, unknown>[];
    expect(ops[0]).toMatchObject({ op: "add-node", typeId: REQUEST_KIND });
    expect((ops[0].config as { element: { path: string } }).element.path).toBe(DENIED_ID);
    await expect(row("Denied")).toBeDisplayed();
  });

  it("givenTheFlow_whenRun_thenTheDrawerFillsAndEndsWithTheStopSentence", async () => {
    await $("#flow-run").click();
    await expect($("#flow-cancel")).toBeDisplayed();
    await browser.waitUntil(async () => (await $("#flow-stop").getText()).startsWith("Completed"), {
      timeout: RUN_TIMEOUT_MS,
      timeoutMsg: "the run never completed",
    });
    await expect($("#flow-cancel")).not.toBeExisting();
    for (const node of ["st4rt001", "l0gin001", "pr0f1le1", "0utput01", "v1ewer01"]) {
      expect(await nodeState(node)).toBe("done");
    }
    await expect($("[data-node=l0gin001]")).toHaveText(expect.stringContaining("200"));
    expect(await $$("#flow-log [data-seq]").length).toBeGreaterThanOrEqual(NODES);
    // Before a row is picked the pane beside the log says how the run ended, and only it does.
    await expect($("#flow-detail #flow-stop")).toHaveText(expect.stringContaining("Completed"));
    await expect($("#flow-drawer-header #flow-stop")).not.toBeExisting();
    await expect($("#flow-detail")).not.toHaveText(expect.stringContaining("Nodes fired"));
    await shoot("flow-passed");
  });

  it("givenTheDrawerOpen_whenFitted_thenTheCardsStayReadableAndTheStartIsClearOfTheRailTheToolbarAndTheDrawer", async () => {
    await $("#flow-fit").click();
    await settled();
    const fitted = await browser.execute(() => {
      const box = (selector: string) => document.querySelector(selector)?.getBoundingClientRect();
      const rail = box("#flow-rail");
      const toolbar = box("#flow-toolbar");
      const drawer = box("#flow-drawer-pane");
      const minimap = box("#flow-minimap");
      const floor = Math.min(drawer?.top ?? Infinity, toolbar?.top ?? Infinity, minimap?.top ?? Infinity);
      // A flow too large to read whole runs off the far edge rather than shrinking; where it
      // starts is in view.
      const start = box('[data-node="st4rt001"]');
      const startClear = !!start && start.right <= (rail?.left ?? Infinity) && start.bottom <= floor;
      const zoom = Number(document.querySelector<HTMLElement>("[data-zoom]")?.dataset.zoom);
      return { startClear, zoom };
    });
    expect(fitted.startClear).toBe(true);
    expect(fitted.zoom).toBeGreaterThanOrEqual(FIT_MIN_ZOOM);
  });

  it("givenALogRow_whenSelected_thenTheDetailShowsItsFiringAndItsLineage", async () => {
    const texts: string[] = [];
    for (const row of await $$("#flow-log [data-seq]")) texts.push(await row.getText());
    const profile = texts.findIndex((text) => text.includes("Profile"));
    if (profile < 0) throw new Error(`no Profile row in the log: ${texts.join(" | ")}`);
    await $$("#flow-log [data-seq]")[profile].click();
    await expect($("#flow-detail [data-firing]")).toBeDisplayed();
    await expect($("#flow-tab-last-run")).toHaveAttribute("aria-selected", "true");
    await $("#flow-detail #flow-lineage").click();
    await browser.waitUntil(async () => (await $$("path[data-edge].stroke-accent").length) > 0, {
      timeoutMsg: "the lineage never lit a connection",
    });
    await shoot("flow-lineage");
  });

  it("givenAPacketLongerThanItsPreview_whenItsPanelsOpen_thenTheyShowTheWholeValueAndNeverItsHandle", async () => {
    // The recorded Profile response is longer than the 512 bytes an event carries; its last key
    // is only in the whole value, which the page reads by the packet's body handle.
    await browser.waitUntil(async () => (await textOf("#flow-detail")).includes(LATE_KEY), {
      timeoutMsg: "the detail pane never showed the whole response",
    });
    await press(await header("pr0f1le1"));
    await expect($("#flow-io-panel")).toBeExisting();
    await $("#flow-io-output").click();
    await browser.waitUntil(async () => (await ioText()).includes(LATE_KEY), {
      timeoutMsg: "the output panel never showed the whole response",
    });
    expect(await ioText()).not.toMatch(BODY_HANDLE);
    expect(await textOf("#flow-detail")).not.toMatch(BODY_HANDLE);
  });

  it("givenAVariableReadingAPath_whenItsInputTabOpens_thenItShowsTheValueItReadAndWhereFrom", async () => {
    // Profile's token reads body.data.token from Login's response: the tab shows what it read,
    // and the whole response only on demand.
    const token = `[data-io-port="token"]`;
    await expect($("#flow-io-panel")).toBeExisting();
    await $("#flow-io-input").click();
    await browser.waitUntil(async () => (await textOf(`${token} [data-io-value]`)).includes(TOKEN_VALUE), {
      timeoutMsg: "the input tab never showed the value the token read",
    });
    expect(await textOf(`${token} [data-io-from]`)).toBe(`from Login · ${TOKEN_PATH}`);
    expect(await textOf(`${token} [data-io-value]`)).not.toContain("statusText");
    await expect($(`${token} [data-io-whole]`)).not.toBeExisting();
    await shoot("input-tab-read-value");
    await $(`${token} [data-io-whole-toggle]`).click();
    await browser.waitUntil(async () => (await textOf(`${token} [data-io-whole]`)).includes("statusText"), {
      timeoutMsg: "the whole response never opened under the value",
    });
    await $(`${token} [data-io-whole-toggle]`).click();
    await expect($(`${token} [data-io-whole]`)).not.toBeExisting();
    expect(await textOf(`[data-node="${PROFILE}"] [data-read="${PROFILE_TOKEN}"]`)).toBe(`"${TOKEN_VALUE}"`);
  });

  it("givenAVariableReadingAPath_whenTheSidePanelsLastRunOpens_thenItsInputsReadAsTheInputTabDoes", async () => {
    if (!(await $("#flow-inspector").isExisting())) {
      await $("#flow-rail-inspector").click();
    }
    await expect($("#flow-inspector-title")).toHaveText("Profile");
    await $("#flow-tab-last-run").click();
    const token = `#flow-inspector [data-firing-inputs] [data-io-port="token"]`;
    await browser.waitUntil(async () => (await textOf(`${token} [data-io-value]`)).includes(TOKEN_VALUE), {
      timeoutMsg: "the last run never showed the value the token read",
    });
    expect(await textOf(`${token} [data-io-from]`)).toBe(`from Login · ${TOKEN_PATH}`);
    expect(await textOf(`${token} [data-io-value]`)).not.toContain("statusText");
    await shoot("last-run-read-value");
    await $(`${token} [data-io-whole-toggle]`).click();
    await browser.waitUntil(async () => (await textOf(`${token} [data-io-whole]`)).includes("statusText"), {
      timeoutMsg: "the whole response never opened under the value in the last run",
    });
  });

  it("givenTheFlowsTabsAndPillButtons_whenFocusedFromTheKeyboard_thenEachRingShowsWholeInsideWhatClipsIt", async () => {
    // A ring drawn past its clipping container, or over its own label, reads as a cut-off word.
    const focusable = [
      "#flow-io-input",
      "#flow-io-output",
      "#flow-io-pin",
      "#flow-node-open",
      "#flow-node-copy",
      "#flow-tab-config",
      "#flow-tab-last-run",
    ];
    if (await $("#flow-drawer").isExisting()) {
      focusable.push("#flow-drawer-close");
    }
    const faults: string[] = [];
    for (const selector of focusable) {
      const fault = await ringFault(selector);
      if (fault) {
        faults.push(fault);
      }
    }
    // The test window never shows `:focus-visible`; for the picture, draw the ring the sheet gives.
    await browser.execute(() => {
      const tab = document.querySelector<HTMLElement>("#flow-io-input");
      if (tab) tab.style.cssText = "outline: 2px solid var(--color-accent); outline-offset: -2px";
    });
    await shoot("focus-ring-io-tab");
    await browser.execute(() => {
      const tab = document.querySelector<HTMLElement>("#flow-io-input");
      if (tab) tab.style.cssText = "";
    });
    expect(faults).toEqual([]);
  });

  it("givenAResponseDroppedOnARequestCard_whenAPathIsPicked_thenANewVariableReadsIt", async () => {
    await closeIoPanel();
    const before = await variableRows(PROFILE);
    await drag(await loginResponse(), await header(PROFILE));
    await expect($("#flow-pick")).toBeDisplayed();
    await expect($("#flow-pick-title")).toHaveText("Select from Login");
    const row = $(`#flow-pick [data-pick-row="${TOKEN_PATH}"]`);
    await expect(row).toBeDisplayed();
    await row.click();
    await expect($("#flow-pick-path")).toHaveValue(TOKEN_PATH);
    // The variable is named after the key it reads until a name is typed.
    await expect($("#flow-pick-name")).toHaveValue(expect.stringContaining("token"));
    await shoot("pick-popover");
    await $("#flow-pick-confirm").click();
    await expect($("#flow-pick")).not.toBeExisting();
    await browser.waitUntil(async () => (await variableRows(PROFILE)) === before + 1, {
      timeoutMsg: "the card never showed the new variable",
    });
    const edits = (await intents()).filter((intent) => intent.intent === "flow-edit");
    const wired = edits.at(-2)?.ops as Record<string, unknown>[];
    const item = (wired[1].targetPort as string).replace(VARIABLE_PREFIX, "");
    // The chip ends with the type of the value it reads.
    await expect($(`[data-node="${PROFILE}"] [data-pick-path="${item}"]`)).toHaveText(
      expect.stringContaining(TOKEN_PATH),
    );
    expect(wired[1]).toMatchObject({ op: "connect", source: "l0gin001", sourcePort: "success", target: PROFILE });
    const picked = (edits.at(-1)?.ops as Record<string, unknown>[])[0];
    expect(picked).toMatchObject({ op: "set-field", node: PROFILE, path: ["requestVariables"] });
    expect(picked.value).toEqual(
      expect.arrayContaining([expect.objectContaining({ id: item, kind: "reference", value: TOKEN_PATH })]),
    );
    await shoot("card-variables");
  });

  it("givenAPickerOpenedByADrop_whenEscaped_thenTheWireAndItsVariableAreTakenBack", async () => {
    const rows = await variableRows(PROFILE);
    const wires = await $$("path[data-edge]").length;
    await drag(await loginResponse(), await header(PROFILE));
    await expect($("#flow-pick")).toBeDisplayed();
    await edgeCount(wires + 1);
    await browser.keys(Key.Escape);
    await expect($("#flow-pick")).not.toBeExisting();
    await edgeCount(wires);
    expect(await variableRows(PROFILE)).toBe(rows);
  });

  it("givenAVariablesPathChip_whenPressed_thenThePickerOpensOnItsPath", async () => {
    await press(await chipReading(PROFILE, TOKEN_PATH));
    await expect($("#flow-pick")).toBeDisplayed();
    await expect($("#flow-pick-path")).toHaveValue(TOKEN_PATH);
    const wires = await $$("path[data-edge]").length;
    await browser.keys(Key.Escape);
    await expect($("#flow-pick")).not.toBeExisting();
    // Opened on a variable that was already there, Escape takes nothing back.
    expect(await $$("path[data-edge]").length).toBe(wires);
  });

  it("givenAFieldInTheOutputPanel_whenUsed_thenARequestAfterItReadsItThroughANewWire", async () => {
    await press(await header("l0gin001"));
    await expect($("#flow-io-panel")).toBeExisting();
    await $("#flow-io-output").click();
    const wires = await $$("path[data-edge]").length;
    // The token is deeper than the tree opens by itself: open the object holding it.
    await browser.waitUntil(async () => (await $$(`#flow-io-panel [data-use="${TOKEN_HOLDER}"]`).length) > 0, {
      timeoutMsg: "the output panel never showed the token's object",
    });
    await browser.execute(
      (path: string) =>
        document
          .querySelector(`#flow-io-panel [data-use="${path}"]`)
          ?.parentElement?.querySelector<HTMLElement>("button[aria-expanded]")
          ?.click(),
      TOKEN_HOLDER,
    );
    await browser.waitUntil(async () => (await $$(`#flow-io-panel [data-use="${TOKEN_PATH}"]`).length) > 0, {
      timeoutMsg: "the output panel never offered its token",
    });
    // The button shows on hover; a person points at the row first.
    await browser.execute(
      (path: string) => document.querySelector<HTMLElement>(`#flow-io-panel [data-use="${path}"]`)?.click(),
      TOKEN_PATH,
    );
    const item = await menuItemStarting("Profile");
    await shoot("use-menu");
    await item.click();
    await edgeCount(wires + 1);
    const ops = (await lastFlowEdit())?.ops as Record<string, unknown>[];
    expect(ops[0]).toMatchObject({ op: "set-field", node: PROFILE, path: ["requestVariables"] });
    expect(ops[1]).toMatchObject({ op: "connect", source: "l0gin001", sourcePort: "success", target: PROFILE });
    await closeIoPanel();
  });

  it("givenARequestVariableInTheInspector_whenSwitchedToAValue_thenItHoldsItsOwnValue", async () => {
    // At the zoom Fit keeps, Profile's card sits above the view: a keyboard focus selects it and
    // pans it clear, as a press on a card in view would.
    await browser.execute((id: string) => {
      document.querySelector<HTMLElement>(`[data-node="${id}"]`)?.focus({ preventScroll: true });
    }, PROFILE);
    await expect($(`[data-node="${PROFILE}"]`)).toHaveAttribute("data-selected", "true");
    if (!(await $("#flow-inspector").isExisting())) await $("#flow-rail-inspector").click();
    await expect($("#flow-inspector-title")).toHaveText("Profile");
    await $("#flow-tab-config").click();
    const entry = `#flow-inspector [data-entry="${PROFILE_URL_ITEM}"]`;
    await expect($(`${entry} [data-entry-mode=reference]`)).toHaveAttribute("aria-pressed", "true");
    await $(`${entry} [data-entry-mode=literal]`).click();
    await expect($(`${entry} [data-entry-mode=literal]`)).toHaveAttribute("aria-pressed", "true");
    await shoot("inspector-variable-modes");
    const ops = (await lastFlowEdit())?.ops as Record<string, unknown>[];
    expect(ops[0]).toMatchObject({ op: "set-field", node: PROFILE, path: ["requestVariables"] });
    expect(ops[0].value).toEqual(
      expect.arrayContaining([expect.objectContaining({ id: PROFILE_URL_ITEM, kind: "string", value: "" })]),
    );
    await focusCanvasAndUndo();
    await expect($(`${entry} [data-entry-mode=reference]`)).toHaveAttribute("aria-pressed", "true");
    await $("#flow-rail-inspector").click();
    await expect($("#flow-sidebar")).not.toBeExisting();
    await closeIoPanel();
  });

  it("givenTheTimeline_whenScrubbedToItsStart_thenTheCanvasReplaysThatMoment", async () => {
    await $("#flow-view-timeline").click();
    await expect($("#flow-timeline")).toBeDisplayed();
    expect(await $$("#flow-timeline [data-lane]").length).toBeGreaterThan(0);
    const axis = await $("#flow-timeline-axis").getLocation();
    await press({ x: Math.round(axis.x) + 2, y: Math.round(axis.y) + 4 });
    await expect($("#flow-unscrub")).toBeDisplayed();
    await browser.waitUntil(async () => (await nodeState("v1ewer01")) !== "done", {
      timeoutMsg: "the scrubbed canvas still showed the end",
    });
    await shoot("flow-scrubbed");
    await $("#flow-unscrub").click();
    await browser.waitUntil(async () => (await nodeState("v1ewer01")) === "done");
    await $("#flow-view-log").click();
  });

  it("givenARunningFlow_whenCancelled_thenItStopsAndSaysSo", async () => {
    await $("#flow-run").click();
    await $("#flow-cancel").click();
    await browser.waitUntil(async () => (await $("#flow-stop").getText()).includes("ancel"), {
      timeout: RUN_TIMEOUT_MS,
      timeoutMsg: "the cancelled run never said so",
    });
    await expect($("#flow-cancel")).not.toBeExisting();
    await expect($("#flow-run")).toBeEnabled();
  });

  it("givenTheRunDrawer_whenClosed_thenRunHistoryOpensItAgain", async () => {
    await $("#flow-drawer-close").click();
    await expect($("#flow-drawer")).not.toBeExisting();
    await $("#flow-history").click();
    await expect($("#flow-drawer")).toBeDisplayed();
    await expect($("#flow-stop")).toHaveText(expect.stringContaining("ancel"));
  });

  it("givenTheDrawerBesideTheSidePanel_whenARunStreams_thenItsHeaderStaysInsideTheDrawer", async () => {
    await $("#flow-rail-outline").click();
    await expect($("#flow-sidebar")).toBeDisplayed();
    await $("#flow-run").click();
    await expect($("#flow-cancel")).toBeDisplayed();
    await expect($("#flow-follow")).toBeDisplayed();
    expect(await drawerOverflow()).toEqual([]);
    await shoot("flow-drawer-running-panel");
    await expect($("#flow-cancel")).not.toBeExisting({ wait: RUN_TIMEOUT_MS });
    await expect($("#flow-stop")).toHaveText(expect.stringContaining("Completed"));
    expect(await drawerOverflow()).toEqual([]);
    await shoot("flow-drawer-passed-panel");
  });

  it("givenALargeTextSize_whenTheStopSentenceTakesTwoLines_thenTheHeaderGrowsAndTheLogStartsBelowIt", async () => {
    // The header says how the run ended only while a picked row's firing has the pane beside the log.
    if (!(await $("#flow-drawer-header #flow-stop").isExisting())) {
      await $("#flow-log [data-seq]").click();
    }
    await expect($("#flow-drawer-header #flow-stop")).toBeExisting();
    const spill = await browser.execute(() => {
      const root = document.documentElement;
      const stop = document.querySelector<HTMLElement>("#flow-stop");
      const header = document.querySelector("#flow-drawer-header");
      if (!stop || !header) return "no stop sentence or header";
      const size = root.style.fontSize;
      const text = stop.textContent;
      root.style.fontSize = "20px";
      stop.textContent = "Confirm Pay - WBL failed: FAILED_PRECONDITION fee amount is not match. ".repeat(4);
      const words = stop.getBoundingClientRect();
      const row = header.getBoundingClientRect();
      const next = header.nextElementSibling?.getBoundingClientRect();
      root.style.fontSize = size;
      stop.textContent = text;
      if (words.top < row.top || words.bottom > row.bottom) return "the sentence spills out of the header";
      if (next && next.top < row.bottom - 0.5) return "what follows the header starts under it";
      return null;
    });
    expect(spill).toBeNull();
  });

  it("givenTheNarrowestWindow_whenTheDrawerIsOpen_thenItsControlsFoldIntoAMenuAndNothingOverflows", async () => {
    const { width, height } = await browser.getWindowSize();
    try {
      await browser.setWindowSize(MIN_WINDOW.width, MIN_WINDOW.height);
      await settled();
      await $("#flow-run").click();
      await expect($("#flow-cancel")).toBeDisplayed();
      await expect($("#flow-drawer-more")).toBeDisplayed();
      await expect($("#flow-follow")).not.toBeExisting();
      expect(await drawerOverflow()).toEqual([]);
      await shoot("flow-drawer-narrow-running");
      await expect($("#flow-cancel")).not.toBeExisting({ wait: RUN_TIMEOUT_MS });
      await expect($("#flow-stop")).toHaveText(expect.stringContaining("Completed"));
      expect(await drawerOverflow()).toEqual([]);
      await $("#flow-drawer-more").click();
      await browser.waitUntil(
        async () => {
          const items: string[] = [];
          for (const item of await $$("[role=menuitem]")) items.push(await item.getText());
          return items.includes("Copy log");
        },
        { timeoutMsg: "the drawer's menu never offered Copy log" },
      );
      await browser.keys(Key.Escape);
      await shoot("flow-drawer-narrow-passed");
    } finally {
      await browser.setWindowSize(width, height);
    }
  });

  it("givenAFieldBeingTyped_whenTheFlowIsRunWithTheShortcut_thenTheFieldIsSavedFirst", async () => {
    // An earlier test may have left the outline open; the rail toggles it.
    if (!(await $("#flow-outline").isExisting())) await $("#flow-rail-outline").click();
    await $('[data-outline="st4rt001"]').click();
    if (!(await $("#flow-inspector").isExisting())) await $("#flow-rail-inspector").click();
    await expect($("#flow-inspector-title")).toHaveText("Start");
    await $("#flow-tab-config").click();
    const field = $("#flow-field-inputs input");
    await field.click();
    await browser.keys([Key.End, "x"]);
    await browser.keys([MOD, Key.Enter]);
    await browser.waitUntil(
      async () => {
        const op = ((await lastFlowEdit())?.ops as Record<string, unknown>[] | undefined)?.[0];
        return op?.op === "set-field" && op.node === "st4rt001" && JSON.stringify(op.value).includes('x"');
      },
      { timeoutMsg: "the field typed before Cmd+Enter was never saved" },
    );
    await expect($("#flow-cancel")).not.toBeExisting({ wait: RUN_TIMEOUT_MS });
    await expect($("#flow-stop")).toHaveText(expect.stringContaining("Completed"));
  });

  it("givenARunningFlow_whenItsTabIsClosed_thenTheRunIsCancelled", async () => {
    await $("#flow-run").click();
    await expect($("#flow-cancel")).toBeDisplayed();
    await closeAll();
    await $(`#sidebar-flows [data-flow="${FLOW_ID}"]`).click();
    await $("#flow-canvas").waitForExist();
    if (!(await $("#flow-drawer").isExisting())) await $("#flow-history").click();
    await $("#flow-drawer").waitForExist();
    await browser.waitUntil(async () => (await $("#flow-stop").getText()).includes("ancel"), {
      timeout: RUN_TIMEOUT_MS,
      timeoutMsg: "the run of a closed tab went on",
    });
  });

  it("givenAConditionBlock_whenACaseIsAdded_thenItsCardGrowsAnOutputBeforeDefault", async () => {
    await $("#flow-add-block").click();
    await $('#flow-blocks [data-kind="preman/condition@1"]').click();
    await browser.waitUntil(async () => (await $$("[data-node]").length) === NODES + 1, {
      timeoutMsg: "the Condition block never became a node",
    });
    const added = await browser.execute(
      () => document.querySelector<HTMLElement>('[data-node][aria-label="Condition"]')?.dataset.node ?? "",
    );
    expect(added).not.toBe("");
    await press(await header(added));
    await expect($("#flow-inspector-title")).toHaveText("Condition");
    await $("#flow-field-conditions").$("button=Add condition").click();
    await browser.waitUntil(async () => {
      const ops = (await lastFlowEdit())?.ops as Record<string, unknown>[] | undefined;
      return ops?.[0]?.op === "set-field" && (ops[0].path as string[])[0] === "conditions";
    });
    const outputs = () =>
      browser.execute(
        (id: string) =>
          [...document.querySelectorAll<HTMLElement>(`[data-node="${id}"] [data-side="output"]`)].map(
            (handle) => handle.dataset.port ?? "",
          ),
        added,
      );
    await browser.waitUntil(async () => (await outputs()).length === 2, {
      timeoutMsg: "the new case never grew an output",
    });
    const [first, last] = await outputs();
    expect(first).toMatch(/^conditions\|/);
    expect(last).toBe("default");
    await expect($("#flow-field-conditions [data-editor=typescript]")).toBeExisting();
    await shoot("flow-condition");
    for (let undo = 0; undo < 2; undo += 1) await $("#flow-undo").click();
    await browser.waitUntil(async () => (await $$("[data-node]").length) === NODES, {
      timeoutMsg: "undo never took the Condition block away",
    });
  });

  it("givenAForBlockDropped_whenItsListIsUnwired_thenItsCardSaysSoAndNoBannerMovesTheCanvas", async () => {
    const top = async () => (await $("#flow-canvas").getLocation()).y;
    const before = await top();
    await $("#flow-add-block").click();
    await $('#flow-blocks [data-kind="preman/for@1"]').click();
    await browser.waitUntil(async () => (await $$("[data-node]").length) === NODES + 1, {
      timeoutMsg: "the For block never became a node",
    });
    const added = await browser.execute(
      () => document.querySelector<HTMLElement>('[data-node][aria-label="For"]')?.dataset.node ?? "",
    );
    expect(added).not.toBe("");
    await expect($(`[data-node="${added}"] [data-missing="list"]`)).toHaveAttribute(
      "title",
      "Connect a list to run this block",
    );
    await expect($(`[data-problem="${added}"]`)).toBeExisting();
    await expect($("#flow-problems")).toHaveText("1 problem");
    expect(await textOf("#flow-editor")).not.toContain("cannot run");
    expect(await top()).toBe(before);
    await shoot("flow-problem-card");
  });

  it("givenTheProblemsChip_whenItsProblemIsPicked_thenTheBlockOpensInTheSidePanel", async () => {
    await $("#flow-problems").click();
    await expect($("#flow-problems-list")).toBeDisplayed();
    await expect($("#flow-problems-list")).toHaveText(expect.stringContaining("Connect a list to run this block"));
    await shoot("flow-problems-list");
    await $("#flow-problems-list [data-problem-row]").click();
    await expect($("#flow-problems-list")).not.toBeExisting();
    await expect($("#flow-inspector-title")).toHaveText("For");
    await expect($("#flow-inspector [data-problem-line]")).toHaveText("Connect a list to run this block");
    await shoot("flow-problem-inspector");
  });

  it("givenAProblemLeft_whenRunIsPressed_thenItsListOpensOverRunAndNoRunStarts", async () => {
    const said = async () => ((await $("#flow-stop").isExisting()) ? $("#flow-stop").getText() : "");
    const stop = await said();
    await $("#flow-run").click();
    await expect($("#flow-problems-list")).toBeDisplayed();
    await expect($("#flow-problems-list")).toHaveText(expect.stringContaining("Fix 1 problem to run"));
    await shoot("flow-problems-run");
    await browser.pause(500);
    await expect($("#flow-cancel")).not.toBeExisting();
    expect(await said()).toBe(stop);
    await browser.keys(Key.Escape);
    await expect($("#flow-problems-list")).not.toBeExisting();
    await $("#flow-undo").click();
    await browser.waitUntil(async () => (await $$("[data-node]").length) === NODES, {
      timeoutMsg: "undo never took the For block away",
    });
    await expect($("#flow-problems")).not.toBeExisting();
  });
});

/** The app's smallest window, `MIN_WIDTH` and `MIN_HEIGHT` in apps/desktop/src/window.rs. */
const MIN_WINDOW = { width: 900, height: 560 };

/**
 * What is wrong with the focus ring of `selector`, or `null`: the ring (outline box from its width
 * and offset) must sit inside the padding box of every ancestor that clips, and must not cross the
 * element's own text.
 *
 * The test window never holds the system's focus, so `:focus-visible` never matches in it and the
 * computed outline is the unfocused one. The ring is read instead from the style sheets: every
 * rule whose selector matches the element once `:focus-visible` is taken out, later rules winning,
 * as the cascade orders the base layer before the utilities.
 */
async function ringFault(selector: string): Promise<string | null> {
  return browser.execute((wanted: string) => {
    const element = document.querySelector<HTMLElement>(wanted);
    if (!element) return `${wanted} is missing`;
    const marker = ":focus-visible";
    const focus: { offset?: string; width?: string } = {};
    const read = (rules: CSSRuleList, parent: string | null) => {
      for (const rule of Array.from(rules)) {
        if (rule instanceof CSSStyleRule) {
          const own = rule.selectorText;
          const selectors = parent ? (own.includes("&") ? own.replaceAll("&", parent) : `${parent} ${own}`) : own;
          if (selectors.includes(marker)) {
            const matched = selectors.split(",").some((one) => {
              const bare = one.replaceAll(marker, "").trim() || "*";
              try {
                return element.matches(bare);
              } catch {
                return false;
              }
            });
            if (matched) {
              if (rule.style.outlineOffset) focus.offset = rule.style.outlineOffset;
              if (rule.style.outlineWidth) focus.width = rule.style.outlineWidth;
            }
          }
          if (rule.cssRules.length) read(rule.cssRules, selectors);
        } else if ("cssRules" in rule) {
          read((rule as CSSGroupingRule).cssRules, parent);
        }
      }
    };
    for (const sheet of Array.from(document.styleSheets)) {
      try {
        read(sheet.cssRules, null);
      } catch {
        // A sheet of another origin cannot be read; the page has none.
      }
    }
    if (focus.width === undefined) return `${wanted} has no focus ring`;
    // Lengths may be `calc()` or variables: an outline on a probe beside the element resolves them.
    const probe = document.createElement("span");
    probe.style.outlineStyle = "solid";
    probe.style.outlineWidth = focus.width;
    probe.style.outlineOffset = focus.offset ?? "0px";
    element.parentElement?.appendChild(probe);
    const resolved = getComputedStyle(probe);
    // CSS lengths are drawn at the scale of what holds them: the panel sits in the zoomed canvas.
    const scale = (of: HTMLElement) => of.getBoundingClientRect().width / (of.offsetWidth || 1);
    const offset = (parseFloat(resolved.outlineOffset) || 0) * scale(element);
    const width = (parseFloat(resolved.outlineWidth) || 0) * scale(element);
    probe.remove();
    const box = element.getBoundingClientRect();
    const outer = offset + width;
    const ring = {
      left: box.left - outer,
      top: box.top - outer,
      right: box.right + outer,
      bottom: box.bottom + outer,
    };
    const slack = 0.5;
    for (let up = element.parentElement; up; up = up.parentElement) {
      const clips = getComputedStyle(up);
      if (clips.overflowX === "visible" && clips.overflowY === "visible") continue;
      const edge = up.getBoundingClientRect();
      const drawn = scale(up);
      const inner = {
        left: edge.left + parseFloat(clips.borderLeftWidth) * drawn,
        top: edge.top + parseFloat(clips.borderTopWidth) * drawn,
        right: edge.right - parseFloat(clips.borderRightWidth) * drawn,
        bottom: edge.bottom - parseFloat(clips.borderBottomWidth) * drawn,
      };
      if (
        ring.left < inner.left - slack ||
        ring.top < inner.top - slack ||
        ring.right > inner.right + slack ||
        ring.bottom > inner.bottom + slack
      ) {
        return `${wanted}'s ring ${JSON.stringify(ring)} leaves ${up.id || up.className} ${JSON.stringify(inner)}`;
      }
    }
    const walker = document.createTreeWalker(element, NodeFilter.SHOW_TEXT);
    const range = document.createRange();
    for (let text = walker.nextNode(); text; text = walker.nextNode()) {
      if (!text.textContent?.trim()) continue;
      range.selectNodeContents(text);
      const words = range.getBoundingClientRect();
      // The ring's inner edge is `offset` out from the box (a negative offset draws inward), and
      // the text keeps a clear gap from it.
      const gap = 2 * scale(element);
      if (words.left < box.left - offset + gap || words.right > box.right + offset - gap) {
        return `${wanted}'s ring crosses its text`;
      }
    }
    return null;
  }, selector);
}

/**
 * What of the run drawer leaves its box: a header button not wholly inside the drawer, or any
 * element of it drawn above the drawer's top edge, over the canvas.
 */
async function drawerOverflow(): Promise<string[]> {
  return browser.execute(() => {
    const drawer = document.querySelector("#flow-drawer");
    if (!drawer) return ["no #flow-drawer"];
    const box = drawer.getBoundingClientRect();
    const name = (element: Element) =>
      element.id || element.getAttribute("aria-label") || element.textContent?.trim() || element.tagName;
    const out: string[] = [];
    for (const button of drawer.querySelectorAll("#flow-drawer-header button")) {
      const rect = button.getBoundingClientRect();
      if (rect.width === 0) continue;
      if (rect.left < box.left || rect.right > box.right || rect.top < box.top || rect.bottom > box.bottom) {
        out.push(`button ${name(button)} at ${rect.left}..${rect.right} outside ${box.left}..${box.right}`);
      }
    }
    for (const element of drawer.querySelectorAll("*")) {
      const rect = element.getBoundingClientRect();
      if (rect.height > 0 && rect.top < box.top - 0.5) out.push(`${name(element)} above the drawer`);
    }
    return out;
  });
}
