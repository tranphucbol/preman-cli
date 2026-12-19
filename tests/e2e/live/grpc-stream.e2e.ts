import { join } from "node:path";

import { $, $$, browser, expect } from "@wdio/globals";
import { Key } from "webdriverio";

import { GRPC_ROW_COUNT } from "../grpc.js";
import { MOD, atRest, closeAll, closeSettings, open, waitForTree } from "../support.js";

// Streaming gRPC in the window against the fake server (plan 037, phases 3 and 4): the picker
// offers each stream with its kind, a server stream's messages land in the stream viewer, and a
// bidi stream sent from the editor stays open for Send message until End streaming.
const SERVICE = "test.echo.StreamService";
const DOWNLOAD = `${SERVICE}.Download`;
const COLD_PROTOS_TIMEOUT_MS = 30_000;
const STREAM_TIMEOUT_MS = 15_000;
const DOWNLOAD_COUNT = 3;
const MESSAGE = "#request-editor [data-editor='json-template'] .cm-content";
const RECEIVED = "#stream-viewer [data-event=received]";
const SENT = "#stream-viewer [data-event=sent]";
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;

async function shoot(name: string): Promise<void> {
  if (!SCREENSHOT_DIR) return;
  await atRest();
  await browser.saveScreenshot(join(SCREENSHOT_DIR, `${name}.png`));
}

/** Each StreamService row the picker offers: its method and the row's whole text. */
function streamRows(): Promise<{ method: string; text: string }[]> {
  return browser.execute((service: string) => {
    return [...document.querySelectorAll("#method-picker-rows [role=option]")]
      .map((row) => ({
        method: row.getAttribute("data-id")?.split("#").pop() ?? "",
        text: row.textContent ?? "",
      }))
      .filter((row) => row.method.startsWith(service));
  }, SERVICE);
}

/** The `data-frame` numbers of the viewer's rows, top to bottom. */
function frameOrder(): Promise<number[]> {
  return browser.execute(() =>
    [...document.querySelectorAll("#stream-viewer [data-frame]")].map((row) => Number(row.getAttribute("data-frame"))),
  );
}

async function waitForCount(selector: string, count: number): Promise<void> {
  await browser.waitUntil(async () => (await $$(selector).length) === count, {
    timeout: STREAM_TIMEOUT_MS,
    timeoutMsg: `${selector} never reached ${count}`,
  });
}

async function retype(text: string): Promise<void> {
  await $(MESSAGE).click();
  await browser.keys([MOD, "a"]);
  await browser.keys(Key.Backspace);
  for (const key of text) await browser.keys(key);
}

/** Opens a request on its Message tab, where the stream's own buttons are. */
async function openMessage(name: string): Promise<void> {
  await open(name);
  await $("#request-tab-body").click();
}

