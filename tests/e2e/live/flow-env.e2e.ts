import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createServer, type IncomingMessage, type Server, type ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";
import { join } from "node:path";

import { $, browser, expect } from "@wdio/globals";
import { closeAll, closeSettings, pick, waitForTree } from "../support.js";

// A request block's scripts and the environment file, run by the real engine (record 114). Save
// Order's script sets order_no from its answer; Send Order sends whatever order_no the run's
// environment holds. With "Allow scripts to update environment variables" off the file keeps
// o-old and Send Order sends it; turned on in the side panel, the file and Send Order get o-42.
// Left to inherit, the block takes the flow's say, then the workspace's, both kept in
// .postman/preman.yaml and set in Flow settings (record 115).
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const FIXTURE_ROW_COUNT = 7;
const FLOW_ID = "postman/flows/env.flow";
const FLOW_FILE = join(WORKSPACE, FLOW_ID);
const ENVIRONMENT_FILE = join(WORKSPACE, "postman", "environments", "QC.environment.yaml");
const SAVE = "s4ve0001";
const SEND = "s3nd0001";
const OUTPUT = "0utput01";
const OLD_ORDER = "o-old";
const NEW_ORDER = "o-42";
const PREMAN_YAML = join(WORKSPACE, ".postman", "preman.yaml");
const INHERIT = "flow-field-scriptsModifyEnvVars-inherit";
const FROM = "flow-field-scriptsModifyEnvVars-from";
const RUN_TIMEOUT_MS = 30_000;
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;

const SAVE_REQUEST = `$kind: http-request
name: Save Order
url: "{{http_url}}/echo?order=${NEW_ORDER}"
method: GET
scripts:
  - type: afterResponse
    language: text/javascript
    code: |-
      pm.environment.set("order_no", pm.response.json().query.order);
order: 50
`;
const SEND_REQUEST = `$kind: http-request
name: Send Order
url: "{{http_url}}/echo?order={{order_no}}"
method: GET
order: 60
`;

type Json = Record<string, unknown>;

function route(request: IncomingMessage, response: ServerResponse): void {
  request.resume();
  request.on("end", () => {
    const url = new URL(request.url ?? "/", "http://localhost");
    const text = JSON.stringify({ query: Object.fromEntries(url.searchParams) });
    response.writeHead(200, { "content-type": "application/json", "content-length": Buffer.byteLength(text) });
    response.end(text);
  });
}

function environment(origin: string): string {
  return `name: QC
values:
  - key: http_url
    value: '${origin}'
  - key: order_no
    value: ${OLD_ORDER}
`;
}

function requestNode(name: string, x: number): Json {
  return {
    type: "task/http-request@2",
    pos: { x, y: 0 },
    config: {
      element: { name, method: "GET", path: `postman/collections/orders/${name}.request.yaml` },
      environment: "",
      parseBody: "auto",
      requestVariables: [],
      scriptsModifyEnvVars: false,
      trackGlobalEnvironment: true,
      ignoreTestResults: false,
    },
    ui: { data: {}, namedInputsExpanded: false },
  };
}

function envFlow(): string {
  return JSON.stringify(
    {
      version: 1,
      name: "Env",
      flow: {
        nodes: {
          [SAVE]: requestNode("Save Order", 0),
          [SEND]: requestNode("Send Order", 420),
          [OUTPUT]: {
            type: "ev/output@2",
            pos: { x: 840, y: 0 },
            config: { outputs: [{ id: "o0snt001", key: "sent", typeDef: { type: "any" } }] },
            ui: { data: {}, namedInputsExpanded: false },
          },
        },
        connections: {
          c0nn0001: { source: SAVE, sourcePort: "success", target: SEND, targetPort: "@" },
          c0nn0002: { source: SEND, sourcePort: "success", target: OUTPUT, targetPort: "outputs|o0snt001" },
        },
        io: { o0snt001: { type: "output", name: "sent", typeDef: { type: "any" } } },
      },
    },
    null,
    "\t",
  );
}

