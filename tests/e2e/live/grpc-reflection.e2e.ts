import { readFileSync } from "node:fs";
import { join } from "node:path";

import { $, $$, browser, expect } from "@wdio/globals";

import { GRPC_AUTHORITY_ENV, GRPC_ROW_COUNT, REFUSING_AUTHORITY_ENV } from "../grpc.js";
import { MOD, atRest, closeAll, closeSettings, open, waitForTree } from "../support.js";

// Server reflection in the window against the fake server (plan 037, phase 6): the proto chip
// switches a request to its server's reflection, the picker lists what the server answers, a
// reflected request sends, and a server without reflection says why in the picker.
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const AUTHORITY = process.env[GRPC_AUTHORITY_ENV] ?? "";
const REFUSING = process.env[REFUSING_AUTHORITY_ENV] ?? "";
const REQUEST = "Download";
const REQUEST_FILE = join("postman", "collections", "payment", `${REQUEST}.request.yaml`);
const STREAM_PROTO = "location: ../../../src/main/proto/echo/streaming.proto";
const ECHO = "test.echo.EchoService.Echo";
const STREAM_SERVICE = "test.echo.StreamService";
const DOWNLOAD = `${STREAM_SERVICE}.Download`;
const DOWNLOAD_COUNT = 3;
// EchoService's Echo and Ping, StreamService's Chat, Upload and Download.
const ANSWERED = "Answered. 2 services, 5 methods.";
const REFUSED = "server reflection failed: 12 UNIMPLEMENTED";
const HINT = "the server may not serve reflection; declare a .proto instead";
const ANSWER_TIMEOUT_MS = 15_000;
const MESSAGE = "#request-editor [data-editor='json-template'] .cm-content";
const RECEIVED = "#stream-viewer [data-event=received]";
const METHOD_ROWS = "#method-picker-rows [role=option][data-kind=method]";
const ACTION_ROWS = "#method-picker-rows [role=option][data-kind=action]";
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;

async function shoot(name: string): Promise<void> {
  if (!SCREENSHOT_DIR) return;
  await atRest();
  await browser.saveScreenshot(join(SCREENSHOT_DIR, `${name}.png`));
}

function requestFile(): string {
  return readFileSync(join(WORKSPACE, REQUEST_FILE), "utf8");
}

/** The picker's method rows: each one's method and the row's whole text. */
function methodRows(): Promise<{ method: string; text: string }[]> {
  return browser.execute(
    (selector: string) =>
      [...document.querySelectorAll(selector)].map((row) => ({
        method: row.getAttribute("data-id")?.split("#").pop() ?? "",
        text: row.textContent ?? "",
      })),
    METHOD_ROWS,
  );
}

async function openPicker(): Promise<void> {
  await $("#request-pick-method").click();
  await expect($("#method-picker")).toBeDisplayed();
}

async function pickMethod(method: string): Promise<void> {
  await openPicker();
  await browser.waitUntil(async () => (await methodRows()).some((row) => row.method === method), {
    timeout: ANSWER_TIMEOUT_MS,
    timeoutMsg: `the picker never offered ${method}`,
  });
  await $(`${METHOD_ROWS}[data-id$="#${method}"]`).click();
  await expect($("#request-method-path")).toHaveValue(method);
}

async function send(): Promise<void> {
  await $("#request-tab-body").click();
  await $("#request-send").click();
}

