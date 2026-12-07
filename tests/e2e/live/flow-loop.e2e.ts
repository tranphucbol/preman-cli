import { cpSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createServer, type IncomingMessage, type Server, type ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { $, $$, browser, expect } from "@wdio/globals";
import { closeAll, closeSettings, pick, waitForTree } from "../support.js";

// A flow that loops, run by the real engine: a For over four ids sends Login once per id and a
// Collect gathers the four answers into one list for the Output. Login's url comes from Start,
// outside the loop, and is reused on every pass. The server answers each login a little late, so
// the passes spread along the timeline.
const HERE = dirname(fileURLToPath(import.meta.url));
const HTTP_FIXTURE = resolve(HERE, "..", "..", "fixtures", "http-ws", "postman");
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const FIXTURE_ROW_COUNT = 7;
const FLOW_ID = "postman/flows/loop.flow";
const FLOW_FILE = join(WORKSPACE, FLOW_ID);
const UNREACHABLE = "http://127.0.0.1:9";
const NODES = 6;
const PASSES = 4;
const ANSWER_DELAY_MS = 120;
const RUN_TIMEOUT_MS = 30_000;
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;

type Json = Record<string, unknown>;

function route(request: IncomingMessage, response: ServerResponse): void {
  request.resume();
  request.on("end", () => {
    const text = JSON.stringify({ reason_code: "SUCCESSFUL", data: { token: "jwt-123" } });
    setTimeout(() => {
      // Login's tests read the session cookie back.
      response.writeHead(200, {
        "content-type": "application/json",
        "content-length": Buffer.byteLength(text),
        "set-cookie": "sid=session-abc; Path=/",
      });
      response.end(text);
    }, ANSWER_DELAY_MS);
  });
}

function node(type: string, x: number, y: number, config: Json): Json {
  return { type, pos: { x, y }, config, ui: { data: {}, namedInputsExpanded: false } };
}

function wire(source: string, sourcePort: string, target: string, targetPort: string): Json {
  return { source, sourcePort, target, targetPort };
}

/** login-profile.flow, its Login sent once for each of four ids. */
function loopFlow(origin: string): string {
  const doc = JSON.parse(readFileSync(join(HTTP_FIXTURE, "flows", "login-profile.flow"), "utf8")) as {
    name: string;
    flow: { nodes: Record<string, Json>; connections: Record<string, Json>; io: Record<string, Json> };
  };
  const start = doc.flow.nodes.st4rt001;
  const login = doc.flow.nodes.l0gin001;
  login.pos = { x: 720, y: -162 };
  doc.name = "Loop";
  doc.flow.nodes = {
    st4rt001: start,
    v4lue001: node("preman/list@1", 0, -400, {
      items: [1, 2, 3, 4].map((n) => ({
        id: `n0000${n}00`,
        key: `item${n}`,
        type: "TYPE_NUMBER",
        kind: "number",
        value: `${n}`,
      })),
    }),
    f0r00001: node("preman/for@1", 360, -400, {}),
    l0gin001: login,
    c0llect1: node("preman/collect@1", 1120, -162, {}),
    "0utput01": node("ev/output@2", 1480, -162, {
      outputs: [{ id: "o0all001", key: "answers", typeDef: { type: "any" } }],
    }),
  };
  doc.flow.connections = {
    c0nn0001: wire("v4lue001", "value", "f0r00001", "list"),
    c0nn0002: wire("f0r00001", "item", "l0gin001", "@"),
    c0nn0003: wire("st4rt001", "output|in0url01", "l0gin001", "requestVariables|v0url001"),
    c0nn0004: wire("l0gin001", "success", "c0llect1", "item"),
    c0nn0005: wire("c0llect1", "list", "0utput01", "outputs|o0all001"),
  };
  doc.flow.io = {
    in0url01: doc.flow.io.in0url01,
    in0usr01: doc.flow.io.in0usr01,
    o0all001: { type: "output", name: "answers", typeDef: { type: "any" } },
  };
  // The first match is the admin scenario's.
  return JSON.stringify(doc, null, "\t").replace(`"value": "${UNREACHABLE}"`, `"value": "${origin}"`);
}

async function shoot(name: string): Promise<void> {
  if (!SCREENSHOT_DIR) return;
  mkdirSync(SCREENSHOT_DIR, { recursive: true });
  await browser.saveScreenshot(join(SCREENSHOT_DIR, `${name}.png`));
}

async function state(id: string): Promise<string> {
  return (await $(`#flow-canvas [data-node="${id}"]`).getAttribute("data-state")) ?? "";
}

/** A press on a node's header, as a pointer: the canvas reads pointer gestures, not clicks. */
async function pressHeader(id: string): Promise<void> {
  const at = await browser.execute((node) => {
    const rect = document.querySelector(`[data-node="${node}"]`)!.getBoundingClientRect();
    return { x: Math.round(rect.left + rect.width / 2), y: Math.round(rect.top + 4) };
  }, id);
  await browser.action("pointer").move(at).pause(100).down().up().perform();
}

describe("a flow that loops, run by the real engine", () => {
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
    writeFileSync(FLOW_FILE, loopFlow(origin));
    await $(`[data-flow="${FLOW_ID}"]`).waitForExist({ timeoutMsg: "the loop flow never reached the Flows section" });
  });

  after(async () => {
    await closeAll();
    await new Promise<void>((done) => server.close(() => done()));
  });

  it("givenFourIds_whenRun_thenLoginShowsItsLastPassAndCollectGathersFourItems", async () => {
    await $(`[data-flow="${FLOW_ID}"]`).click();
    await expect($$("#flow-canvas [data-node]")).toBeElementsArrayOfSize(NODES);
    await pick("#environment-select", "QC");
    await $("#flow-run-options").click();
    await pick("#flow-scenario", "sc0admin");
    await $("#flow-run-options").click();
    await $("#flow-run").click();
    await browser.waitUntil(async () => (await $("#flow-stop").getText()).startsWith("Completed"), {
      timeout: RUN_TIMEOUT_MS,
      timeoutMsg: "the run never completed",
    });
    expect(await state("l0gin001")).toBe("done");
    expect(await state("0utput01")).toBe("done");
    await expect($('[data-pass="l0gin001"]')).toHaveText(`${PASSES}/${PASSES}`);
    await expect($('[data-gathered="c0llect1"]')).toHaveText(`${PASSES} items`);
    await shoot("flow-loop-run");
  });

  it("givenTheRun_whenLoginsPassPickerSteps_thenItShowsAnEarlierPass", async () => {
    await pressHeader("l0gin001");
    await expect($("#flow-io-pass")).toHaveText(`${PASSES} of ${PASSES}`);
    await $("#flow-io-pass-previous").click();
    await expect($("#flow-io-pass")).toHaveText(`${PASSES - 1} of ${PASSES}`);
    await expect($('[data-pass="l0gin001"]')).toHaveText(`${PASSES - 1}/${PASSES}`);
    await shoot("flow-loop-pass");
    await $("#flow-io-pass-next").click();
    await expect($("#flow-io-pass")).toHaveText(`${PASSES} of ${PASSES}`);
    await browser.keys("Escape");
    if (await $("#flow-unscrub").isExisting()) await $("#flow-unscrub").click();
  });

  it("givenTheLog_whenAPassIsOpened_thenItsFiringsFollowIt", async () => {
    await $("#flow-view-log").click();
    await expect($$("#flow-log [data-log-pass]")).toBeElementsArrayOfSize(PASSES);
    const first = $("#flow-log [data-log-pass]");
    await expect(first).toHaveAttribute("aria-expanded", "false");
    // A pass holds Login's firing; folded, none of Login's rows show.
    const loginRows = () =>
      browser.execute(
        () =>
          [...document.querySelectorAll("#flow-log [data-seq]")].filter((row) => row.textContent?.includes("Login"))
            .length,
      );
    expect(await loginRows()).toBe(0);
    await first.click();
    await expect(first).toHaveAttribute("aria-expanded", "true");
    await browser.waitUntil(async () => (await loginRows()) === 1, {
      timeoutMsg: "the opened pass never showed Login's firing",
    });
    await shoot("flow-loop-log");
  });

  it("givenTheTimeline_whenShown_thenLoginsLoopIsOneLaneWithATickPerPass", async () => {
    await $("#flow-view-timeline").click();
    await expect($('[data-lane="l0gin001"]')).toHaveAttribute("data-ticks", String(PASSES));
    // One bar spans the four passes: wider than any one of them could be on a lane this wide.
    await browser.waitUntil(
      () =>
        browser.execute(() => {
          const lane = document.querySelector('[data-lane="l0gin001"]')!;
          const bar = lane.querySelector("span")!;
          return bar.getBoundingClientRect().width > lane.getBoundingClientRect().width / 2;
        }),
      { timeoutMsg: "Login's loop never drew as one bar across its passes" },
    );
    await shoot("flow-loop-timeline");
  });
});