async function shoot(name: string): Promise<void> {
  if (!SCREENSHOT_DIR) return;
  mkdirSync(SCREENSHOT_DIR, { recursive: true });
  await browser.saveScreenshot(join(SCREENSHOT_DIR, `${name}.png`));
}

/** Keeps the environment file beside the screenshots, to show it before and after. */
function keep(name: string): void {
  if (!SCREENSHOT_DIR) return;
  mkdirSync(SCREENSHOT_DIR, { recursive: true });
  writeFileSync(join(SCREENSHOT_DIR, `${name}.environment.yaml`), readFileSync(ENVIRONMENT_FILE));
}

/** Keeps .postman/preman.yaml beside the screenshots, to show where each say was written. */
function keepSettings(name: string): void {
  if (!SCREENSHOT_DIR) return;
  writeFileSync(join(SCREENSHOT_DIR, `${name}.preman.yaml`), readFileSync(PREMAN_YAML));
}

/** A press on a node's header, as a pointer: the canvas reads pointer gestures, not clicks. */
async function pressHeader(id: string): Promise<void> {
  const at = await browser.execute((node) => {
    const rect = document.querySelector(`[data-node="${node}"]`)!.getBoundingClientRect();
    return { x: Math.round(rect.left + rect.width / 2), y: Math.round(rect.top + 4) };
  }, id);
  await browser.action("pointer").move(at).pause(100).down().up().perform();
}

async function run(): Promise<void> {
  await $("#flow-run").click();
  await browser.waitUntil(async () => (await $("#flow-stop").getText()).startsWith("Completed"), {
    timeout: RUN_TIMEOUT_MS,
    timeoutMsg: "the run never completed",
  });
}

