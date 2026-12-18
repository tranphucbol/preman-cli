import { $, $$, browser, expect } from "@wdio/globals";
import { Key } from "webdriverio";
import { held, only } from "../held.js";
import {
  closeAll,
  closeSettings,
  intents,
  MOD,
  loadSample,
  open,
  pick,
  pickItem,
  rightClick,
  waitForTree,
} from "../support.js";

// The shell's `http-ws` sample: tests/fixtures/http-ws, with its documents committed as
// crates/preman-protocol/fixtures/http-ws.documents.jsonl and its recorded run as run-events.jsonl.
const HTTP_NODES = 10;
/** `motion::DETAIL_MS`: the console call detail opens over this long. */
const DETAIL_MS = 150;
const FIXTURE_ROW_COUNT = 7;
const COLLECTION_ID = "postman/collections/admin";
const LOGIN_ID = `${COLLECTION_ID}/Login.request.yaml`;
const LOGIN_URL = "{{http_url}}/login";
const EDITED_URL = "{{http_url}}/sign-in";
/** `Signed Form` writes its fields as a map under `body.content`, as the Postman format does. */
const SIGNED_FORM_FIELDS = ["clientid", "note", "sig"];
// The picker's "No environment" option; a NUL never appears in an environment's name.
const NO_ENVIRONMENT = "\u0000none";

async function lastIntent(): Promise<Record<string, unknown> | undefined> {
  return (await intents()).at(-1);
}

async function intentsSince(count: number): Promise<Record<string, unknown>[]> {
  return (await intents()).slice(count);
}

