import { cpSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createServer, type IncomingMessage, type Server, type ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { $, $$, browser, expect } from "@wdio/globals";
import { closeAll, closeSettings, pick, waitForTree } from "../support.js";

// A flow that branches on what a request answered, run by the real engine: Login's answer goes
// into an If, whose Then feeds an Evaluate with a test and whose Else feeds an Output of its own.
// The server says the order is paid, so Then runs and everything on Else is skipped; the answer
// has no refund, so a Validate beside them sends it out of Fail. The flow is
// built from the HTTP fixture's login-profile.flow, its Profile, Viewer and wires taken out.
const HERE = dirname(fileURLToPath(import.meta.url));
const HTTP_FIXTURE = resolve(HERE, "..", "..", "fixtures", "http-ws", "postman");
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const FIXTURE_ROW_COUNT = 7;
const FLOW_ID = "postman/flows/logic.flow";
const FLOW_FILE = join(WORKSPACE, FLOW_ID);
const UNREACHABLE = "http://127.0.0.1:9";
const NODES = 9;
const RUN_TIMEOUT_MS = 30_000;
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;
const PAID = "paid";
const TEST_NAME = "the order is paid";
const SCRIPT = [
  "const status: string = order.body.status;",
  `pm.test("${TEST_NAME}", () => pm.expect(status).to.equal("${PAID}"));`,
  "status",
].join("\n");
// Login's answer has no refund, so Validate sends it out of Fail.
const SCHEMA = {
  type: "object",
  properties: { body: { type: "object", required: ["refund_id"] }, status: { type: "integer" } },
  required: ["body"],
};
const MISSING_REFUND = '/body: "refund_id" is a required property';
const EXAMPLE = '{"refund_id":"r-1","amount":5}';

type Json = Record<string, unknown>;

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
      reply(response, 200, { reason_code: "SUCCESSFUL", status: PAID, data: { token: "jwt-123" } });
    } else {
      reply(response, 404, { return_code: "NOT_FOUND" });
    }
  });
}

function node(type: string, x: number, y: number, config: Json): Json {
  return { type, pos: { x, y }, config, ui: { data: {}, namedInputsExpanded: false } };
}

function wire(source: string, sourcePort: string, target: string, targetPort: string): Json {
  return { source, sourcePort, target, targetPort };
}

function output(id: string, key: string): Json {
  return { outputs: [{ id, key, typeDef: { type: "any" } }] };
}

