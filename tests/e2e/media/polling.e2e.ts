import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { $, $$, browser, expect } from "@wdio/globals";

import { closeAll } from "../support.js";
import { ORIGIN_ENV } from "./origin.js";
import { clickAtVisibly, clickVisibly, pause, pressVisibly, scene } from "./record.js";
import { ready } from "./steps.js";

// A polling loop: the order's status is asked again after a wait until it reads paid. The scene
// writes the flow into the scene workspace itself, so the other scenes' sidebar stays as filmed.
const HERE = dirname(fileURLToPath(import.meta.url));
const LOGIN_PROFILE = resolve(HERE, "..", "..", "fixtures", "http-ws", "postman", "flows", "login-profile.flow");
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const ORIGIN = process.env[ORIGIN_ENV] ?? "";
const FLOW_ID = "postman/flows/order-status.flow";
const FLOW_ROW = `[data-flow="${FLOW_ID}"]`;
const NODES = 5;
const POLL = '[data-node="p0ll0001"]';
const WAIT_MS = 700;
const EARLIER_PASSES = 3;
const RUN_TIMEOUT_MS = 30_000;
/** Inside the header band, clear of the request box a press in the middle would open. */
const HEADER_DOWN = 20;

type Json = Record<string, unknown>;

function node(type: string, x: number, y: number, config: Json): Json {
  return { type, pos: { x, y }, config, ui: { data: {}, namedInputsExpanded: false } };
}

function wire(source: string, sourcePort: string, target: string, targetPort: string): Json {
  return { source, sourcePort, target, targetPort };
}

/** login-profile.flow's file, holding a status request on a cycle through a Condition and a Delay. */
function pollingFlow(): string {
  const doc = JSON.parse(readFileSync(LOGIN_PROFILE, "utf8")) as {
    name: string;
    flow: {
      nodes: Record<string, Json>;
      connections: Record<string, Json>;
      io: Record<string, Json>;
      scenarios: unknown;
    };
  };
  const poll = doc.flow.nodes.l0gin001 as { pos: Json; config: { element: Json } };
  poll.pos = { x: 380, y: 0 };
  poll.config.element = {
    name: "Echo Get Body",
    method: "GET",
    path: "postman/collections/admin/Echo Get Body.request.yaml",
  };
  doc.name = "Order status";
  doc.flow.nodes = {
    v4lue001: node("TYPE_STRING", 0, 0, { value: `${ORIGIN}/orders/42` }),
    p0ll0001: poll,
    c0nd0001: node("preman/condition@1", 780, 0, {
      language: "ts",
      conditions: [{ id: "c0paid01", title: "Paid", expression: 'data.body.status === "paid"' }],
      variables: [],
    }),
    d3lay001: node("preman/delay@1", 580, 340, { ms: WAIT_MS }),
    "0utput01": node("ev/output@2", 1180, -40, {
      outputs: [{ id: "o0ordr01", key: "order", typeDef: { type: "any" } }],
    }),
  };
  doc.flow.connections = {
    c0nn0001: wire("v4lue001", "value", "p0ll0001", "requestVariables|v0url001"),
    c0nn0002: wire("v4lue001", "value", "p0ll0001", "@"),
    c0nn0003: wire("p0ll0001", "success", "c0nd0001", "data"),
    c0nn0004: wire("c0nd0001", "conditions|c0paid01", "0utput01", "outputs|o0ordr01"),
    c0nn0005: wire("c0nd0001", "default", "d3lay001", "in"),
    c0nn0006: wire("d3lay001", "out", "p0ll0001", "@"),
  };
  doc.flow.io = { o0ordr01: { type: "output", name: "order", typeDef: { type: "any" } } };
  doc.flow.scenarios = {};
  return JSON.stringify(doc, null, "\t");
}

async function header(selector: string): Promise<{ x: number; y: number }> {
  const at = await $(selector).getLocation();
  const size = await $(selector).getSize();
  return { x: Math.round(at.x + size.width / 2), y: Math.round(at.y + HEADER_DOWN) };
}

describe("the README's media", () => {
  it("polling", async () => {
    await scene("polling", {
      async setup() {
        await ready();
        const flows = join(WORKSPACE, "postman", "flows");
        mkdirSync(flows, { recursive: true });
        writeFileSync(join(WORKSPACE, FLOW_ID), pollingFlow());
        await $(FLOW_ROW).waitForExist({ timeoutMsg: "the polling flow never reached the Flows section" });
        await closeAll();
      },
      async run() {
        await clickVisibly(FLOW_ROW);
        await expect($$("#flow-canvas [data-node]")).toBeElementsArrayOfSize(NODES);
        await pause();
        // The canvas gets the sidebar's width; it fits the flow again until a hand pans it.
        await pressVisibly("Mod+B");
        await pause();
        await clickVisibly("#flow-run");
        await browser.waitUntil(async () => (await $("#flow-stop").getText()).startsWith("Completed"), {
          timeout: RUN_TIMEOUT_MS,
          timeoutMsg: "the polling flow never completed",
        });
        await pause();
        // The run drawer opens when the run ends and takes the canvas's lower part, pushing the
        // cards out of the top; fitting again brings the whole cycle back before a card is picked.
        await clickVisibly("#flow-fit");
        await pause();
        const poll = await header(POLL);
        await clickAtVisibly(poll.x, poll.y);
        await expect($("#flow-io-panel")).toBeDisplayed();
        // The side panel opened with the selection; the Output panel under the card is the story.
        await clickVisibly("#flow-rail-inspector");
        await clickVisibly("#flow-io-output");
        await pause(1_000);
        for (let step = 0; step < EARLIER_PASSES; step += 1) {
          await clickVisibly("#flow-io-pass-previous");
          await pause(700);
        }
        await pause();
        await clickVisibly("#flow-view-timeline");
        await pause(1_500);
      },
    });
  });
});