describe("a request block's scripts and the environment file, run by the real engine", () => {
  let server: Server;
  let before_run = "";

  before(async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    server = createServer(route);
    await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
    const origin = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
    const postman = join(WORKSPACE, "postman");
    mkdirSync(join(postman, "collections", "orders"), { recursive: true });
    writeFileSync(join(postman, "collections", "orders", "Save Order.request.yaml"), SAVE_REQUEST);
    writeFileSync(join(postman, "collections", "orders", "Send Order.request.yaml"), SEND_REQUEST);
    mkdirSync(join(postman, "environments"), { recursive: true });
    writeFileSync(ENVIRONMENT_FILE, environment(origin));
    before_run = readFileSync(ENVIRONMENT_FILE, "utf8");
    keep("before");
    mkdirSync(join(postman, "flows"), { recursive: true });
    writeFileSync(FLOW_FILE, envFlow());
    await $(`[data-flow="${FLOW_ID}"]`).waitForExist({ timeoutMsg: "the env flow never reached the Flows section" });
  });

  after(async () => {
    await closeAll();
    await new Promise<void>((done) => server.close(() => done()));
  });

  it("givenTheSettingOff_whenRun_thenTheEnvironmentFileIsUntouchedAndSendOrderSendsTheOldValue", async () => {
    await $(`[data-flow="${FLOW_ID}"]`).click();
    await pick("#environment-select", "QC");
    await run();
    await $(`#flow-canvas [data-node="${OUTPUT}"]`).waitForExist();
    await browser.waitUntil(
      async () => (await $(`#flow-canvas [data-node="${OUTPUT}"]`).getText()).includes(OLD_ORDER),
      {
        timeoutMsg: "Send Order never sent the old order",
      },
    );
    expect(readFileSync(ENVIRONMENT_FILE, "utf8")).toBe(before_run);
    keep("after-off");
    await shoot("flow-env-off");
  });

  it("givenTheSettingTurnedOnInTheSidePanel_whenRun_thenTheFileAndSendOrderGetTheNewValue", async () => {
    await pressHeader(SAVE);
    await expect($("#flow-inspector-title")).toHaveText("Save Order");
    if ((await $("#flow-settings-toggle").getAttribute("aria-expanded")) !== "true") {
      await $("#flow-settings-toggle").click();
    }
    const toggle = $("#flow-field-scriptsModifyEnvVars");
    await expect(toggle).not.toBeSelected();
    await toggle.click();
    await browser.waitUntil(() => readFileSync(FLOW_FILE, "utf8").includes('"scriptsModifyEnvVars": true'), {
      timeoutMsg: "the setting never reached the flow file",
    });
    // Only Save Order's word changed: Send Order still says false.
    expect(readFileSync(FLOW_FILE, "utf8").match(/"scriptsModifyEnvVars": false/g)?.length).toBe(1);
    await shoot("flow-env-setting");
    // The box keeps the focus: Run commits a field being typed in, and must not turn it back.
    await $("#flow-run").click();
    await browser.waitUntil(
      async () => (await $(`#flow-canvas [data-node="${OUTPUT}"]`).getText()).includes(NEW_ORDER),
      {
        timeoutMsg: "Send Order never sent the order Save Order's script set",
      },
    );
    const after = readFileSync(ENVIRONMENT_FILE, "utf8");
    expect(after).toContain(`value: ${NEW_ORDER}`);
    expect(after).not.toContain(OLD_ORDER);
    await expect(toggle).toBeSelected();
    expect(readFileSync(FLOW_FILE, "utf8")).toContain('"scriptsModifyEnvVars": true');
    keep("after-on");
    // Save Order's last run says what it wrote, and where.
    await $("#flow-tab-last-run").click();
    await browser.waitUntil(
      async () => (await $("#flow-inspector").getText()).includes(`saved order_no=${NEW_ORDER} → postman/environments`),
      { timeoutMsg: "Save Order's last run never said what it saved" },
    );
    await shoot("flow-env-on");
  });

  it("givenSaveOrderInheriting_whenTheFlowSaysOff_thenNothingIsSavedAndItsLastRunSaysWhy", async () => {
    writeFileSync(ENVIRONMENT_FILE, before_run);
    await config();
    await $(`#${INHERIT}`).click();
    await browser.waitUntil(() => !readFileSync(FLOW_FILE, "utf8").includes('"scriptsModifyEnvVars": true'), {
      timeoutMsg: "Inherit never took Save Order's own setting out of the flow file",
    });
    // Send Order keeps its own word; only Save Order's key went.
    expect(readFileSync(FLOW_FILE, "utf8").match(/"scriptsModifyEnvVars"/g)?.length).toBe(1);
    await expect($(`#${FROM}`)).toHaveText("On, Postman's default");
    await expect($(`#${INHERIT}`)).not.toBeExisting();
    await shoot("flow-layers-inherit");
    await settle("flow", "off");
    await shoot("flow-layers-settings");
    await config();
    await expect($(`#${FROM}`)).toHaveText("Off, from the flow");
    await shoot("flow-layers-flow-off");
    await run();
    await sent(OLD_ORDER);
    expect(readFileSync(ENVIRONMENT_FILE, "utf8")).toBe(before_run);
    await lastRun(`not saved order_no=${NEW_ORDER}: scripts may not update the environment (from the flow)`);
    keep("after-flow-off");
    keepSettings("flow-off");
    await shoot("flow-layers-flow-off-run");
  });

  it("givenTheFlowSayingOn_whenRun_thenSaveOrderSavesWhatItsScriptSet", async () => {
    await settle("flow", "on");
    await config();
    await expect($(`#${FROM}`)).toHaveText("On, from the flow");
    await run();
    await sent(NEW_ORDER);
    expect(readFileSync(ENVIRONMENT_FILE, "utf8")).toContain(`value: ${NEW_ORDER}`);
    keep("after-flow-on");
  });

  it("givenTheFlowInheritingAndTheWorkspaceSayingOff_whenRun_thenNothingIsSavedFromTheWorkspace", async () => {
    writeFileSync(ENVIRONMENT_FILE, before_run);
    await settle("flow", "");
    await settle("workspace", "off");
    await config();
    await expect($(`#${FROM}`)).toHaveText("Off, from the workspace");
    await run();
    await sent(OLD_ORDER);
    expect(readFileSync(ENVIRONMENT_FILE, "utf8")).toBe(before_run);
    await lastRun(`not saved order_no=${NEW_ORDER}: scripts may not update the environment (from the workspace)`);
    keep("after-workspace-off");
    keepSettings("workspace-off");
    await shoot("flow-layers-workspace-off");
  });

  it("givenTheWorkspaceSayingOn_whenRun_thenSaveOrderSavesAgain", async () => {
    await settle("workspace", "on");
    await config();
    await expect($(`#${FROM}`)).toHaveText("On, from the workspace");
    await run();
    await sent(NEW_ORDER);
    expect(readFileSync(ENVIRONMENT_FILE, "utf8")).toContain(`value: ${NEW_ORDER}`);
    keep("after-workspace-on");
    keepSettings("workspace-on");
    await shoot("flow-layers-workspace-on");
  });
});

