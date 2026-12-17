import { writeFileSync } from "node:fs";
import { join } from "node:path";

import { $, browser, expect } from "@wdio/globals";

import { fakeBroker } from "../kafka.js";
import { closeAll, closeSettings, invoke, open, pick, row, waitForTree } from "../support.js";

// What the other Kafka specs leave out: a request made from the `+` form, a read longer than the
// rows the window holds, a login the broker refuses, and an agent asking over MCP. The fixture
// workspace and its fake broker come from tests/e2e/kafka.ts; a second broker that wants a login
// is started here.
const FIXTURE_ROW_COUNT = 7;
const ENVIRONMENT = "local";
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const FLOOD_FILE = join("postman", "collections", "shop", "Order Flood.request.yaml");
const FLOOD_NAME = "Order Flood";
/** More records than the window draws (1,000), so the oldest ones wait behind "Show older". */
const FLOOD_RECORDS = 1_100;
const WINDOW_ROWS = 1_000;
const READ_LIMIT = "2000";
const LOGIN_USER = "shop";
const LOGIN_PASSWORD = "s3cret-pass";
const WRONG_PASSWORD = "wrong-pass";
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;
const SETTLE_MS = 400;
const DISK_TIMEOUT_MS = 10_000;
/** Writing and reading back 1,100 records through the window. */
const FLOOD_WAIT_MS = 60_000;
const MCP_PORT_FLOOR = 20_000;
const MCP_PORT_SPAN = 10_000;
const MCP_HEADERS = { "Content-Type": "application/json", Accept: "application/json, text/event-stream" };
const AGENT = "e2e-kafka-agent";

interface McpStatus {
  settings: Record<string, unknown>;
  token: string;
}

let mcpUrl = "";
let mcpToken = "";
let calls = 0;
/** Set by the paging test: the records older than the rows the window drew. */
let olderThanWindow = 0;

async function call(name: string, args: Record<string, unknown>): Promise<{ isError: boolean; text: string }> {
  calls += 1;
  const response = await fetch(mcpUrl, {
    method: "POST",
    headers: { ...MCP_HEADERS, Authorization: `Bearer ${mcpToken}`, "x-preman-client": AGENT },
    body: JSON.stringify({ jsonrpc: "2.0", id: calls, method: "tools/call", params: { name, arguments: args } }),
  });
  const body = (await response.json()) as { result: { isError?: boolean; content: { text: string }[] } };
  return { isError: body.result.isError === true, text: body.result.content.map((part) => part.text).join("\n") };
}

async function shoot(name: string): Promise<void> {
  if (!SCREENSHOT_DIR) return;
  await browser.pause(SETTLE_MS);
  await browser.saveScreenshot(join(SCREENSHOT_DIR, `${name}.png`));
}

/** One producer writing `FLOOD_RECORDS` records to `orders`, partitions 0 and 1 in turn. */
function floodRequest(): string {
  const messages = Array.from({ length: FLOOD_RECORDS }, (_, index) =>
    [
      "  - $kind: kafka-message",
      "    topic: orders",
      `    partition: ${index % 2}`,
      "    key:",
      "      contentType: text",
      `      content: flood-${index + 1}`,
      "    value:",
      "      contentType: text",
      `      content: "${index + 1}"`,
    ].join("\n"),
  );
  return [
    "$kind: kafka-request",
    `name: ${FLOOD_NAME}`,
    "url:",
    '  - "{{kafkaBrokers}}"',
    "mode: producer",
    "messages:",
  ]
    .concat(messages)
    .concat("order: 70", "")
    .join("\n");
}

interface Shown {
  seq: number;
  partition: number;
}

/** Each row the list draws, top to bottom. */
function shownRows(): Promise<Shown[]> {
  return browser.execute(() =>
    [...document.querySelectorAll<HTMLElement>("#kafka-messages [data-seq]")]
      .sort((a, b) => a.getBoundingClientRect().top - b.getBoundingClientRect().top)
      .map((element) => ({ seq: Number(element.dataset.seq), partition: Number(element.dataset.partition) })),
  );
}

async function shownSeqs(): Promise<number[]> {
  return (await shownRows()).map((shown) => shown.seq);
}