/** login-profile.flow, its Login branching on `status`. */
function logicFlow(origin: string): string {
  const doc = JSON.parse(readFileSync(join(HTTP_FIXTURE, "flows", "login-profile.flow"), "utf8")) as {
    name: string;
    flow: { nodes: Record<string, Json>; connections: Record<string, Json>; io: Record<string, Json> };
  };
  const start = doc.flow.nodes.st4rt001;
  const login = doc.flow.nodes.l0gin001;
  doc.name = "Logic";
  doc.flow.nodes = {
    st4rt001: start,
    l0gin001: login,
    "1f000001": node("preman/if@1", 720, -162, {
      language: "ts",
      expression: `data.body.status === "${PAID}"`,
      variables: [],
    }),
    "3val0001": node("logic/manipulate@1", 1120, -304, {
      language: "ts",
      tscript: SCRIPT,
      query: "",
      variables: [{ id: "v0ord001", type: "value/reference@2", kind: "reference", value: "", key: "order" }],
    }),
    c0nd0001: node("preman/condition@1", 720, 120, {
      language: "ts",
      conditions: [
        { id: "c0paid01", title: "Paid", expression: `data.body.status === "${PAID}"` },
        { id: "c0rfnd01", title: "Refunded", expression: 'data.body.status === "refunded"' },
      ],
      variables: [],
    }),
    "0utput01": node("ev/output@2", 1520, -304, output("o0paid01", "paid")),
    "0utput02": node("ev/output@2", 1120, 40, output("o0late01", "late")),
    v4lid001: node("preman/validate@1", 720, 420, { schema: SCHEMA }),
    "0utput03": node("ev/output@2", 1120, 420, output("o0rfsd01", "refused")),
  };
  doc.flow.connections = {
    c0nn0001: wire("st4rt001", "output|in0url01", "l0gin001", "requestVariables|v0url001"),
    c0nn0002: wire("l0gin001", "success", "1f000001", "data"),
    c0nn0003: wire("1f000001", "then", "3val0001", "variables|v0ord001"),
    c0nn0004: wire("3val0001", "out", "0utput01", "outputs|o0paid01"),
    c0nn0005: wire("1f000001", "else", "0utput02", "outputs|o0late01"),
    c0nn0006: wire("l0gin001", "success", "c0nd0001", "data"),
    c0nn0007: wire("l0gin001", "success", "v4lid001", "data"),
    c0nn0008: wire("v4lid001", "fail", "0utput03", "outputs|o0rfsd01"),
  };
  doc.flow.io = {
    in0url01: doc.flow.io.in0url01,
    in0usr01: doc.flow.io.in0usr01,
    o0paid01: { type: "output", name: "paid", typeDef: { type: "any" } },
    o0late01: { type: "output", name: "late", typeDef: { type: "any" } },
    o0rfsd01: { type: "output", name: "refused", typeDef: { type: "any" } },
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

/**
 * Pans the canvas with the wheel until the card that holds `selector` sits near its top, centred:
 * Fit keeps the cards readable, so a flow this wide runs off the canvas's far edge.
 */
async function inView(selector: string): Promise<void> {
  await browser.execute((target) => {
    const canvas = document.querySelector<HTMLElement>("#flow-canvas")!;
    const box = canvas.getBoundingClientRect();
    const card = document.querySelector(target)!.closest("[data-node]")!.getBoundingClientRect();
    const deltaX = card.left + card.width / 2 - (box.left + box.width / 2);
    const deltaY = card.top - (box.top + 48);
    canvas.dispatchEvent(new WheelEvent("wheel", { deltaX, deltaY, bubbles: true, cancelable: true }));
  }, selector);
}

/** A press on a node's header, as a pointer: the canvas reads pointer gestures, not clicks. */
async function pressHeader(id: string): Promise<void> {
  await inView(`[data-node="${id}"]`);
  const at = await browser.execute((node) => {
    const rect = document.querySelector(`[data-node="${node}"]`)!.getBoundingClientRect();
    return { x: Math.round(rect.left + rect.width / 2), y: Math.round(rect.top + 4) };
  }, id);
  await browser.action("pointer").move(at).down().up().perform();
}

/** A press on what `selector` finds, once a scroll the last press started has stopped moving it. */
async function pressWhenStill(selector: string): Promise<void> {
  const centre = () =>
    browser.execute((target) => {
      const rect = document.querySelector(target)!.getBoundingClientRect();
      return { x: Math.round(rect.left + rect.width / 2), y: Math.round(rect.top + rect.height / 2) };
    }, selector);
  let at = await centre();
  await browser.waitUntil(async () => {
    const now = await centre();
    const still = now.x === at.x && now.y === at.y;
    at = now;
    return still;
  });
  await browser.action("pointer").move(at).pause(100).down().up().perform();
}

/**
 * Presses what `selector` finds until the side panel inspects `title`: a press that lands while
 * the canvas is still settling from the last one selects nothing, so it is tried again.
 */
async function openInSidePanel(selector: string, title: string): Promise<void> {
  await inView(selector);
  await browser.waitUntil(
    async () => {
      const shown = $("#flow-inspector-title");
      if ((await shown.isExisting()) && (await shown.getText()) === title) return true;
      await pressWhenStill(selector);
      return false;
    },
    { interval: 500, timeoutMsg: `the side panel never opened ${title}` },
  );
}

describe("a flow that branches, run by the real engine", () => {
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
    writeFileSync(FLOW_FILE, logicFlow(origin));
    await $(`[data-flow="${FLOW_ID}"]`).waitForExist({ timeoutMsg: "the logic flow never reached the Flows section" });
  });

  after(async () => {
    await closeAll();
    await new Promise<void>((done) => server.close(() => done()));
  });

  it("givenAPaidOrder_whenRun_thenThenIsTakenAndElseIsSkipped", async () => {
    await $(`[data-flow="${FLOW_ID}"]`).click();
    await expect($$("#flow-canvas [data-node]")).toBeElementsArrayOfSize(NODES);
    await expect($('[data-code="3val0001"]')).toHaveText(expect.stringContaining("order.body.status"));
    await expect($('[data-node="3val0001"] [data-mode]')).toHaveText("TypeScript");
    await pick("#environment-select", "QC");
    await $("#flow-run-options").click();
    await pick("#flow-scenario", "sc0admin");
    await $("#flow-run-options").click();
    await $("#flow-run").click();
    await browser.waitUntil(async () => (await $("#flow-stop").getText()).startsWith("Completed"), {
      timeout: RUN_TIMEOUT_MS,
      timeoutMsg: "the run never completed",
    });
    expect(await state("1f000001")).toBe("done");
    expect(await state("3val0001")).toBe("done");
    expect(await state("0utput01")).toBe("done");
    expect(await state("0utput02")).toBe("skipped");
    expect(await state("c0nd0001")).toBe("done");
    await expect($('[data-node="c0nd0001"] [data-case="conditions|c0rfnd01"]')).toHaveText(
      'data.body.status === "refunded"',
    );
    await expect($('[data-skipped="0utput02"]')).toHaveAttribute("title", "Skipped: If did not take Else");
    await expect($('[data-node="3val0001"] [data-mode]')).not.toBeExisting();
    await shoot("flow-logic-branch");
  });

  it("givenTheRun_whenEvaluatesOutputIsOpened_thenItsTestsAreThere", async () => {
    await pressHeader("3val0001");
    await expect($("#flow-io-panel")).toBeExisting();
    await $("#flow-io-output").click();
    const panel = () => browser.execute(() => document.querySelector("#flow-io-panel")?.textContent ?? "");
    await browser.waitUntil(async () => (await panel()).includes(TEST_NAME), {
      timeoutMsg: "the Output panel never showed Evaluate's tests",
    });
    expect(await panel()).toContain(PAID);
    await shoot("flow-logic-tests");
    await browser.keys("Escape");
  });

  it("givenEvaluate_whenItsScriptIsPressed_thenTheSidePanelOpensItInTheCodeEditor", async () => {
    await expect($("#flow-io-panel")).not.toBeExisting();
    await openInSidePanel('[data-code="3val0001"]', "Evaluate");
    await expect($("#flow-field-tscript [data-editor=typescript]")).toBeExisting();
    await expect($("#flow-field-tscript")).toHaveText(expect.stringContaining(TEST_NAME));
    await shoot("flow-logic-script");
  });

  it("givenAnAnswerWithoutARefund_whenValidated_thenFailCarriesTheMissingKey", async () => {
    expect(await state("v4lid001")).toBe("done");
    expect(await state("0utput03")).toBe("done");
    await expect($('[data-node="v4lid001"] [data-schema-key="body"]')).toHaveText(expect.stringContaining("object"));
    await expect($('[data-node="v4lid001"] [data-schema-key="status?"]')).toHaveText(
      expect.stringContaining("integer"),
    );
    await expect($('[data-node="0utput03"] [data-validation] li')).toHaveText(MISSING_REFUND);
    await shoot("flow-validate-fail");
  });

  it("givenValidate_whenASchemaIsGeneratedFromAnExample_thenTheCardListsItsKeys", async () => {
    // The run's drawer covers Validate: close it and fit the flow in what is left.
    await $("#flow-drawer-close").click();
    await $("#flow-fit").click();
    await openInSidePanel('[data-schema="v4lid001"]', "Validate");
    await expect($("#flow-field-schema [data-editor=json]")).toBeExisting();
    await $("#flow-field-schema-example .cm-content").click();
    for (const key of EXAMPLE) await browser.keys(key);
    await expect($("#flow-field-schema-example .cm-content")).toHaveText(EXAMPLE);
    await $("#flow-field-schema-generate").click();
    await expect($('[data-node="v4lid001"] [data-schema-key="refund_id"]')).toHaveText(
      expect.stringContaining("string"),
    );
    await expect($('[data-node="v4lid001"] [data-schema-key="amount"]')).toHaveText(expect.stringContaining("integer"));
    await browser.waitUntil(() => readFileSync(FLOW_FILE, "utf8").includes('"refund_id"'), {
      timeoutMsg: "the generated schema never reached the flow file",
    });
    await shoot("flow-validate-schema");
  });

  it("givenEvaluate_whenSwitchedToFql_thenItsQueryEditorOffersTheFunctionMenu", async () => {
    // Validate's inspector covers Evaluate: a press on bare canvas closes it, then fit the flow.
    const bare = await browser.execute(() => {
      const rect = document.querySelector("#flow-canvas")!.getBoundingClientRect();
      return { x: Math.round(rect.left + 12), y: Math.round(rect.bottom - 12) };
    });
    await browser.action("pointer").move(bare).down().up().perform();
    await expect($("#flow-inspector")).not.toBeExisting();
    await $("#flow-fit").click();
    await openInSidePanel('[data-code="3val0001"]', "Evaluate");
    await pick("#flow-field-language", "fql");
    await expect($("#flow-field-query [data-editor=fql]")).toBeExisting();
    await $("#flow-field-query .cm-content").click();
    for (const key of "$sum") await browser.keys(key);
    await expect($(".cm-tooltip-autocomplete")).toHaveText(expect.stringContaining("$sum"));
    await shoot("flow-fql-menu");
    // The menu ignores a key that comes in the first moments after it opened.
    await browser.pause(200);
    await browser.keys("Enter");
    await expect($("#flow-field-query .cm-content")).toHaveText(expect.stringContaining("$sum(array)"));
    await browser.waitUntil(() => readFileSync(FLOW_FILE, "utf8").includes('"language": "fql"'), {
      timeoutMsg: "the language never reached the flow file",
    });
  });
});
