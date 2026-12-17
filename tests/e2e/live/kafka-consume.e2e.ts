import { join } from "node:path";

import { $, $$, browser, expect } from "@wdio/globals";
import { closeAll, closeSettings, open, pick, waitForTree } from "../support.js";

// The Kafka fixture workspace against the fake broker tests/e2e/kafka.ts starts for this spec
// file. The topic starts empty: the producer in the same workspace writes what the reads see.
const FIXTURE_ROW_COUNT = 7;
const ENVIRONMENT = "local";
const ORDER_FEED_ID = "postman/collections/shop/Order Feed.request.yaml";
const MISSING_TOPIC = "refunds";
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;
const LIGHT_THEME = "jetbrains-light";
const SETTLE_MS = 400;
/** Longer than the produce-and-look steps of a read that has no record limit. */
const LONG_READ_MS = 120_000;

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

// The key sends every record to one partition, so the nth produce writes offset n - 1; waiting on
// that figure, not on the figure being there, keeps the second produce from passing on the first.
async function produce(offset: number): Promise<void> {
  await open("Order Created");
  await $("#request-send").click();
  await expect($("#kafka-written-offset")).toHaveText(String(offset));
}

describe("a Kafka consumer against the fake broker", () => {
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

  it("givenOrderFeed_whenOpened_thenTheReadPaneShowsItsTopicStartAndLimits", async () => {
    await open("Order Feed");
    await expect($("#request-editor")).toHaveAttribute("data-node", ORDER_FEED_ID);
    await expect($("#kafka-verb")).toHaveText("CONSUME");
    await expect($("#kafka-topic")).toHaveValue("orders");
    await expect($$("#kafka-topics-table [data-topic-row]")).toBeElementsArrayOfSize(1);
    await expect($("#kafka-start-beginning input")).toBeSelected();
    await expect($("#kafka-max-records")).toHaveValue("10");
    await expect($("#kafka-idle")).toHaveValue("500");
  });

  it("givenAnEmptyTopic_whenRead_thenThePaneSaysNoRecordArrived", async () => {
    await $("#request-send").click();
    await expect($("#response-pane[data-status='done']")).toBeDisplayed();
    await expect($("#kafka-read-view[data-open='false']")).toBeDisplayed();
    await expect($("#response-failure")).toHaveText(expect.stringContaining("No message arrived"));
  });

  it("givenAReadThatNeverStops_whenRecordsAreProduced_thenTheyArriveLiveNewestFirst", async () => {
    await $("#kafka-never").click();
    await expect($("#kafka-never")).toBeSelected();
    await expect($("#kafka-max-records")).not.toBeExisting();
    // No record limit still stops on time: lift the fixture's idle stop and give the read longer
    // than the steps below take.
    await $("#kafka-idle").clearValue();
    await $("#kafka-max-duration").setValue(String(LONG_READ_MS));
    await $("#kafka-brokers").click();
    await $("#request-send").click();
    await expect($("#kafka-read-view[data-open='true']")).toBeDisplayed();
    await expect($("#kafka-read-state")).toHaveText("Reading");
    await expect($("#kafka-read-view")).toHaveText(expect.stringContaining("No records yet"));
    await expect($("#request-cancel")).toHaveText("Stop");
    await produce(0);
    await produce(1);
    await open("Order Feed");
    await expect($$("#kafka-messages [data-seq]")).toBeElementsArrayOfSize(2);
    await expect($("#kafka-read-counts")).toHaveText(expect.stringContaining("2 kept"));
    const order = await browser.execute(() =>
      [...document.querySelectorAll<HTMLElement>("#kafka-messages [data-seq]")]
        .sort((a, b) => a.getBoundingClientRect().top - b.getBoundingClientRect().top)
        .map((row) => row.dataset.seq),
    );
    expect(order).toEqual(["2", "1"]);
  });

  it("givenTheReadsPartitionLanes_whenOneIsClicked_thenTheListKeepsOnlyItsRecords", async () => {
    await expect($("#kafka-lanes [data-lane='orders/0']")).toHaveText(expect.stringContaining("2"));
    await expect($("#kafka-lanes [data-lane='orders/1']")).toHaveText(expect.stringContaining("0"));
    await $("#kafka-lanes [data-lane='orders/1']").click();
    await expect($("#kafka-lanes [data-lane='orders/1']")).toHaveAttribute("aria-pressed", "true");
    await expect($$("#kafka-messages [data-seq]")).toBeElementsArrayOfSize(0);
    await $("#kafka-lanes [data-lane='orders/1']").click();
    await expect($$("#kafka-messages [data-seq]")).toBeElementsArrayOfSize(2);
  });

  it("givenARow_whenExpanded_thenItShowsTheWholeRecordFromTheEngine", async () => {
    await $("#kafka-messages [data-seq='2'] button").click();
    await expect($("#kafka-messages [data-seq='2'] button")).toHaveAttribute("aria-expanded", "true");
    await expect($("#kafka-messages [data-record]")).toHaveText(expect.stringContaining('"source"'));
    await shoot("kafka-consumer-reading-preman-dark");
    await theme(LIGHT_THEME);
    await shoot(`kafka-consumer-reading-${LIGHT_THEME}`);
    await theme("preman-dark");
  });

  it("givenARunningRead_whenStopped_thenThePaneSaysItStoppedAndKeepsTheRows", async () => {
    await $("#request-cancel").click();
    await expect($("#kafka-read-view[data-open='false']")).toBeDisplayed();
    await expect($("#kafka-read-state")).toHaveText("Stopped");
    await expect($$("#kafka-messages [data-seq]")).toBeElementsArrayOfSize(2);
    await expect($("#request-send")).toBeDisplayed();
  });

  it("givenATopicTheClusterDoesNotHave_whenRead_thenThePaneSaysItDoesNotExist", async () => {
    await $("#kafka-topic").setValue(MISSING_TOPIC);
    await $("#kafka-brokers").click();
    await $("#request-send").click();
    await expect($("#response-failure")).toHaveText(expect.stringContaining("The topic does not exist"));
    await expect($("#response-failure")).toHaveText(expect.stringContaining(MISSING_TOPIC));
    await shoot("kafka-consumer-error-preman-dark");
    await theme(LIGHT_THEME);
    await shoot(`kafka-consumer-error-${LIGHT_THEME}`);
    await theme("preman-dark");
  });
});
