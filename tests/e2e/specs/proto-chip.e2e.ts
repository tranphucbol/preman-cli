import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { $, $$, browser, expect } from "@wdio/globals";
import { closeAll, closeSettings, intents, invoke, open, pick, pickItem, rightClick, waitForTree } from "../support.js";

// The method bar's proto chip, the "Pick a method first" banner and the Method field of the create
// form and the sidebar's New request › gRPC, against the stub engine: its one proto loads and
// lists the one method the sample's gRPC requests name (`apps/desktop/src/engine.rs`).
const FIXTURE_ROW_COUNT = 7;
const COLLECTION_ID = "postman/collections/payment";
const ECHO_ID = `${COLLECTION_ID}/Echo.request.yaml`;
const SAMPLE_SPEC = "src/main/proto/echo/echo.proto";
const CHOSEN = "/elsewhere/protos/other.proto";
// Off unless asked for, as in screenshots.e2e.ts: a picture for review, not an assertion.
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;
const MENU_SETTLE_MS = 400;

async function lastIntent(): Promise<Record<string, unknown> | undefined> {
  return (await intents()).at(-1);
}

async function screenshot(name: string): Promise<void> {
  if (!SCREENSHOT_DIR) return;
  mkdirSync(SCREENSHOT_DIR, { recursive: true });
  await browser.saveScreenshot(join(SCREENSHOT_DIR, name));
}

describe("the proto chip", () => {
  before(async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
  });

  afterEach(async () => {
    if (await $("#ask-cancel").isExisting()) await $("#ask-cancel").click();
    await closeAll();
  });

  it("givenAGrpcRequest_whenOpened_thenTheChipNamesItsProtoAndThePopoverDescribesIt", async () => {
    await open("Echo");
    await expect($("#request-editor")).toHaveAttribute("data-node", ECHO_ID);
    await expect($("#request-proto")).toHaveAttribute("data-health", "ok");
    await expect($("#request-proto")).toHaveText("echo.proto");

    await $("#request-proto").click();
    await expect($("#proto-popover")).toBeDisplayed();
    await expect($("#request-proto")).toHaveAttribute("aria-expanded", "true");
    await expect($("#proto-heading")).toHaveText("echo.proto · 3 methods");
    await expect($("#proto-path")).toHaveText(SAMPLE_SPEC);
    await expect($("#proto-health")).toHaveText(expect.stringContaining("Loads."));
    await expect($("#proto-choose")).toBeDisplayed();
    await expect($("#proto-show")).toHaveText("Manage protos");

    await browser.keys("Escape");
    await expect($("#proto-popover")).not.toBeExisting();
  });

  it("givenTheChip_whenAnotherFileIsChosen_thenSaveWritesItsLocation", async () => {
    await open("Echo");
    await expect($("#request-proto")).toHaveAttribute("data-health", "ok");
    await invoke("e2e_answer_dialog", { answer: [CHOSEN] });
    await $("#request-proto").click();
    await $("#proto-choose").click();
    await expect($("#proto-popover")).not.toBeExisting();
    // The stub calls every chosen file undeclared, so the Protos overlay opens to declare it.
    await expect($("#protos-pane")).toBeDisplayed();
    await $("#protos-close").click();
    await expect($("#protos-pane")).not.toBeExisting();
    await expect($("#request-editor")).toHaveAttribute("data-dirty", "true");

    await $("#request-save").click();
    await browser.waitUntil(async () => (await lastIntent())?.intent === "save", {
      timeoutMsg: "saving never reached the shell",
    });
    expect(await lastIntent()).toEqual({
      intent: "save",
      nodeId: ECHO_ID,
      edits: [{ path: ["schema", "location"], value: CHOSEN }],
    });
  });

  it("givenAGrpcRequestWithoutAMethod_whenSent_thenItAsksForOneInsteadOfSending", async () => {
    await open("Echo");
    await $("#request-method-path").clearValue();
    await $("#request-authority").click();
    await expect($("#request-editor")).toHaveAttribute("data-dirty", "true");

    await $("#request-send").click();
    await expect($("#pick-method-first")).toBeDisplayed();
    await expect($("#pick-method-first")).toHaveText(expect.stringContaining("Pick a method first."));
    await browser.pause(250);
    expect((await intents()).some((intent) => intent.intent === "send" && intent.nodeId === ECHO_ID)).toBe(false);

    await $("#pick-method-first-open").click();
    await expect($("#method-picker")).toBeDisplayed();
    await browser.keys("Enter");
    await expect($("#method-picker")).not.toBeExisting();
    await expect($("#request-method-path")).not.toHaveValue("");
    await expect($("#pick-method-first")).not.toBeExisting();
  });

  it("givenTheCreateDialog_whenAGrpcRequestIsChosen_thenItOffersTheMethods", async () => {
    await open("Echo");
    await $("#create-node").click();
    await expect($("#ask-dialog")).toBeDisplayed();
    await expect($("#ask-create-method")).not.toBeExisting();
    await screenshot("create-dialog-kinds.png");
    await $("label=gRPC request").click();
    await expect($("#ask-create-method")).toBeDisplayed();
    await expect($("#ask-create-method")).toHaveText(expect.stringContaining("None yet"));
    await pick("#ask-create-method", `${SAMPLE_SPEC}#test.echo.EchoService.Echo`);
    await $("#ask-create-name").setValue("Made With A Method");
    await $("#ask-submit").click();
    await expect($("#ask-dialog")).not.toBeExisting();
    await browser.waitUntil(async () => (await lastIntent())?.intent === "apply", {
      timeoutMsg: "creating never reached the shell",
    });
    expect(await lastIntent()).toEqual({
      intent: "apply",
      ops: [{ op: "create-request", parentId: COLLECTION_ID, name: "Made With A Method", kind: "grpc-request" }],
    });
  });

  it("givenTheSidebarsNewGrpcRequest_whenAMethodIsChosen_thenTheRequestIsMadeInThatRowWithIt", async () => {
    await rightClick("payment");
    await pickItem("New request");
    await browser.waitUntil(async () => (await $$("[role=menu]").length) === 2, {
      timeoutMsg: "the New request submenu never opened",
    });
    // Past the menus' fade-in, so the picture shows them settled.
    if (SCREENSHOT_DIR) await browser.pause(MENU_SETTLE_MS);
    await screenshot("sidebar-new-request-submenu.png");
    await pickItem("gRPC");
    await expect($("#ask-dialog")).toHaveAttribute("aria-label", "New gRPC request");
    await expect($("#ask-method")).toBeDisplayed();
    await expect($("#ask-method")).toHaveText(expect.stringContaining("None yet"));
    await expect($("#ask-submit")).toBeDisabled();
    await $("#ask-method").click();
    await expect($("#ask-method-list")).toBeDisplayed();
    await screenshot("sidebar-new-grpc-request-method.png");
    await pick("#ask-method", `${SAMPLE_SPEC}#test.echo.EchoService.Echo`);
    await expect($("#ask-method")).toHaveText(expect.stringContaining("test.echo.EchoService.Echo"));
    await $("#ask-name").setValue("Made From The Sidebar");
    await $("#ask-submit").click();
    await expect($("#ask-dialog")).not.toBeExisting();
    await browser.waitUntil(async () => (await lastIntent())?.intent === "apply", {
      timeoutMsg: "creating never reached the shell",
    });
    // The stub answers an apply with no node, so the method's save is the live suite's to see.
    expect(await lastIntent()).toEqual({
      intent: "apply",
      ops: [{ op: "create-request", parentId: COLLECTION_ID, name: "Made From The Sidebar", kind: "grpc-request" }],
    });
  });
});