describe("a gRPC request on server reflection in the window", () => {
  before(async () => {
    await closeSettings();
    await waitForTree(GRPC_ROW_COUNT);
    await open(REQUEST);
  });

  after(closeAll);

  it("givenReflection_whenChosen_thenThePickerListsTheServersMethods", async () => {
    await $("#request-proto").click();
    await expect($("#proto-reflect")).toHaveText("Use server reflection");
    await $("#proto-reflect").click();
    await expect($("#proto-popover")).not.toBeExisting();
    await expect($("#request-proto")).toHaveText("Reflection");
    await expect($("#request-proto")).toHaveAttribute("data-health", "ok", { wait: ANSWER_TIMEOUT_MS });

    await $("#request-proto").click();
    await expect($("#proto-heading")).toHaveText("Server reflection");
    await expect($("#proto-path")).toHaveText(AUTHORITY);
    await expect($("#proto-health")).toHaveText(ANSWERED);
    await expect($("#proto-reflect-again")).toHaveText("Ask the server again");
    await expect($("#proto-choose")).toHaveText("Choose a .proto file…");
    await expect($("#proto-show")).toHaveText("Manage protos");
    await shoot("grpc-reflect-chip");
    await browser.keys("Escape");
    await expect($("#proto-popover")).not.toBeExisting();

    await openPicker();
    await browser.waitUntil(async () => (await methodRows()).length === 5, {
      timeout: ANSWER_TIMEOUT_MS,
      timeoutMsg: "the picker never listed the server's methods",
    });
    const rows = await methodRows();
    const text = (method: string): string => rows.find((row) => row.method === method)?.text ?? "";
    expect(text(`${STREAM_SERVICE}.Chat`)).toContain("bidi stream");
    expect(text(`${STREAM_SERVICE}.Upload`)).toContain("client stream");
    expect(text(DOWNLOAD)).toContain("server stream");
    expect(text(ECHO)).not.toContain("stream");
    await expect($(`#method-picker-rows [data-group="${AUTHORITY}"]`)).toHaveText(AUTHORITY);
    await expect($$(ACTION_ROWS)).toBeElementsArrayOfSize(2);
    await expect($$(ACTION_ROWS)[0]).toHaveText("Ask the server again");
    await expect($$(ACTION_ROWS)[1]).toHaveText("Choose a .proto file…");
    await shoot("grpc-reflect-picker");

    await $(`${METHOD_ROWS}[data-id$="#${ECHO}"]`).click();
    await expect($("#method-picker")).not.toBeExisting();
    await expect($("#request-method-path")).toHaveValue(ECHO);
  });

  it("givenReflection_whenSaved_thenTheFileHasSourceReflectionAndKeepsItsDescriptor", async () => {
    await browser.keys([MOD, "s"]);
    await browser.waitUntil(() => requestFile().includes("source: reflection"), {
      timeout: ANSWER_TIMEOUT_MS,
      timeoutMsg: "the request was never saved with source: reflection",
    });
    const file = requestFile();
    expect(file).toContain(STREAM_PROTO);
    expect(file).toContain(`methodPath: ${ECHO}`);
  });

  it("givenAReflectedUnaryMethod_whenSent_thenTheServerAnswersIt", async () => {
    await send();
    await expect($("#response-summary")).toHaveText(expect.stringContaining("OK"), { wait: ANSWER_TIMEOUT_MS });
  });

  it("givenAReflectedServerStream_whenSent_thenItsMessagesArrive", async () => {
    await pickMethod(DOWNLOAD);
    await send();
    await expect($("#stream-state")).toHaveText("Stream ended", { wait: ANSWER_TIMEOUT_MS });
    await browser.waitUntil(async () => (await $$(RECEIVED).length) === DOWNLOAD_COUNT, {
      timeout: ANSWER_TIMEOUT_MS,
      timeoutMsg: `the stream never received ${DOWNLOAD_COUNT} messages`,
    });
    await expect($("#response-summary")).toHaveText(expect.stringContaining("OK"));
    await expect($(RECEIVED)).toHaveText(expect.stringContaining("tick"));
    await shoot("grpc-reflect-sent");
  });

  it("givenReflection_whenGenerated_thenTheExampleComesFromTheServer", async () => {
    await pickMethod(ECHO);
    await $("#request-tab-body").click();
    await $("#request-generate").click();
    await $("#ask-submit").click();
    // EchoRequest's fields, which only the server's answer names.
    await expect($(MESSAGE)).toHaveText(expect.stringContaining('"trans_id"'), { wait: ANSWER_TIMEOUT_MS });
    await expect($(MESSAGE)).toHaveText(expect.stringContaining('"mode"'));
  });

  it("givenReflectionOff_whenChosen_thenThePickerSaysWhy", async () => {
    await $("#request-authority").setValue(REFUSING);
    // Fields commit on blur: move the focus to the next field, as a reader would.
    await $("#request-method-path").click();
    await openPicker();
    await expect($("#method-picker-notice")).toHaveAttribute("data-notice", "reflection-failed", {
      wait: ANSWER_TIMEOUT_MS,
    });
    await expect($("#method-picker-failure")).toHaveText(expect.stringContaining(REFUSED));
    await expect($("#method-picker-notice")).toHaveText(expect.stringContaining(HINT));
    await expect($("#method-picker-notice")).toHaveText(expect.stringContaining("Not loaded"));
    await expect($$(METHOD_ROWS)).toBeElementsArrayOfSize(0);
    await expect($$(ACTION_ROWS)).toBeElementsArrayOfSize(2);
    await expect($("#request-proto")).toHaveAttribute("data-health", "danger");
    await shoot("grpc-reflect-refused");

    // Asking again asks the same server, which still refuses.
    await $$(ACTION_ROWS)[0].click();
    await expect($("#method-picker-notice")).toHaveAttribute("data-notice", "reflection-failed", {
      wait: ANSWER_TIMEOUT_MS,
    });
    await browser.keys("Escape");

    await $("#request-proto").click();
    await expect($("#proto-health")).toHaveText(expect.stringContaining(REFUSED));
    await browser.keys("Escape");
  });
});