/** The gap row at the foot of the list, scrolled to: the records older than the rows drawn. */
async function footGap(): Promise<{ count: number; text: string }> {
  await scrollList("bottom");
  await $("[data-gap]").waitForExist();
  return browser.execute(() => {
    const gaps = [...document.querySelectorAll<HTMLElement>("#kafka-messages [data-gap]")].sort(
      (a, b) => b.getBoundingClientRect().top - a.getBoundingClientRect().top,
    );
    return { count: Number(gaps[0]?.dataset.gap), text: gaps[0]?.innerText ?? "" };
  });
}

async function showOlder(): Promise<void> {
  await browser.execute(() => {
    const buttons = [...document.querySelectorAll<HTMLElement>("#kafka-messages [data-load-older]")].sort(
      (a, b) => b.getBoundingClientRect().top - a.getBoundingClientRect().top,
    );
    buttons[0]?.click();
  });
  await expect($("#kafka-newest")).toBeDisplayed();
}

async function scrollList(to: "top" | "bottom"): Promise<void> {
  await browser.execute((where) => {
    const list = document.getElementById("kafka-messages");
    if (list) list.scrollTop = where === "top" ? 0 : list.scrollHeight;
  }, to);
}

async function firstSeq(): Promise<number> {
  await scrollList("top");
  await browser.waitUntil(async () => (await shownSeqs()).length > 0, { timeoutMsg: "the list drew no row" });
  return (await shownSeqs())[0] ?? 0;
}

