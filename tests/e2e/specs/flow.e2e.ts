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
const EDGES = 6;
const REQUEST_KIND = "task/http-request@2";
const DENIED_ID = "postman/collections/admin/Denied.request.yaml";
/** The recorded run plays an event every 40 ms; a cancel sent right away lands before its end. */
const RUN_TIMEOUT_MS = 10_000;
const DRAG_STEP_MS = 60;
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;

type Point = { x: number; y: number };

/** The centre of the first element `selector` names, in viewport pixels. */
async function centre(selector: string): Promise<Point> {
  await expect($(selector)).toBeExisting();
  return browser.execute((target: string) => {
    const element = document.querySelector(target);
    if (!element) throw new Error(`no ${target}`);
    const rect = element.getBoundingClientRect();
    return { x: Math.round(rect.left + rect.width / 2), y: Math.round(rect.top + rect.height / 2) };
  }, selector);
}

/** Where a node's header is: a press there grabs the node, not one of its ports. */
async function header(node: string): Promise<Point> {
  return browser.execute((id: string) => {
    const element = document.querySelector(`[data-node="${id}"]`);
    if (!element) throw new Error(`no node ${id}`);
    const rect = element.getBoundingClientRect();
    return { x: Math.round(rect.left + rect.width / 2), y: Math.round(rect.top + 8) };
  }, node);
}

/** A point halfway along a connection's line, where a press selects it. */
async function onEdge(id: string): Promise<Point> {
  await expect($(`[data-edge-hit="${id}"]`)).toBeExisting();
  return browser.execute((edge: string) => {
    const path = document.querySelector<SVGPathElement>(`[data-edge-hit="${edge}"]`);
    const matrix = path?.getScreenCTM();
    if (!path || !matrix) throw new Error(`no edge ${edge}`);
    const point = path.getPointAtLength(path.getTotalLength() / 2).matrixTransform(matrix);
    return { x: Math.round(point.x), y: Math.round(point.y) };
  }, id);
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

async function shoot(name: string): Promise<void> {
  if (!SCREENSHOT_DIR) return;
  mkdirSync(SCREENSHOT_DIR, { recursive: true });
  await browser.saveScreenshot(join(SCREENSHOT_DIR, `${name}.png`));
}

describe("the flow canvas", () => {
  before(async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    await loadSample("flows", FLOWS_NODES);
    await closeAll();
  });

  after(async () => {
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
    expect(await $$("#flow-palette [data-kind]").length).toBeGreaterThan(0);
    await shoot("flow-build");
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
    await shoot("flow-passed");
  });

  it("givenALogRow_whenSelected_thenTheDetailShowsItsFiringAndItsLineage", async () => {
    const login = await $$("#flow-log [data-seq]").find(async (each) => (await each.getText()).includes("Profile"));
    if (!login) throw new Error("no Profile row in the log");
    await login.click();
    await expect($("#flow-detail [data-firing]")).toBeDisplayed();
    await expect($("#flow-tab-last-run")).toHaveAttribute("aria-selected", "true");
    await $("#flow-detail #flow-lineage").click();
    await browser.waitUntil(async () => (await $$("path[data-edge].stroke-accent").length) > 0, {
      timeoutMsg: "the lineage never lit a connection",
    });
    await shoot("flow-lineage");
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
});