describe("a streaming gRPC call in the window", () => {
  before(async () => {
    await closeSettings();
    await waitForTree(GRPC_ROW_COUNT);
  });

  afterEach(closeAll);

  it("givenAStreamingMethod_whenPicked_thenThePickerOffersItWithItsKind", async () => {
    await open("Download");
    await $("#request-pick-method").click();
    await browser.waitUntil(async () => (await streamRows()).length === 3, {
      timeout: COLD_PROTOS_TIMEOUT_MS,
      timeoutMsg: "the picker never offered StreamService",
    });
    const rows = await streamRows();
    const kind = (method: string): string => rows.find((row) => row.method === `${SERVICE}.${method}`)?.text ?? "";
    expect(kind("Chat")).toContain("bidi stream");
    expect(kind("Upload")).toContain("client stream");
    expect(kind("Download")).toContain("server stream");
    expect(kind("Download")).not.toContain("not supported");
    await shoot("grpc-stream-picker");

    await $(`#method-picker-rows [role=option][data-id$="#${DOWNLOAD}"]`).click();
    await expect($("#method-picker")).not.toBeExisting();
    await expect($("#request-method-path")).toHaveValue(DOWNLOAD);
  });

  it("givenDownload_whenSent_thenThreeMessagesArriveNewestFirst", async () => {
    await openMessage("Download");
    await expect($("#stream-message-hint")).not.toBeExisting();
    await $("#request-send").click();
    await expect($("#stream-state")).toHaveText("Stream ended", { wait: STREAM_TIMEOUT_MS });
    // The header counts every row: the one message sent, and the replies.
    await expect($("#stream-count")).toHaveText(`${DOWNLOAD_COUNT + 1} messages`);
    await waitForCount(RECEIVED, DOWNLOAD_COUNT);
    await expect($$(SENT)).toBeElementsArrayOfSize(1);
    await expect($(`${RECEIVED}`)).toHaveText(expect.stringContaining("received"));
    await expect($(`${SENT}`)).toHaveText(expect.stringContaining("sent"));
    await expect($("#response-summary")).toHaveText(expect.stringContaining("OK"));
    const order = await frameOrder();
    expect(order).toEqual([...order].sort((a, b) => b - a));
    await shoot("grpc-stream-download");
  });

  it("givenUpload_whenOpened_thenTheToolbarSaysAnArraySendsEachItem", async () => {
    await openMessage("Upload");
    await expect($("#stream-message-hint")).toHaveText("An array sends each item as a message.");
  });

  it("givenChat_whenTwoMessagesAreSentByHand_thenEachEchoArrivesAndEndStreamingEndsItOk", async () => {
    await openMessage("Chat");
    await $("#request-send").click();
    await expect($("#stream-send")).toBeDisplayed({ wait: STREAM_TIMEOUT_MS });
    await expect($("#stream-end")).toBeDisplayed();
    await expect($("#request-cancel")).toBeDisplayed();
    await expect($("#stream-state")).toHaveText("Streaming");
    await waitForCount(RECEIVED, 1);

    await $("#stream-send").click();
    await waitForCount(RECEIVED, 2);
    await $("#stream-send").click();
    await waitForCount(RECEIVED, 3);
    await expect($$(SENT)).toBeElementsArrayOfSize(3);
    await expect($(MESSAGE)).toHaveText(expect.stringContaining("hello"));
    // An open stream has no status: it comes with the trailers.
    await expect($("#response-summary")).toHaveText(expect.stringContaining("Running"));
    await expect($("#response-summary")).not.toHaveText(expect.stringContaining("OK"));
    await shoot("grpc-stream-bidi-open");

    await $("#stream-end").click();
    await expect($("#stream-state")).toHaveText("Stream ended", { wait: STREAM_TIMEOUT_MS });
    await expect($("#stream-send")).not.toBeExisting();
    await expect($("#request-send")).toBeDisplayed();
    await expect($("#response-summary")).toHaveText(expect.stringContaining("OK"));
    await expect($("#stream-count")).toHaveText("6 messages");
    await shoot("grpc-stream-bidi-ended");
  });

  it("givenAnOpenStream_whenAnInvalidMessageIsSent_thenTheStreamStaysOpen", async () => {
    await openMessage("Chat");
    await $("#request-send").click();
    await expect($("#stream-send")).toBeDisplayed({ wait: STREAM_TIMEOUT_MS });
    await waitForCount(RECEIVED, 1);

    await retype("not json");
    await $("#stream-send").click();
    await expect($("#request-failure-banner")).toHaveText(expect.stringContaining("not valid JSON"), {
      wait: STREAM_TIMEOUT_MS,
    });
    await expect($("#stream-state")).toHaveText("Streaming");
    await expect($$(SENT)).toBeElementsArrayOfSize(1);

    await $("#stream-end").click();
    await expect($("#stream-state")).toHaveText("Stream ended", { wait: STREAM_TIMEOUT_MS });
    await expect($("#response-summary")).toHaveText(expect.stringContaining("OK"));
  });
});
