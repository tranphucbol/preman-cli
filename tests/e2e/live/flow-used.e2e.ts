import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { $, $$, browser, expect } from "@wdio/globals";
import { closeAll, closeSettings, waitForTree } from "../support.js";

// A request card lists every {{variable}} its request uses, as Postman's does, though the flow
// binds none of them. Which variables a request uses is the engine's to read from the request
// file, so this runs against the real engine. Refund's raw body is not JSON (its variables stand
// bare, as numbers do); Create Order is a gRPC request shaped after a real one, whose nine
// variables live in its url, its message and its metadata.
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const FIXTURE_ROW_COUNT = 7;
const FLOW_ID = "postman/flows/used.flow";
const COLLECTION = join(WORKSPACE, "postman", "collections", "orders");
const NODES = 2;
const REFUND = "r3fund01";
const ORDER = "0rder001";
const REFUND_USES = ["http_url", "order_no", "amount", "token"];
const ORDER_USES = [
  "grpc_url",
  "app_id",
  "app_trans_id",
  "app_time",
  "product_code",
  "order_currency",
  "order_amount",
  "client_id",
  "client_key",
];
const FROM_ENVIRONMENT = "Nothing feeds it; the run takes it from the environment";
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;

const REFUND_REQUEST = `$kind: http-request
url: "{{http_url}}/refunds?at={{$timestamp}}"
method: POST
headers:
  - key: X-Off
    value: "{{switched_off}}"
    disabled: true
body:
  type: json
  content: |-
    {
      "order_no": "{{order_no}}",
      "amount": {{ amount }}
    }
auth:
  type: bearer
  bearer:
    token: "{{token}}"
order: 10
`;

const ORDER_REQUEST = `$kind: grpc-request
url: "{{grpc_url}}"
methodPath: shop.v1.Orders.CreateOrder
message:
  content: |-
    {
      "app_id": {{app_id}},
      "app_trans_id": "{{app_trans_id}}",
      "merchant": { "app_id": {{app_id}} },
      "metadata": {
        "app_time": "{{app_time}}",
        "product_code": "{{product_code}}"
      },
      "payment_amount": {
        "currency": "{{order_currency}}",
        "value": "{{order_amount}}"
      }
    }
metadata:
  - key: client-id
    value: "{{client_id}}"
  - key: client-key
    value: "{{client_key}}"
settings: {}
order: 20
`;

type Json = Record<string, unknown>;

function request(name: string, method: string, x: number): Json {
  return {
    type: "task/http-request@2",
    pos: { x, y: 0 },
    config: {
      element: { name, method, path: `postman/collections/orders/${name}.request.yaml` },
      environment: "",
      parseBody: "auto",
      requestVariables: [],
    },
    ui: { data: {}, namedInputsExpanded: false },
  };
}

function usedFlow(): string {
  return JSON.stringify(
    {
      version: 1,
      name: "Used",
      flow: {
        nodes: {
          [ORDER]: request("Create Order", "GRPC", 0),
          [REFUND]: request("Refund", "POST", 480),
        },
        connections: {},
        io: {},
        config: { definitions: {}, constants: {} },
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

async function labels(id: string): Promise<string[]> {
  return browser.execute(
    (node) =>
      [...document.querySelectorAll(`[data-node="${node}"] [data-used]`)].map((label) => label.textContent ?? ""),
    id,
  );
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
 * Presses a card's fold row until it reads `expanded`. Create Order stands on the left: a press on
 * a card the opening side panel then covers is taken as a select, not a fold.
 */
async function turn(id: string, expanded: string): Promise<void> {
  const fold = `[data-fold="${id}"]`;
  await browser.waitUntil(
    async () => {
      if ((await $(fold).getAttribute("aria-expanded")) === expanded) return true;
      await pressWhenStill(fold);
      await browser.pause(300);
      return (await $(fold).getAttribute("aria-expanded")) === expanded;
    },
    { timeout: 10_000, interval: 200, timeoutMsg: `${id}'s fold row never turned` },
  );
}

describe("a request card lists the variables its request uses", () => {
  before(async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    mkdirSync(COLLECTION, { recursive: true });
    writeFileSync(join(COLLECTION, "Refund.request.yaml"), REFUND_REQUEST);
    writeFileSync(join(COLLECTION, "Create Order.request.yaml"), ORDER_REQUEST);
    mkdirSync(join(WORKSPACE, "postman", "flows"), { recursive: true });
    writeFileSync(join(WORKSPACE, FLOW_ID), usedFlow());
    await $(`[data-flow="${FLOW_ID}"]`).waitForExist({ timeoutMsg: "the used flow never reached the Flows section" });
  });

  after(async () => {
    await closeAll();
  });

  it("givenARawBodyThatIsNotJson_whenTheFlowOpens_thenEveryVariableTheRequestUsesIsAnInput", async () => {
    await $(`[data-flow="${FLOW_ID}"]`).click();
    await expect($$("#flow-canvas [data-node]")).toBeElementsArrayOfSize(NODES);
    await browser.waitUntil(async () => (await labels(REFUND)).length === REFUND_USES.length, {
      timeoutMsg: "Refund never listed the variables it uses",
    });
    // Each once, in the order the request file uses them; not $timestamp, not a disabled header.
    expect(await labels(REFUND)).toEqual(REFUND_USES);
    await expect($(`[data-node="${REFUND}"] [data-used]`)).toHaveAttribute("title", FROM_ENVIRONMENT);
    await expect($("#flow-problems")).not.toBeExisting();
  });

  it("givenARequestUsingNineVariables_whenItsFoldedListIsPressed_thenAllNineShow", async () => {
    // Past eight, a list starts folded to its count, as Postman folds a request's named inputs.
    await expect($(`[data-fold="${ORDER}"]`)).toHaveText("9 request variables");
    expect(await labels(ORDER)).toEqual([]);
    await shoot("flow-used-folded");
    await turn(ORDER, "true");
    await browser.waitUntil(async () => (await labels(ORDER)).length === ORDER_USES.length, {
      timeoutMsg: "the folded list never opened",
    });
    expect(await labels(ORDER)).toEqual(ORDER_USES);
    // The press also opened its side panel, whose list of variables says the same.
    await expect($(`[data-used-list="${ORDER}"]`)).toHaveText(expect.stringContaining(ORDER_USES.join(", ")));
    await $("#flow-fit").click();
    await shoot("flow-used-open");
  });
});
