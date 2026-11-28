import { existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { $, $$, browser, expect } from "@wdio/globals";
import { closeAll, closeSettings, invoke, open, pickItem, rightClick, waitForTree } from "../support.js";

// The proto calls, the three surfaces built on them and the runner, against the real workspace.
// The spec file has its own copy of the workspace (wdio.live.conf.ts).
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const RESOURCES_FILE = join(WORKSPACE, ".postman", "resources.yaml");
const FIXTURE_ROW_COUNT = 7;
const ECHO_ID = "postman/collections/payment/Echo.request.yaml";
const ECHO_METHOD = "test.echo.EchoService.Echo";
const PING_METHOD = "test.echo.EchoService.Ping";
const DECLARED = ["../src/main/proto/echo/echo.proto", "../src/main/proto/echo/common.proto"];
const REMOVED = DECLARED[1] ?? "";
// The debounce before a re-plan, the round trip and the paint: generous, a slow box only delays.
const PLAN_TIMEOUT_MS = 10_000;
// Every request in the collection fails to connect; the slowest is a refused gRPC channel.
const RUN_TIMEOUT_MS = 30_000;
// Every spec file starts its own app, so the first two tests meet a cold engine: it resolves the
// workspace's protos on first use, which a debug build on a loaded machine stretches past the
// default wait. Only those two calls wait this long; a hung engine still fails them.
const COLD_PROTOS_TIMEOUT_MS = 30_000;

/** What the next native dialog answers: the shell takes it instead of showing one. */
async function answerDialog(paths: string[]): Promise<void> {
  await invoke("e2e_answer_dialog", { answer: paths });
}

function text(selector: string): Promise<string> {
  return browser.execute((target: string) => document.querySelector(target)?.textContent ?? "", selector);
}

function attribute(selector: string, name: string): Promise<string> {
  return browser.execute(
    (target: string, key: string) => document.querySelector(target)?.getAttribute(key) ?? "",
    selector,
    name,
  );
}

describe("protos, the command and the runner in a real workspace", () => {
  before(async () => {
    expect(WORKSPACE).not.toBe("");
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
  });

  after(closeAll);

  it("givenAGrpcRequest_whenTheMethodPickerOpens_thenItListsTheWorkspacesMethods", async () => {
    await open("Echo");
    await expect($("#request-editor")).toHaveAttribute("data-node", ECHO_ID);
    // The toolbar is painted before the document arrives and painted again after: wait for the
    // fields, or the click opens a picker the second paint throws away.
    await expect($("#request-method-path")).toHaveValue(ECHO_METHOD);
    await $("#request-pick-method").click();
    await expect($("#method-picker")).toBeDisplayed({ wait: COLD_PROTOS_TIMEOUT_MS });
    const methods = await browser.execute(() =>
      [...document.querySelectorAll("#method-picker [role=option] .font-mono")].map((item) => item.textContent ?? ""),
    );
    expect(methods).toEqual([ECHO_METHOD, PING_METHOD]);

    for (const option of await $$("#method-picker [role=option]")) {
      if ((await option.getText()).startsWith(PING_METHOD)) await option.click();
    }
    await expect($("#method-picker")).not.toBeExisting();
    await expect($("#request-method-path")).toHaveValue(PING_METHOD);
    await expect($("#request-editor")).toHaveAttribute("data-dirty", "true");
  });

  it("givenAMethod_whenAnExampleIsGenerated_thenTheMessageIsTheEnginesSkeleton", async () => {
    await $("#request-method-path").setValue(ECHO_METHOD);
    await $("#request-authority").click();
    await $("#request-tab-body").click();
    await $("#request-generate").click();
    // The message is not empty, so replacing it is confirmed first.
    await expect($("#ask-dialog")).toBeDisplayed();
    await $("#ask-submit").click();
    await browser.waitUntil(async () => (await text("#request-editor .cm-content")).includes("MODE_UNSPECIFIED"), {
      timeout: COLD_PROTOS_TIMEOUT_MS,
      timeoutMsg: "the message never became the skeleton",
    });
    const message = await text("#request-editor .cm-content");
    expect(message).toContain('"amount": "0"');
    expect(message).not.toContain("{{greeting}}");
  });

  it("givenTheCommandAside_whenOpened_thenItFollowsTheDraftAndCloses", async () => {
    await $("#request-command").click();
    await expect($("#command-pane")).toBeDisplayed();
    await browser.waitUntil(async () => (await attribute("#command-text", "data-command")).startsWith("grpcurl"), {
      timeout: PLAN_TIMEOUT_MS,
      timeoutMsg: "the aside never planned a grpcurl command",
    });
    expect(await text("#command-title")).toBe("grpcurl");
    // grpcurl names the method as service/method.
    expect(await attribute("#command-text", "data-command")).toContain("test.echo.EchoService/Echo");
    await expect($("#request-command")).toHaveAttribute("aria-label", "Hide the command");

    // The unsaved edit is what the command says: the draft goes with every plan.
    await $("#request-authority").setValue("localhost:6553");
    await $("#request-method-path").click();
    await browser.waitUntil(async () => (await attribute("#command-text", "data-command")).includes("localhost:6553"), {
      timeout: PLAN_TIMEOUT_MS,
      timeoutMsg: "the command never followed the draft",
    });

    await $("#command-close").click();
    await expect($("#command-pane")).not.toBeExisting();
    await expect($("#request-command")).toHaveAttribute("aria-label", "Copy as grpcurl");
  });

  it("givenTheProtosOverlay_whenOpened_thenItListsTheDeclaredProtos", async () => {
    await $("#request-manage-protos").click();
    await expect($("#protos-pane")).toBeDisplayed();
    await expect($("#protos-declared")).toBeDisplayed();
    const specs = await browser.execute(() =>
      [...document.querySelectorAll("[data-spec]")].map((row) => row.getAttribute("data-spec") ?? ""),
    );
    expect(specs).toEqual(DECLARED);
    for (const declared of DECLARED) {
      expect(await text(`[data-spec="${declared}"]`)).toContain("not linked");
    }
    expect(await text("#protos-convert")).toBe(`Move ${DECLARED.length} onto links…`);
  });

  it("givenUnlinkedProtos_whenMovedOntoLinks_thenThePlanIsReviewedBeforeAnythingIsWritten", async () => {
    const before = readFileSync(RESOURCES_FILE, "utf8");
    await $("#protos-convert").click();
    await expect($("#protos-review")).toBeDisplayed();
    expect(await $$("#protos-review [data-planned]").length).toBe(DECLARED.length);
    expect(await $$("#protos-review [data-planned-link]").length).toBeGreaterThan(0);
    expect(await text("#protos-review-summary")).toMatch(/resources\.yaml|decide above/);
    await $("#protos-cancel").click();
    await expect($("#protos-declared")).toBeDisplayed();
    expect(readFileSync(RESOURCES_FILE, "utf8")).toBe(before);
  });

  it("givenAFolderWithoutProtos_whenAdded_thenThePaneSaysSo", async () => {
    const empty = mkdtempSync(join(tmpdir(), "preman-no-protos-"));
    await answerDialog([empty]);
    await $("#protos-add-folder").click();
    await expect($("#protos-pane [role=alert]")).toHaveText(expect.stringContaining(`No .proto files under ${empty}.`));
  });

  it("givenADeclaredProto_whenRemoved_thenResourcesYamlLosesItsLine", async () => {
    const before = readFileSync(RESOURCES_FILE, "utf8");
    await $(`[aria-label="Remove ${REMOVED}"]`).click();
    await browser.waitUntil(async () => (await $$("[data-spec]").length) === DECLARED.length - 1, {
      timeout: PLAN_TIMEOUT_MS,
      timeoutMsg: "the removed proto stayed in the list",
    });
    expect(readFileSync(RESOURCES_FILE, "utf8")).not.toContain(REMOVED);

    // Put it back from outside, as an editor would, and read the list again.
    writeFileSync(RESOURCES_FILE, before);
    await $("#protos-reload").click();
    await browser.waitUntil(async () => (await $$("[data-spec]").length) === DECLARED.length, {
      timeout: PLAN_TIMEOUT_MS,
      timeoutMsg: "the restored proto never came back",
    });
    await $("#protos-close").click();
    await expect($("#protos-pane")).not.toBeExisting();
    await expect($("#request-editor")).toBeDisplayed();
  });

  it("givenACollection_whenRunFromTheRunner_thenEveryRequestIsListedAndTheReportIsSaved", async () => {
    await rightClick("payment");
    await pickItem("Run…");
    await expect($("#runner-pane")).toBeDisplayed();
    await expect($("#runner-name")).toHaveText("payment");
    await expect($("#runner-export-json")).toBeDisabled();
    await $("#runner-run").click();
    await expect($("#runner-pane[data-status='done']")).toBeDisplayed({ wait: RUN_TIMEOUT_MS });
    await expect($("#runner-summary")).toBeDisplayed();
    expect(await $$("#runner-list [data-item]").length).toBeGreaterThan(0);
    await expect($("#runner-exit")).toBeDisplayed();

    // A row shows its response beside the list.
    await $("#runner-list [data-item]").click();
    await expect($("#runner-detail #response-pane")).toBeExisting();

    // The report is core/report's group JSON, written where the save dialog says.
    const saved = join(mkdtempSync(join(tmpdir(), "preman-report-")), "payment.json");
    await expect($("#runner-export-json")).toBeEnabled();
    await answerDialog([saved]);
    await $("#runner-export-json").click();
    await browser.waitUntil(() => existsSync(saved), {
      timeout: RUN_TIMEOUT_MS,
      timeoutMsg: "the report was never saved",
    });
    const report = JSON.parse(readFileSync(saved, "utf8")) as { group?: string; items?: unknown[] };
    expect(report.group).toBe("payment");
    expect(report.items?.length).toBeGreaterThan(0);
    await expect($("#runner-pane [role=alert]")).not.toBeExisting();
    await $("#runner-close").click();
    await expect($("#runner-pane")).not.toBeExisting();
  });
});
