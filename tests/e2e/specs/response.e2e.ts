import { $, $$, browser, expect } from "@wdio/globals";
import { closeAll, closeSettings, intents, loadSample, open, unstyledClasses, waitForTree } from "../support.js";

// The shell's `responses` sample: four requests the stub engine answers with a 5 MB JSON body, a
// twelve-event stream a quarter second apart, a thousand events in bursts of a hundred, and a small
// JSON body (`apps/desktop/src/engine.rs`).
const RESPONSE_NODES = 5;
const FIXTURE_ROW_COUNT = 7;
const STREAM_FRAMES = 12;
const LONG_STREAM_FRAMES = 1000;
const ECHO_ID = "postman/collections/payment/Echo.request.yaml";

function rangeText(): Promise<string> {
  return $("#body-range span").getText();
}

describe("the response pane", () => {
  before(async () => {
    await closeSettings();
    // The fixture catalog arrives first; a sample swapped in before it would be replaced by it.
    await waitForTree(FIXTURE_ROW_COUNT);
    await loadSample("responses", RESPONSE_NODES);
    await closeAll();
  });

  afterEach(closeAll);

  after(async () => {
    await loadSample("ws", FIXTURE_ROW_COUNT);
    await waitForTree(FIXTURE_ROW_COUNT);
  });

  it("givenNoRun_whenARequestOpens_thenThePaneSaysHowToGetOne", async () => {
    await open("Created");
    await expect($("#response-pane")).toHaveText("Send this request to see the response.");
  });

  it("givenAResponseSection_whenAnotherRequestTabIsShown_thenItStaysOnThatSection", async () => {
    // Electron's ResponsePane is not remounted per request tab, so its section outlives the switch.
    await open("Created");
    await $("#request-send").click();
    await expect($("#response-pane[data-status='done']")).toBeDisplayed();
    await $("#response-tab-headers").click();
    await expect($("#response-tab-headers")).toHaveAttribute("aria-selected", "true");
    await open("Event Stream");
    await $("#request-send").click();
    await expect($("#response-tab-headers")).toHaveAttribute("aria-selected", "true");
    await $("#request-cancel").click();
    await expect($("#response-pane[data-status='done']")).toBeDisplayed();
    await $('#tab-strip [role=tab][title="Created"]').click();
    await expect($("#response-tab-headers")).toHaveAttribute("aria-selected", "true");
  });

  it("givenAFiveMegabyteBody_whenItArrives_thenItIsShownAWindowAtATime", async () => {
    await open("Large Body");
    await $("#request-send").click();
    await expect($("#response-pane[data-status='done']")).toBeDisplayed();
    await expect($("#response-size")).toHaveText("5.0 MB");
    await expect($("#body-viewer .cm-content")).toHaveText(expect.stringContaining('"id"'));
    await expect($("#body-pretty")).toBeDisabled();
    await expect($("#body-pretty")).toHaveAttribute("aria-label", expect.stringContaining("Too large to pretty-print"));

    const first = await rangeText();
    expect(first).toMatch(/^0 B – .* of 5\.0 MB$/);
    // A move made while the editor's own bottom-edge window is in flight is dropped, as in
    // Electron, so a reader (and this spec) presses again.
    await browser.waitUntil(
      async () => {
        await $("#body-range").$("button=End").click();
        return /– 5\.0 MB of 5\.0 MB$/.test(await rangeText());
      },
      { timeoutMsg: "End never moved the window" },
    );
    await browser.waitUntil(async () => {
      await $("#body-range").$("button=Start").click();
      return (await rangeText()).startsWith("0 B –");
    });

    // The viewer's own find button, as `BodyViewer.tsx` offers it beside ⌘F.
    await $("#body-viewer button[aria-label='Find (⌘F)']").click();
    const bar = $("#body-viewer [role=search][aria-label=Find]");
    await expect(bar).toBeDisplayed();
    // The bar is Electron's `FindBar.tsx`; every class it names must reach the Tauri stylesheet.
    expect(await unstyledClasses("#body-viewer [role=search][aria-label=Find]")).toEqual([]);
    await browser.keys("Escape");
    await expect(bar).not.toExist();
  });

  it("givenAnEventStream_whenItRuns_thenFramesArriveNewestFirstUntilItCloses", async () => {
    await open("Event Stream");
    await $("#request-send").click();
    await expect($("#stream-state")).toHaveText("Streaming");
    await expect($("#request-cancel")).toBeDisplayed();
    await browser.waitUntil(async () => (await $$("[data-frame]").length) === STREAM_FRAMES, {
      timeout: 10_000,
      timeoutMsg: `the stream never showed ${STREAM_FRAMES} events`,
    });
    await expect($("#stream-state")).toHaveText("Connection closed");
    await expect($("#response-pane[data-status='done']")).toBeDisplayed();
    await expect($("#stream-count")).toHaveText(`${STREAM_FRAMES} events`);
    await expect($("[data-frame]")).toHaveText(expect.stringContaining("[DONE]"));

    await $("[data-frame] button").click();
    await expect($("[data-frame] button")).toHaveAttribute("aria-expanded", "true");
    await expect($("[data-frame] .cm-content")).toHaveText("[DONE]");
  });

  it("givenAThousandEvents_whenTheyArrive_thenOnlyTheRowsInViewArePainted", async () => {
    await open("Long Stream");
    await $("#request-send").click();
    await expect($("#response-pane[data-status='done']")).toBeDisplayed();
    await expect($("#stream-count")).toHaveText(`${LONG_STREAM_FRAMES} events`);
    const painted = await $$("[data-frame]").length;
    expect(painted).toBeGreaterThan(0);
    expect(painted).toBeLessThan(LONG_STREAM_FRAMES / 4);
    await expect($("[data-frame]")).toHaveAttribute("data-frame", String(LONG_STREAM_FRAMES));

    // The oldest frame is at the bottom of the list, and scrolling there paints it.
    await browser.execute(() => {
      const list = document.querySelector("#stream-viewer .overflow-y-auto");
      if (list !== null) list.scrollTop = list.scrollHeight;
    });
    await expect($("[data-frame='1']")).toBeDisplayed();
    expect(await $$("[data-frame]").length).toBeLessThan(LONG_STREAM_FRAMES / 4);
  });

  it("givenAStreamInFlight_whenCancelled_thenTheRunStopsAndSaysSo", async () => {
    await open("Event Stream");
    await $("#request-send").click();
    await expect($("#stream-state")).toHaveText("Streaming");
    const run = await $("#response-pane").getAttribute("data-run");
    await $("#request-cancel").click();
    await browser.waitUntil(async () => (await intents()).at(-1)?.intent === "cancel");
    expect((await intents()).at(-1)).toEqual({ intent: "cancel", runId: run });
    await expect($("#response-pane[data-status='done']")).toBeDisplayed();
    await expect($("#request-send")).toBeDisplayed();
    expect(await $$("[data-frame]").length).toBeLessThan(STREAM_FRAMES);
  });

  it("givenAGrpcCallThatCannotConnect_whenSent_thenTheFailureExplainsIt", async () => {
    await loadSample("ws", FIXTURE_ROW_COUNT);
    await open("Echo");
    await expect($("#request-editor")).toHaveAttribute("data-node", ECHO_ID);
    await $("#request-send").click();
    await expect($("#response-failure")).toBeDisplayed();
    await expect($("#response-failure")).toHaveText(expect.stringContaining("UNAVAILABLE"));
    await expect($("#response-failure")).toHaveText(expect.stringContaining("No connection established"));
    await expect($("#response-summary")).toHaveText(expect.stringContaining("transport"));
  });
});