describe("a Kafka request made, paged, refused and asked about", () => {
  before(async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    await pick("#environment-select", ENVIRONMENT);
  });

  afterEach(async function () {
    if (this.currentTest?.state === "failed") await shoot(`failed-${this.currentTest.title}`);
  });

  after(closeAll);

  it("givenThePlusForm_whenAKafkaProducerAndConsumerAreMade_thenEachOpensWithItsVerbAndTabs", async () => {
    await open("Order Created");
    await $("#create-node").click();
    await $("label=Kafka producer").click();
    await $("#ask-create-name").setValue("Refund Issued");
    await $("#ask-submit").click();
    await expect($("#kafka-verb")).toHaveText("PRODUCE");
    await expect($("#request-tab-body")).toHaveText("Message");
    await expect(row("Refund Issued")).toHaveText(expect.stringContaining("PRODUCE"));

    await $("#create-node").click();
    await $("label=Kafka consumer").click();
    await $("#ask-create-name").setValue("Refund Feed");
    await $("#ask-submit").click();
    await expect($("#kafka-verb")).toHaveText("CONSUME");
    await expect($("#request-tab-body")).toHaveText("Read");
    await expect(row("Refund Feed")).toHaveText(expect.stringContaining("CONSUME"));
    await closeAll();
  });

  it("givenAReadLongerThanTheWindow_whenShowOlderIsPressed_thenTheOlderRowsComeFromTheEngine", async () => {
    writeFileSync(join(WORKSPACE, FLOOD_FILE), floodRequest());
    await row(FLOOD_NAME).waitForExist({ timeout: DISK_TIMEOUT_MS });
    await open(FLOOD_NAME);
    await $("#request-send").click();
    // The body of 1,100 written records may pass the preview, so the run's end is the signal.
    await browser.waitUntil(
      async () => (await $("#response-tab-records").isExisting()) && !(await $("#request-cancel").isExisting()),
      { timeout: FLOOD_WAIT_MS, timeoutMsg: "the flood was never written" },
    );

    await open("Order Feed");
    await $("#kafka-max-records").setValue(READ_LIMIT);
    await $("#kafka-brokers").click();
    await $("#request-send").click();
    await expect($("#kafka-read-view")).toHaveAttribute("data-open", "false", { wait: FLOOD_WAIT_MS });
    await expect($("#kafka-read-view")).toHaveAttribute("data-matched", String(FLOOD_RECORDS));
    expect(await firstSeq()).toBe(FLOOD_RECORDS);

    // The window holds at most 1,000 rows, fewer when a frame passed its cap and the engine
    // skipped records on the way; either way the rest wait in the engine behind the foot's gap.
    const gap = await footGap();
    const oldestDrawn = Math.min(...(await shownSeqs()));
    expect(gap.count).toBeGreaterThanOrEqual(FLOOD_RECORDS - WINDOW_ROWS);
    expect(gap.count).toBe(oldestDrawn - 1);
    expect(gap.text).toContain(`${gap.count} older records`);
    olderThanWindow = gap.count;
    await shoot("kafka-consumer-older-preman-dark");
    await showOlder();
    expect(await firstSeq()).toBe(olderThanWindow);

    await $("#kafka-newest").click();
    await expect($("#kafka-newest")).not.toBeExisting();
    expect(await firstSeq()).toBe(FLOOD_RECORDS);
  });

  it("givenAPartitionFilter_whenShowOlderIsPressed_thenOlderRowsOfThatPartitionShowWithoutAWrongCount", async () => {
    await $("[data-lane='orders/1']").click();
    await expect($("[data-lane='orders/1']")).toHaveAttribute("aria-pressed", "true");
    await scrollList("top");
    expect((await shownRows()).every((shown) => shown.partition === 1)).toBe(true);
    // Narrowed, the gap's count would cover every partition, so it says only that there are more.
    expect((await footGap()).text).toContain("Older records");
    await showOlder();
    await scrollList("top");
    const older = await shownRows();
    expect(older.length).toBeGreaterThan(0);
    expect(older.every((shown) => shown.partition === 1 && shown.seq <= olderThanWindow)).toBe(true);
    await $("#kafka-newest").click();
    await $("[data-lane='orders/1']").click();
    await expect($("[data-lane='orders/1']")).toHaveAttribute("aria-pressed", "false");
  });

  it("givenABrokerThatWantsALogin_whenTheWrongPasswordIsSent_thenThePaneSaysTheLoginWasRefused", async () => {
    const guarded = await fakeBroker([`login=${LOGIN_USER}:${LOGIN_PASSWORD}`]);
    await open("Wrong Amount");
    await $("#kafka-brokers").setValue(guarded);
    await $("#request-tab-auth").click();
    await $("#kafka-auth-sasl").click();
    await $("#kafka-username").setValue(LOGIN_USER);
    await $("#kafka-password").setValue(WRONG_PASSWORD);
    await $("#kafka-brokers").click();
    await $("#request-send").click();
    await expect($("#response-failure")).toHaveText(expect.stringContaining("The broker refused the login"));
    await expect($("#response-failure")).toHaveText(expect.stringContaining("refused the SASL login"));
    await expect($("#response-failure")).not.toHaveText(expect.stringContaining(WRONG_PASSWORD));
    await shoot("kafka-login-refused-preman-dark");
  });

  it("givenAnAgent_whenItListsRequestsAndDescribesATopic_thenKafkaRequestsAndTheirTopicsAreThere", async () => {
    const before = await invoke<McpStatus>("mcp_status");
    const port = MCP_PORT_FLOOR + Math.floor(Math.random() * MCP_PORT_SPAN);
    const status = await invoke<McpStatus>("save_mcp_settings", {
      settings: { ...before?.settings, enabled: true, port, allowRun: true },
    });
    mcpToken = status?.token ?? "";
    mcpUrl = `http://127.0.0.1:${port}/mcp`;

    const listed = await call("list_requests", {});
    expect(listed.isError).toBe(false);
    const nodes = (JSON.parse(listed.text) as { nodes: { path: string; protocol?: string; method?: string }[] }).nodes;
    expect(nodes.find((node) => node.path === "shop/Order Created")).toMatchObject({
      protocol: "kafka",
      method: "PRODUCE",
    });
    expect(nodes.find((node) => node.path === "shop/Order Feed")).toMatchObject({
      protocol: "kafka",
      method: "CONSUME",
    });

    const described = await call("describe_topic", { request: "shop/Order Feed" });
    expect(described.isError).toBe(false);
    expect(JSON.parse(described.text)).toEqual({
      topics: [
        { name: "orders", partitions: 3 },
        { name: "payments.created", partitions: 1 },
      ],
    });
  });
});