/** Save Order's settings in the side panel, on the Config tab. */
async function config(): Promise<void> {
  // Flow settings takes the side panel's place; the rail brings the block's panel back.
  if (await $("#flow-settings").isExisting()) await $("#flow-rail-inspector").click();
  if (
    (await $("#flow-inspector-title").isExisting()) &&
    (await $("#flow-inspector-title").getText()) === "Save Order"
  ) {
    await $("#flow-tab-config").click();
  } else {
    await pressHeader(SAVE);
    await expect($("#flow-inspector-title")).toHaveText("Save Order");
  }
  if ((await $("#flow-settings-toggle").getAttribute("aria-expanded")) !== "true") {
    await $("#flow-settings-toggle").click();
  }
  await $(`#${FROM}`).waitForDisplayed();
}

/**
 * Picks the flow's or the workspace's say in Flow settings, which takes the side panel's place,
 * and waits for preman.yaml to hold it.
 */
async function settle(layer: "flow" | "workspace", value: "" | "on" | "off"): Promise<void> {
  if (!(await $("#flow-settings").isExisting())) await $("#flow-rail-settings").click();
  await pick(`#flow-scripts-write-${layer}`, value);
  const key = layer === "flow" ? FLOW_ID : "flows:";
  await browser.waitUntil(
    () => {
      const text = existsSync(PREMAN_YAML) ? readFileSync(PREMAN_YAML, "utf8") : "";
      const at = text.indexOf(key);
      const said = at < 0 ? null : /scriptsModifyEnvVars: (true|false)/.exec(text.slice(at))?.[1];
      if (layer === "flow") return value === "" ? at < 0 : said === (value === "on" ? "true" : "false");
      const own = /^ {2}scriptsModifyEnvVars: (true|false)$/m.exec(text)?.[1];
      return value === "" ? own === undefined : own === (value === "on" ? "true" : "false");
    },
    { timeoutMsg: `the ${layer}'s setting never reached .postman/preman.yaml` },
  );
}

async function sent(order: string): Promise<void> {
  await browser.waitUntil(async () => (await $(`#flow-canvas [data-node="${OUTPUT}"]`).getText()).includes(order), {
    timeoutMsg: `Send Order never sent ${order}`,
  });
}

/** Save Order's last run, which says what its script set and whether it was written. */
async function lastRun(said: string): Promise<void> {
  await config();
  await $("#flow-tab-last-run").click();
  await browser.waitUntil(async () => (await $("#flow-inspector").getText()).includes(said), {
    timeoutMsg: `Save Order's last run never said: ${said}`,
  });
}
