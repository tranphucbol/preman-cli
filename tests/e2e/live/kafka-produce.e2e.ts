import { join } from "node:path";

import { $, $$, browser, expect } from "@wdio/globals";
import { closeAll, closeSettings, open, pick, TAB_SELECTOR, waitForTree } from "../support.js";

// The Kafka fixture workspace against the fake broker tests/e2e/kafka.ts starts for this spec
// file: one collection, six requests.
const FIXTURE_ROW_COUNT = 7;
const ENVIRONMENT = "local";
const ORDER_CREATED_ID = "postman/collections/shop/Order Created.request.yaml";
const UNREACHABLE_BROKER = "127.0.0.1:1";
/** The engine retries a refused connection for up to 10 seconds before it gives up. */
const GIVE_UP_WAIT_MS = 20_000;
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;
const LIGHT_THEME = "jetbrains-light";
const SETTLE_MS = 400;

async function shoot(name: string): Promise<void> {
  if (!SCREENSHOT_DIR) return;
  await browser.pause(SETTLE_MS);
  await browser.saveScreenshot(join(SCREENSHOT_DIR, `${name}.png`));
}

async function theme(id: string): Promise<void> {
  await $("#open-settings").click();
  await pick("#settings-theme", id);
  await closeSettings();
}

describe("a Kafka producer against the fake broker", () => {
  before(async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    await pick("#environment-select", ENVIRONMENT);
  });

  // A failed test leaves a picture of the window behind, since the box shows nothing.
  afterEach(async function () {
    if (this.currentTest?.state === "failed") await shoot(`failed-${this.currentTest.title}`);
  });

  after(closeAll);

  it("givenOrderCreated_whenOpened_thenTheBarShowsItsVerbBrokersAndTopic", async () => {
    await open("Order Created");
    await expect($("#request-editor")).toHaveAttribute("data-node", ORDER_CREATED_ID);
    await expect($("#kafka-verb")).toHaveText("PRODUCE");
    await expect($("#kafka-brokers")).toHaveValue("{{kafkaBrokers}}");
    await expect($("#kafka-topic")).toHaveValue("orders");
    await expect($("#kafka-key")).toHaveValue("order-1001");
    await expect($("#kafka-value")).toHaveText(expect.stringContaining('"amount": 1500'));
    await expect($("#kafka-partition-by-key input")).toBeSelected();
  });

  it("givenTheTopicPicker_whenOpened_thenItListsTheBrokersTopicsWithTheirPartitions", async () => {
    await $("#kafka-topics").click();
    await expect($("#kafka-topic-list [data-topic='orders']")).toHaveText(expect.stringContaining("3 partitions"));
    await expect($("#kafka-topic-list [data-topic='payments.created']")).toHaveText(
      expect.stringContaining("1 partition"),
    );
    await $("#kafka-topic-filter").setValue("pay");
    await expect($$("#kafka-topic-list [role=option]")).toBeElementsArrayOfSize(1);
    await browser.keys("Escape");
    await expect($("#kafka-topic-list")).not.toBeExisting();
    await expect($("#kafka-topic")).toHaveValue("orders");
  });

  it("givenOrderCreated_whenSent_thenThePartitionAndOffsetLeadTheResult", async () => {
    await $("#request-send").click();
    await expect($("#response-pane[data-status='done']")).toBeDisplayed();
    await expect($("#kafka-written-partition")).toHaveText("0");
    await expect($("#kafka-written-offset")).toHaveText("0");
    await expect($("#kafka-written")).toHaveText(expect.stringContaining("order-1001"));
    await expect($("#response-tab-records")).toBeDisplayed();
    await expect($("#response-tab-headers")).not.toBeExisting();
    await shoot("kafka-producer-preman-dark");
    await theme(LIGHT_THEME);
    await shoot(`kafka-producer-${LIGHT_THEME}`);
    await theme("preman-dark");
  });

  it("givenAWrittenRecord_whenReadFromItsOffset_thenAConsumerOpensThereAndReadsIt", async () => {
    await $("#kafka-read-from").click();
    await expect(
      $(`${TAB_SELECTOR}[aria-selected=true][title="Order Created at partition 0 offset 0"]`),
    ).toBeDisplayed();
    await expect($("#kafka-verb")).toHaveText("CONSUME");
    await expect($$("#kafka-topics-table [data-topic-row]")).toBeElementsArrayOfSize(1);
    await $("#request-send").click();
    await expect($("#kafka-read-view[data-open='false']")).toBeDisplayed();
    await expect($$("#kafka-messages [data-seq]")).toBeElementsArrayOfSize(1);
    await expect($("#kafka-messages [data-seq='1']")).toHaveText(expect.stringContaining("order-1001"));
    await expect($("#kafka-read-state")).toHaveText("Stopped after idle time");
  });

  it("givenABrokerThatIsNotThere_whenSent_thenThePaneSaysItCouldNotReachIt", async () => {
    await open("Order Created");
    await $("#kafka-brokers").setValue(UNREACHABLE_BROKER);
    await $("#kafka-topic").click();
    await $("#request-send").click();
    await expect($("#response-failure")).toHaveText(expect.stringContaining("Could not reach the broker"), {
      wait: GIVE_UP_WAIT_MS,
    });
    await expect($("#response-failure")).toHaveText(expect.stringContaining(UNREACHABLE_BROKER));
  });
});