describe("the request editor", () => {
  before(async () => {
    await closeSettings();
    // The fixture catalog arrives first; a sample swapped in before it would be replaced by it.
    await waitForTree(FIXTURE_ROW_COUNT);
    await loadSample("http-ws", HTTP_NODES);
    await closeAll();
  });

  afterEach(async () => {
    if (await $("#ask-cancel").isExisting()) await $("#ask-cancel").click();
    if (await $("#close-confirm").isExisting()) await $("#close-discard").click();
    await closeAll();
  });

  // The specs share one app: hand the next one the fixture catalog it expects.
  after(async () => {
    await loadSample("ws", FIXTURE_ROW_COUNT);
    await waitForTree(FIXTURE_ROW_COUNT);
  });

  it("givenAnHttpRequest_whenOpened_thenTheBarShowsItsMethodUrlAndBody", async () => {
    await open("Login");
    await expect($("#request-editor")).toHaveAttribute("data-node", LOGIN_ID);
    await expect($("#request-method")).toHaveValue("POST");
    await expect($("#request-url")).toHaveValue(LOGIN_URL);
    await expect($("#breadcrumb")).toHaveText(expect.stringContaining("Login"));
    await expect($("#request-tab-body")).toHaveAttribute("aria-selected", "true");
    await expect($("#body-type")).toHaveValue("raw");
    await expect($("[data-editor='json-template'] .cm-content")).toHaveText(
      expect.stringContaining('"user_name": "admin"'),
    );
    await expect($("#request-save")).toBeDisabled();
  });

  it("givenAFormBodyUnderContent_whenItsBodyTabOpens_thenTheGridListsItsFields", async () => {
    await open("Signed Form");
    await $("#request-tab-body").click();
    await expect($("#body-type")).toHaveValue("urlencoded");
    const keys = $$("input[aria-label='field key']");
    await browser.waitUntil(async () => (await keys.length) === SIGNED_FORM_FIELDS.length, {
      timeoutMsg: "the grid never listed the fields of body.content",
    });
    expect(await keys.map((key) => key.getValue())).toEqual(SIGNED_FORM_FIELDS);
  });

  it("givenAnEditedUrl_whenSaved_thenTheSaveIntentCarriesTheEdit", async () => {
    await open("Login");
    await $("#request-url").setValue(EDITED_URL);
    await $("#request-tab-params").click();
    await expect($("#request-editor")).toHaveAttribute("data-dirty", "true");
    await expect($("#request-save")).toBeEnabled();

    await $("#request-save").click();
    await browser.waitUntil(async () => (await lastIntent())?.intent === "save", {
      timeoutMsg: "saving never reached the shell",
    });
    expect(await lastIntent()).toEqual({
      intent: "save",
      nodeId: LOGIN_ID,
      edits: [{ path: ["url"], value: EDITED_URL }],
    });
    await expect($("#request-editor")).toHaveAttribute("data-dirty", "false");
    await expect($("#request-url")).toHaveValue(EDITED_URL);
  });

  it("givenTheHeadersGrid_whenAHeaderIsAdded_thenItIsAnEditOfTheHeadersField", async () => {
    await open("Profile");
    await $("#request-tab-headers").click();
    const keys = (): ReturnType<typeof $$> => $$("input[aria-label='header key']");
    const existing = await keys().length;
    await $("input[aria-label='New header']").setValue("X-Trace");
    await browser.keys([Key.Enter]);
    await browser.waitUntil(async () => (await keys().length) === existing + 1, {
      timeoutMsg: "the added header never got a row",
    });
    await expect(keys()[existing]).toHaveValue("X-Trace");
    await expect($("#request-editor")).toHaveAttribute("data-dirty", "true");

    const value = $$("input[aria-label='header value']")[existing];
    await value.setValue("abc");
    await $("#request-tab-headers").click();
    await browser.waitUntil(async () => (await $$("input[aria-label='header value']")[existing].getValue()) === "abc");
    await expect($("input[type=checkbox][aria-label='Include X-Trace']")).toBeChecked();
  });

  it("givenTheSubTabs_whenEachIsPicked_thenItsPaneShows", async () => {
    await open("Login");
    await $("#request-tab-auth").click();
    await expect($("#auth-type")).toHaveValue("noauth");
    await $("#request-tab-scripts").click();
    await expect($("[data-editor='javascript'] .cm-content")).toHaveText('pm.test("it works", () => { ... })');
    await $("#script-phase-test").click();
    await expect($("[data-editor='javascript'] .cm-content")).toHaveText(expect.stringContaining("logged in"));
    await $("#request-tab-settings").click();
    await expect($("#request-name")).toBeDisplayed();
    await $("#request-tab-yaml").click();
    await expect($("[data-editor='yaml'] .cm-content")).toHaveText(expect.stringContaining("$kind: http-request"));
  });

  it("givenAYamlDraft_whenTheFormIsShown_thenItShowsTheDraftAndNotTheFile", async () => {
    await open("Login");
    await $("#request-tab-yaml").click();
    await $("[data-editor='yaml'] .cm-content").click();
    await browser.keys([MOD, "a"]);
    await browser.keys(`$kind: http-request\nname: Login\nmethod: PUT\nurl: "${EDITED_URL}"\n`);
    // Leaving the editor commits it; a click on another sub-tab would unmount it first.
    await $("#request-tab-yaml").click();
    await expect($("#request-editor")).toHaveAttribute("data-dirty", "true");
    await $("#request-tab-params").click();
    await expect($("#request-editor")).toHaveAttribute("data-dirty", "true");
    await expect($("#request-url")).toHaveValue(EDITED_URL);
    await expect($("#request-method")).toHaveValue("PUT");
  });

  it("givenARequest_whenSent_thenTheResponsePaneShowsTheRecordedExchange", async () => {
    await open("Login");
    const before = (await intents()).length;
    await $("#request-send").click();
    await expect($("#response-pane[data-status='done']")).toBeDisplayed();
    // QC is the workspace's only environment, so it is adopted the way core would run it. A send
    // from the editor is interactive: a client or bidi stream it opens stays open for more.
    expect(await intentsSince(before)).toEqual([
      { intent: "send", nodeId: LOGIN_ID, environment: "QC", interactive: true },
    ]);

    await expect($("#response-summary")).toHaveText(expect.stringContaining("200"));
    await expect($("#response-size")).toBeDisplayed();
    await expect($("#body-viewer .cm-content")).toHaveText(expect.stringContaining("SUCCESSFUL"));

    await $("#response-tab-tests").click();
    await expect($("#response-pane")).toHaveText(expect.stringContaining("2 passed"));
    await $("#response-tab-headers").click();
    await expect($("#response-pane")).toHaveText(expect.stringContaining("content-type"));
    await $("#response-tab-cookies").click();
    await expect($("#response-pane")).toHaveText(expect.stringContaining("sid"));
    await $("#response-tab-timeline").click();
    await expect($("#response-pane")).toHaveText(expect.stringContaining("/login"));

    await $("#toggle-console").click();
    await expect($("#console-drawer")).toBeDisplayed();
    expect(await $$("[data-console=call]").length).toBeGreaterThan(0);
    // The call detail opens and shuts by animation, and stays mounted until the shut has run.
    const opened = only(
      await held([
        { click: "[data-console=call] button[aria-expanded]" },
        { capture: "[data-console=call] > .overflow-hidden", property: "opacity", at: [0, DETAIL_MS] },
      ]),
      "the call detail opening",
    );
    // From nothing to its own height, fading in (`motion::open_height`).
    expect(Number(opened.samples[0].opacity)).toBe(0);
    expect(opened.samples[0].box.height).toBe(0);
    expect(Number(opened.samples[1].opacity)).toBe(1);
    expect(opened.samples[1].box.height).toBeGreaterThan(0);
    await $("[data-console=call] button[aria-expanded=true]").click();
    await expect($("[data-console=call] button[aria-expanded=false]")).toBeExisting();
    await expect($("[data-console=call] > .overflow-hidden")).not.toBeExisting();
    await $("#console-clear").click();
    expect(await $$("[data-console]").length).toBe(0);
    await $("#console-hide").click();
    await expect($("#console-drawer")).not.toBeDisplayed();
  });

  it("givenTheEnvironmentPicker_whenNoEnvironmentIsChosen_thenSendsCarryThatAnswer", async () => {
    await open("Profile");
    await expect($("#environment-select")).toHaveValue("QC");
    await pick("#environment-select", NO_ENVIRONMENT);
    expect(await lastIntent()).toEqual({ intent: "select-environment", environment: null });
    await $("#request-send").click();
    await browser.waitUntil(async () => (await lastIntent())?.intent === "send");
    expect(await lastIntent()).toEqual({
      intent: "send",
      nodeId: `${COLLECTION_ID}/Profile.request.yaml`,
      environment: null,
      interactive: true,
    });
    await expect($("#response-pane[data-status='done']")).toBeDisplayed();
    await pick("#environment-select", "QC");
    expect(await lastIntent()).toEqual({ intent: "select-environment", environment: "QC" });
  });

  it("givenThePlusButton_whenARequestIsNamed_thenItAsksTheEngineToCreateIt", async () => {
    await open("Login");
    await $("#create-node").click();
    await expect($("#ask-dialog")).toBeDisplayed();
    await expect($("#ask-submit")).toBeDisabled();
    await expect($("#ask-create-destination")).toHaveValue(COLLECTION_ID);
    await $("#ask-create-name").setValue("Orders");
    await $("#ask-submit").click();
    await expect($("#ask-dialog")).not.toBeExisting();
    expect(await lastIntent()).toEqual({
      intent: "apply",
      ops: [{ op: "create-request", parentId: COLLECTION_ID, name: "Orders", kind: "http-request" }],
    });
  });

  it("givenARow_whenRenamedFromItsMenu_thenTheDialogAsksAndTheRenameIsAnOp", async () => {
    await rightClick("Profile");
    await pickItem("Rename");
    await expect($("#ask-name")).toHaveValue("Profile");
    await $("#ask-name").setValue("Me");
    // The driver's keys are synthetic events, which never submit a form implicitly: click instead.
    await $("#ask-submit").click();
    await expect($("#ask-dialog")).not.toBeExisting();
    expect(await lastIntent()).toEqual({
      intent: "apply",
      ops: [{ op: "rename", targetId: `${COLLECTION_ID}/Profile.request.yaml`, name: "Me" }],
    });

    await rightClick("Profile");
    await pickItem("Delete");
    await expect($("#ask-dialog")).toHaveText(expect.stringContaining("The request file is removed from disk."));
    await $("#ask-submit").click();
    expect(await lastIntent()).toEqual({
      intent: "apply",
      ops: [{ op: "delete", targetId: `${COLLECTION_ID}/Profile.request.yaml` }],
    });
  });
});
