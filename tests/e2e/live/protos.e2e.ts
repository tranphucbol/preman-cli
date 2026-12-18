import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { $, $$, browser, expect } from "@wdio/globals";
import {
  closeAll,
  closeSettings,
  invoke,
  open,
  pick,
  pickItem,
  rightClick,
  tabState,
  waitForTree,
} from "../support.js";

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
const ECHO_SPEC = DECLARED[0] ?? "";
const COMMON_SPEC = REMOVED;
const COMMON_FILE = join(WORKSPACE, "src", "main", "proto", "echo", "common.proto");
// The requests whose schema.location is echo.proto, in the sidebar's order.
const ECHO_USERS = ["Ping", "Echo", "Deep Echo"];
// A field without its semicolon: the compile fails on the closing brace, line 5.
const BROKEN_COMMON = 'syntax = "proto3";\npackage test.echo;\nmessage Broken {\n  string text = 1\n}\n';
const BROKEN_LINE = 5;
// The debounce before a re-plan, the round trip and the paint: generous, a slow box only delays.
const PLAN_TIMEOUT_MS = 10_000;
// Every request in the collection fails to connect; the slowest is a refused gRPC channel.
const RUN_TIMEOUT_MS = 30_000;
// Every spec file starts its own app, so the first two tests meet a cold engine: it resolves the
// workspace's protos on first use, which a debug build on a loaded machine stretches past the
// default wait. Only those two calls wait this long; a hung engine still fails them.
const COLD_PROTOS_TIMEOUT_MS = 30_000;
const ECHO_FILE = join(WORKSPACE, ECHO_ID);
const ECHO_PROTO = "src/main/proto/echo/echo.proto";
const ECHO_LOCATION = "location: ../../../src/main/proto/echo/echo.proto";
const BROKEN_LOCATION = "location: ../../../src/main/proto/echo/broken.proto";
// Line 4 names a message without a name: the chip says the line, the popover the column.
const BROKEN_PROTO = 'syntax = "proto3";\npackage test.broken;\n\nmessage {\n';
const BROKEN_FILE = join(WORKSPACE, "src", "main", "proto", "echo", "broken.proto");
const NOT_LOADED = "Not loaded";
const BROKEN_SPEC = "../src/main/proto/echo/broken.proto";
// Undeclared in the fixture: the picker only meets it when it scans for protos.
const STREAM_METHOD = "test.echo.StreamService.Chat";
const CREATED_NAME = "Made With Ping";
const SIDEBAR_CREATED_NAME = "Made From The Sidebar";
const IN_WORKSPACE = "in this workspace";
const PING_FILE = join(WORKSPACE, "postman", "collections", "payment", "Ping.request.yaml");
// echo.proto declared through the link the Protos pane puts the workspace's own protos on.
const LINKED_ECHO = /\/Users\/Shared\/postman-protos\/\S+\/echo\.proto/;
// Off unless asked for, as in screenshots.e2e.ts: a picture for review, not an assertion.
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;
// A proto next to the declared ones, importing one of them root-relative as the fixture does.
// A new file, not the fixture's streaming.proto, which the picker's found-protos test counts.
const ADDED_FILE = join(WORKSPACE, "src", "main", "proto", "echo", "chunk.proto");
const ADDED_SPEC = "../src/main/proto/echo/chunk.proto";
const ADDED_PROTO =
  'syntax = "proto3";\npackage test.echo;\nimport "echo/common.proto";\nmessage Chunk {\n  string text = 1;\n}\n';
const UNNAMED_METHOD = "No Method Yet";
// An import root no declared proto sits in, so only a declared include dir finds it (record 090).
const PREMAN_CONFIG_FILE = join(WORKSPACE, ".postman", "preman.yaml");
const VENDOR_ROOT = join(WORKSPACE, "third_party", "proto");
const VENDOR_FILE = join(VENDOR_ROOT, "vendor", "money.proto");
const VENDOR_PROTO = 'syntax = "proto3";\npackage vendor;\nmessage Money {\n  int64 amount = 1;\n}\n';
const VENDOR_IMPORT = 'import "vendor/money.proto";\nmessage Priced {\n  vendor.Money price = 1;\n}\n';

/** What the next native dialog answers: the shell takes it instead of showing one. */
async function answerDialog(paths: string[]): Promise<void> {
  await invoke("e2e_answer_dialog", { answer: paths });
}

function text(selector: string): Promise<string> {
  return browser.execute((target: string) => document.querySelector(target)?.textContent ?? "", selector);
}

/** Waits for a row's health, which the engine answers apart from the list. */
async function waitForState(declared: string, state: string): Promise<void> {
  await browser.waitUntil(async () => (await attribute(`[data-spec="${declared}"]`, "data-state")) === state, {
    timeout: COLD_PROTOS_TIMEOUT_MS,
    timeoutMsg: `${declared} never read ${state}`,
  });
}

async function expand(declared: string): Promise<void> {
  const toggle = $(`[data-spec-toggle="${declared}"]`);
  if ((await toggle.getAttribute("aria-expanded")) !== "true") await toggle.click();
  await expect($(`[data-spec="${declared}"] [data-spec-detail]`)).toBeDisplayed();
}

/** The method paths the picker offers, in order: each row's id is `spec#methodPath`. */
function methodRows(): Promise<string[]> {
  return browser.execute(() =>
    [...document.querySelectorAll("#method-picker-rows [role=option]")].map(
      (row) => row.getAttribute("data-id")?.split("#").pop() ?? "",
    ),
  );
}

/** The file headings the unfiltered picker groups its methods under, in order. */
function groupHeadings(): Promise<string[]> {
  return browser.execute(() =>
    [...document.querySelectorAll("#method-picker-rows [data-group]")].map(
      (heading) => heading.getAttribute("data-group") ?? "",
    ),
  );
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
    // Electron's picker is its command palette: a dialog with a filter, not a bare list.
    await expect($("#method-picker")).toHaveAttribute("aria-label", "Pick a gRPC method");
    await expect($("#method-picker-input")).toBeFocused();
    await browser.waitUntil(async () => (await methodRows()).length === 2, {
      timeout: COLD_PROTOS_TIMEOUT_MS,
      timeoutMsg: "the methods never arrived",
    });
    expect(await methodRows()).toEqual([ECHO_METHOD, PING_METHOD]);

    // Filtered as the palette ranks, with the matched letters marked.
    await $("#method-picker-input").setValue("ping");
    await browser.waitUntil(async () => (await methodRows()).length === 1, { timeoutMsg: "the filter never applied" });
    expect(await methodRows()).toEqual([PING_METHOD]);
    expect(await $$("#method-picker-rows [role=option] .text-accent").length).toBe("ping".length);
    await browser.keys("Enter");
    await expect($("#method-picker")).not.toBeExisting();
    await expect($("#request-method-path")).toHaveValue(PING_METHOD);
    await expect($("#request-editor")).toHaveAttribute("data-dirty", "true");

    // Nothing matching says so, and Escape leaves the method as it was.
    await $("#request-pick-method").click();
    await $("#method-picker-input").setValue("echozzz");
    await expect($("#method-picker")).toHaveText(expect.stringContaining("Nothing matches."));
    await browser.keys("Escape");
    await expect($("#method-picker")).not.toBeExisting();
    await expect($("#request-method-path")).toHaveValue(PING_METHOD);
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
    // Declared relative to the workspace's own checkout: nothing to link, and no warning (record 087).
    for (const declared of DECLARED) {
      expect(await attribute(`[data-spec="${declared}"] [data-spec-place]`, "data-spec-place")).toBe("workspace");
      expect(await text(`[data-spec="${declared}"]`)).toContain(IN_WORKSPACE);
      expect(await text(`[data-spec="${declared}"]`)).not.toContain("not linked");
    }
    expect(await $("#protos-convert").isExisting()).toBe(false);
    expect(await text("#protos-link-local")).toBe("Put on shared links…");
    // No link yet, so the shared root has nothing to explain.
    expect(await $("#protos-links-note").isExisting()).toBe(false);
  });

  it("givenTheProtosOverlay_whenHealthArrives_thenEachRowSaysItCompilesAndWhoReadsIt", async () => {
    await waitForState(ECHO_SPEC, "ok");
    await waitForState(COMMON_SPEC, "ok");
    expect(await text(`[data-spec="${ECHO_SPEC}"] [data-spec-health]`)).toBe("2 methods");
    expect(await text(`[data-spec="${ECHO_SPEC}"] [data-spec-used]`)).toBe(`used by ${ECHO_USERS.length}`);
    expect(await text(`[data-spec="${COMMON_SPEC}"] [data-spec-health]`)).toBe("0 methods");
    expect(await text(`[data-spec="${COMMON_SPEC}"] [data-spec-used]`)).toBe("unused");

    await expand(ECHO_SPEC);
    const users = await browser.execute(() =>
      [...document.querySelectorAll("[data-spec-user]")].map((user) => user.textContent ?? ""),
    );
    expect(users).toEqual(ECHO_USERS);
    const roots = await browser.execute(() =>
      [...document.querySelectorAll("[data-spec-roots] li")].map((root) => root.textContent ?? ""),
    );
    expect(roots.at(-1)).toBe("(bundled google protos)");
    expect(roots).toContain(join(WORKSPACE, "src", "main", "proto"));
    expect(await $(`[data-spec="${ECHO_SPEC}"] [data-spec-failure]`).isExisting()).toBe(false);
  });

  it("givenAnImportThatStopsCompiling_whenReloaded_thenBothRowsSayWhereItFails", async () => {
    const original = readFileSync(COMMON_FILE, "utf8");
    writeFileSync(COMMON_FILE, BROKEN_COMMON);
    try {
      await $("#protos-reload").click();
      await waitForState(COMMON_SPEC, "failed");
      await waitForState(ECHO_SPEC, "failed");
      expect(await text(`[data-spec="${COMMON_SPEC}"] [data-spec-health]`)).toMatch(
        new RegExp(`^failed · ${BROKEN_LINE}:\\d+$`),
      );
      // echo.proto compiles; the failure is in what it imports, so the import is named.
      expect(await text(`[data-spec="${ECHO_SPEC}"] [data-spec-health]`)).toMatch(
        new RegExp(`^failed · common\\.proto:${BROKEN_LINE}:\\d+$`),
      );

      await expand(COMMON_SPEC);
      const failure = await text(`[data-spec="${COMMON_SPEC}"] [data-spec-failure]`);
      expect(failure).toContain("failed to load");
      expect(failure).toContain(`line ${BROKEN_LINE}, column`);
      expect(await text(`[data-spec="${COMMON_SPEC}"] [data-spec-location]`)).toMatch(
        new RegExp(`common\\.proto:${BROKEN_LINE}:\\d+$`),
      );
    } finally {
      writeFileSync(COMMON_FILE, original);
    }
    await $("#protos-reload").click();
    await waitForState(COMMON_SPEC, "ok");
    await waitForState(ECHO_SPEC, "ok");
  });

  it("givenProtosInTheWorkspace_whenPutOnSharedLinks_thenThePlanSaysWhyAndCancelKeepsThemRelative", async () => {
    const before = readFileSync(RESOURCES_FILE, "utf8");
    await $("#protos-link-local").click();
    await expect($("#protos-review")).toBeDisplayed();
    expect(await $$("#protos-review [data-planned]").length).toBe(DECLARED.length);
    expect(await $$("#protos-review [data-planned-link]").length).toBe(1);
    await expect($("#protos-link-reason")).toHaveText(expect.stringContaining("teammates' checkouts"));
    // The conversion is the request for links; staying relative is Cancel.
    await expect($("#protos-links-toggle")).not.toBeExisting();
    await $("#protos-cancel").click();
    await expect($("#protos-declared")).toBeDisplayed();
    expect(readFileSync(RESOURCES_FILE, "utf8")).toBe(before);
  });

  it("givenANewProtoInTheWorkspace_whenAdded_thenItIsDeclaredRelativeAndNotLinked", async () => {
    const before = readFileSync(RESOURCES_FILE, "utf8");
    writeFileSync(ADDED_FILE, ADDED_PROTO);
    try {
      await answerDialog([ADDED_FILE]);
      await $("#protos-add-files").click();
      await expect($("#protos-review")).toBeDisplayed({ wait: PLAN_TIMEOUT_MS });
      await expect($(`[data-planned="${ADDED_SPEC}"]`)).toHaveText(expect.stringContaining(IN_WORKSPACE));
      expect(await attribute(`[data-planned="${ADDED_SPEC}"]`, "data-writes")).toBe("true");
      expect(await $$("#protos-review [data-planned-link]").length).toBe(0);
      expect(await text("#protos-links-toggle")).toBe("Use a shared link instead");

      // The opt-in: the same file planned onto a link, then back to relative.
      await $("#protos-links-toggle").click();
      await browser.waitUntil(async () => (await attribute("[data-links]", "data-links")) === "true", {
        timeout: PLAN_TIMEOUT_MS,
        timeoutMsg: "the plan never put the proto on a link",
      });
      expect(await $$("#protos-review [data-planned-link]").length).toBe(1);
      await expect($("#protos-link-reason")).toHaveText(expect.stringContaining("teammates' checkouts"));
      expect(await text("#protos-links-toggle")).toBe("Keep them in this workspace");
      await $("#protos-links-toggle").click();
      await browser.waitUntil(async () => (await attribute("[data-links]", "data-links")) === "false", {
        timeout: PLAN_TIMEOUT_MS,
        timeoutMsg: "the plan never went back to relative",
      });
      expect(await $$("#protos-review [data-planned-link]").length).toBe(0);
      await expect($(`[data-planned="${ADDED_SPEC}"]`)).toHaveText(expect.stringContaining(IN_WORKSPACE));
      await $("#protos-apply").click();
      await expect($("#protos-declared")).toBeDisplayed({ wait: PLAN_TIMEOUT_MS });
      await waitForState(ADDED_SPEC, "ok");
      expect(readFileSync(RESOURCES_FILE, "utf8")).toContain(ADDED_SPEC);
      expect(readFileSync(RESOURCES_FILE, "utf8")).not.toContain("postman-protos");
      expect(await attribute(`[data-spec="${ADDED_SPEC}"] [data-spec-place]`, "data-spec-place")).toBe("workspace");
    } finally {
      writeFileSync(RESOURCES_FILE, before);
      rmSync(ADDED_FILE, { force: true });
    }
    await $("#protos-reload").click();
    await browser.waitUntil(async () => (await $$("[data-spec]").length) === DECLARED.length, {
      timeout: PLAN_TIMEOUT_MS,
      timeoutMsg: "the added proto stayed in the list",
    });
  });

  it("givenProtosPutOnALink_whenApplied_thenTheLinkSaysHowManyCompile", async () => {
    const before = readFileSync(RESOURCES_FILE, "utf8");
    try {
      await $("#protos-link-local").click();
      await expect($("#protos-review")).toBeDisplayed({ wait: PLAN_TIMEOUT_MS });
      await $("#protos-apply").click();
      await expect($("#protos-declared")).toBeDisplayed({ wait: PLAN_TIMEOUT_MS });
      // The link is at the workspace's checkout, so root-relative imports resolve through it.
      await browser.waitUntil(
        async () =>
          (await attribute("[data-link-compiles]", "data-link-compiles")) === `${DECLARED.length}/${DECLARED.length}`,
        { timeout: COLD_PROTOS_TIMEOUT_MS, timeoutMsg: "the link never said its protos compile" },
      );
      expect(await text("[data-link-compiles]")).toBe(`${DECLARED.length} of ${DECLARED.length} compile`);
      await expect($("#protos-links-note")).toHaveText(
        expect.stringContaining("resolve the same path on every machine"),
      );
      expect(readFileSync(RESOURCES_FILE, "utf8")).toContain("/Users/Shared/postman-protos/");
    } finally {
      writeFileSync(RESOURCES_FILE, before);
    }
    await $("#protos-reload").click();
    await browser.waitUntil(
      async () => (await attribute(`[data-spec="${ECHO_SPEC}"] [data-spec-place]`, "data-spec-place")) === "workspace",
      {
        timeout: PLAN_TIMEOUT_MS,
        timeoutMsg: "the relative declarations never came back",
      },
    );
  });

  it("givenProtosLinkedIntoTheWorkspace_whenOneIsUnlinked_thenItAndTheRequestsNamingItAreRelativeAgain", async () => {
    const before = readFileSync(RESOURCES_FILE, "utf8");
    const ping = readFileSync(PING_FILE, "utf8");
    try {
      // What a workspace converted before record 087 looks like: its own protos on a link, and a
      // request the picker of then pointed through it.
      await $("#protos-link-local").click();
      await expect($("#protos-review")).toBeDisplayed({ wait: PLAN_TIMEOUT_MS });
      await $("#protos-apply").click();
      await expect($("#protos-declared")).toBeDisplayed({ wait: PLAN_TIMEOUT_MS });
      const linked = LINKED_ECHO.exec(readFileSync(RESOURCES_FILE, "utf8"))?.[0] ?? "";
      expect(linked).not.toBe("");
      writeFileSync(PING_FILE, ping.replace(ECHO_LOCATION, `location: ${linked}`));

      const unlink = `[data-spec-unlink="${linked}"]`;
      await expect($(unlink)).toBeExisting({ wait: PLAN_TIMEOUT_MS });
      expect(await $$("[data-spec-unlink]").length).toBe(DECLARED.length);
      expect(await attribute(unlink, "title")).toContain(ECHO_SPEC);
      if (SCREENSHOT_DIR) {
        mkdirSync(SCREENSHOT_DIR, { recursive: true });
        await browser.saveScreenshot(join(SCREENSHOT_DIR, "protos-pane-unlink.png"));
      }
      await $(`${unlink} button`).click();
      await browser.waitUntil(
        async () =>
          (await attribute(`[data-spec="${ECHO_SPEC}"] [data-spec-place]`, "data-spec-place")) === "workspace",
        { timeout: PLAN_TIMEOUT_MS, timeoutMsg: "the unlinked proto never read as in this workspace" },
      );
      const resources = readFileSync(RESOURCES_FILE, "utf8");
      expect(resources).toContain(`- ${ECHO_SPEC}\n`);
      expect(resources).not.toContain(linked);
      // The request names the file from its own folder, as the fixture always did.
      expect(readFileSync(PING_FILE, "utf8")).toBe(ping);
      // The other proto is still on the link, and still offers the same.
      expect(await $$("[data-spec-unlink]").length).toBe(DECLARED.length - 1);
    } finally {
      writeFileSync(RESOURCES_FILE, before);
      writeFileSync(PING_FILE, ping);
    }
    await $("#protos-reload").click();
    await browser.waitUntil(async () => (await $$("[data-spec-unlink]").length) === 0, {
      timeout: PLAN_TIMEOUT_MS,
      timeoutMsg: "the relative declarations never came back",
    });
  });

  it("givenAFolderWithoutProtos_whenAdded_thenThePaneSaysSo", async () => {
    const empty = mkdtempSync(join(tmpdir(), "preman-no-protos-"));
    await answerDialog([empty]);
    await $("#protos-add-folder").click();
    await expect($("#protos-pane [role=alert]")).toHaveText(expect.stringContaining(`No .proto files under ${empty}.`));
  });

  it("givenAnImportOutsideEveryDerivedRoot_whenItsDirIsAdded_thenTheProtoCompilesAndPremanYamlNamesIt", async () => {
    const original = readFileSync(COMMON_FILE, "utf8");
    mkdirSync(join(VENDOR_ROOT, "vendor"), { recursive: true });
    writeFileSync(VENDOR_FILE, VENDOR_PROTO);
    writeFileSync(COMMON_FILE, original.replace("package test.echo;\n", `package test.echo;\n${VENDOR_IMPORT}`));
    try {
      await $("#protos-reload").click();
      await waitForState(COMMON_SPEC, "failed");

      await answerDialog([VENDOR_ROOT]);
      await $("#protos-add-include-dir").click();
      await expect($("[data-include-dir]")).toBeExisting({ wait: PLAN_TIMEOUT_MS });
      const declared = await attribute("[data-include-dir]", "data-include-dir");
      expect(declared).toMatch(/third_party\/proto$/);
      expect(await attribute("[data-include-dir]", "data-exists")).toBe("true");
      expect(await text("#protos-declared")).toContain("Include dirs (1)");
      expect(readFileSync(PREMAN_CONFIG_FILE, "utf8")).toBe(`protos:\n  includeDirs:\n    - ${declared}\n`);
      await waitForState(COMMON_SPEC, "ok");

      // Declared dirs come after the derived ones and before the bundled google protos.
      await expand(COMMON_SPEC);
      const roots = await browser.execute(() =>
        [...document.querySelectorAll("[data-spec-roots] li")].map((root) => root.textContent ?? ""),
      );
      expect(roots.at(-1)).toBe("(bundled google protos)");
      expect(roots.at(-2)).toMatch(/third_party\/proto$/);
      if (SCREENSHOT_DIR) {
        mkdirSync(SCREENSHOT_DIR, { recursive: true });
        await browser.saveScreenshot(join(SCREENSHOT_DIR, "protos-pane-include-dir.png"));
      }

      // Gone from disk, it stays declared and says so, and the import fails again.
      rmSync(join(WORKSPACE, "third_party"), { recursive: true, force: true });
      await $("#protos-reload").click();
      await waitForState(COMMON_SPEC, "failed");
      await browser.waitUntil(async () => (await attribute("[data-include-dir]", "data-exists")) === "false", {
        timeout: PLAN_TIMEOUT_MS,
        timeoutMsg: "the missing include dir never read as missing",
      });
      expect(await text("[data-include-dir]")).toContain("not on disk");
      expect(await $(`[data-spec="${COMMON_SPEC}"] [data-root-missing="true"]`).isExisting()).toBe(true);
      if (SCREENSHOT_DIR) {
        await browser.saveScreenshot(join(SCREENSHOT_DIR, "protos-pane-include-dir-missing.png"));
      }

      await $(`[aria-label="Remove ${declared}"]`).click();
      await expect($("[data-include-dir]")).not.toBeExisting({ wait: PLAN_TIMEOUT_MS });
      // The key was the file's only content, so nothing is left of it.
      expect(readFileSync(PREMAN_CONFIG_FILE, "utf8")).toBe("");
    } finally {
      writeFileSync(COMMON_FILE, original);
      rmSync(join(WORKSPACE, "third_party"), { recursive: true, force: true });
      rmSync(PREMAN_CONFIG_FILE, { force: true });
    }
    await $("#protos-reload").click();
    await waitForState(COMMON_SPEC, "ok");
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

  it("givenAProtosUser_whenClicked_thenItsRequestOpensAndTheOverlayCloses", async () => {
    await $("#request-manage-protos").click();
    await waitForState(ECHO_SPEC, "ok");
    await expand(ECHO_SPEC);
    await $(`[data-spec="${ECHO_SPEC}"] [data-spec-user]:last-child`).click();
    await expect($("#protos-pane")).not.toBeExisting();
    await browser.waitUntil(async () => (await tabState()).active === ECHO_USERS.at(-1), {
      timeoutMsg: "the clicked request never became the active tab",
    });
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

  it("givenEcho_whenOpened_thenTheChipNamesItsProtoAndSaysItLoads", async () => {
    await closeAll();
    await open("Echo");
    await expect($("#request-proto")).toHaveAttribute("data-health", "ok", { wait: COLD_PROTOS_TIMEOUT_MS });
    await expect($("#request-proto")).toHaveText("echo.proto");
    await $("#request-proto").click();
    await expect($("#proto-popover")).toBeDisplayed();
    await expect($("#proto-heading")).toHaveText("echo.proto · 2 methods");
    await expect($("#proto-path")).toHaveText(ECHO_PROTO);
    await expect($("#proto-health")).toHaveText(expect.stringContaining("Loads."));
    await browser.keys("Escape");
    await expect($("#proto-popover")).not.toBeExisting();
  });

  it("givenEchosChip_whenManageProtosIsPressed_thenThePaneOpensOnItsProtoUnfolded", async () => {
    await $("#request-proto").click();
    await expect($("#proto-show")).toHaveText("Manage protos");
    await $("#proto-show").click();
    await expect($("#proto-popover")).not.toBeExisting();
    await expect($("#protos-pane")).toBeDisplayed();
    await expect($(`[data-spec="${ECHO_SPEC}"]`)).toHaveAttribute("data-focused", "true");
    expect(await $(`[data-spec="${COMMON_SPEC}"]`).getAttribute("data-focused")).toBeNull();
    await expect($(`[data-spec="${ECHO_SPEC}"] [data-spec-detail]`)).toBeDisplayed({ wait: COLD_PROTOS_TIMEOUT_MS });
    await expect($(`[data-spec-toggle="${ECHO_SPEC}"]`)).toHaveAttribute("aria-expanded", "true");
    if (SCREENSHOT_DIR) {
      mkdirSync(SCREENSHOT_DIR, { recursive: true });
      await browser.saveScreenshot(join(SCREENSHOT_DIR, "proto-chip-manage-protos.png"));
    }
    await $("#protos-close").click();
    await expect($("#protos-pane")).not.toBeExisting();
  });

  it("givenAMissingProtoWithADescriptor_whenOpened_thenTheChipWarnsOfTheFallback", async () => {
    await open("Descriptor Only");
    await expect($("#request-proto")).toHaveAttribute("data-health", "warn", { wait: PLAN_TIMEOUT_MS });
    await expect($("#request-proto")).toHaveText(expect.stringContaining("· missing"));
    await $("#request-proto").click();
    await expect($("#proto-health")).toHaveText(expect.stringContaining("schema file not found"));
    await expect($("#proto-health")).toHaveText(expect.stringContaining("falls back to the methodDescriptor"));
    await browser.keys("Escape");
    await closeAll();
  });

  it("givenABrokenProto_whenChosenFromTheChip_thenItSaysWhereAndSaveWritesOnlyTheLocation", async () => {
    const broken = BROKEN_FILE;
    writeFileSync(broken, BROKEN_PROTO);
    const before = readFileSync(ECHO_FILE, "utf8");
    await open("Echo");
    await expect($("#request-proto")).toHaveAttribute("data-health", "ok", { wait: PLAN_TIMEOUT_MS });
    await answerDialog([broken]);
    await $("#request-proto").click();
    await $("#proto-choose").click();
    // broken.proto is not declared, so the Protos overlay opens with it staged for review.
    await expect($("#protos-review")).toBeDisplayed({ wait: PLAN_TIMEOUT_MS });
    await $("#protos-cancel").click();
    await $("#protos-close").click();
    await expect($("#protos-pane")).not.toBeExisting();

    await expect($("#request-proto")).toHaveAttribute("data-health", "danger", { wait: PLAN_TIMEOUT_MS });
    await expect($("#request-proto")).toHaveText("broken.proto · line 4");
    await $("#request-proto").click();
    await expect($("#proto-place")).toHaveText(expect.stringContaining("broken.proto, line 4"));
    await browser.keys("Escape");

    await $("#request-save").click();
    await expect($("#request-editor")).toHaveAttribute("data-dirty", "false");
    await browser.waitUntil(() => readFileSync(ECHO_FILE, "utf8") !== before, {
      timeout: PLAN_TIMEOUT_MS,
      timeoutMsg: "the location was never written",
    });
    expect(readFileSync(ECHO_FILE, "utf8")).toBe(before.replace(ECHO_LOCATION, BROKEN_LOCATION));
    writeFileSync(ECHO_FILE, before);
    await closeAll();
  });

  it("givenTheCreateDialog_whenAGrpcRequestIsMadeWithAMethod_thenItsFileNamesTheMethodAndItsProto", async () => {
    await open("Echo");
    await $("#create-node").click();
    await $("label=gRPC request").click();
    await expect($("#ask-create-method")).toBeDisplayed();
    await $("#ask-create-method").click();
    await expect($("#ask-create-method-list")).toBeDisplayed();
    const values = await browser.execute(() =>
      [...document.querySelectorAll<HTMLElement>("#ask-create-method-list [role=option]")].map(
        (option) => option.dataset.value ?? "",
      ),
    );
    const ping = values.find((value) => value.endsWith(`#${PING_METHOD}`)) ?? "";
    expect(ping).not.toBe("");
    await pick("#ask-create-method", ping);
    await $("#ask-create-name").setValue(CREATED_NAME);
    await $("#ask-submit").click();
    await expect($("#ask-dialog")).not.toBeExisting();
    const created = join(WORKSPACE, "postman", "collections", "payment", `${CREATED_NAME}.request.yaml`);
    await browser.waitUntil(() => existsSync(created) && readFileSync(created, "utf8").includes(PING_METHOD), {
      timeout: PLAN_TIMEOUT_MS,
      timeoutMsg: "the created request never named its method",
    });
    expect(readFileSync(created, "utf8")).toContain(ECHO_LOCATION);
    await expect($("#request-method-path")).toHaveValue(PING_METHOD);
    await expect($("#request-proto")).toHaveAttribute("data-health", "ok", { wait: PLAN_TIMEOUT_MS });
  });

  it("givenTheSidebarsNewGrpcRequest_whenMadeWithAMethod_thenItsFileNamesTheMethodAndItsProto", async () => {
    await rightClick("payment");
    await pickItem("New request");
    await pickItem("gRPC");
    await expect($("#ask-method")).toBeDisplayed();
    await $("#ask-method").click();
    await expect($("#ask-method-list")).toBeDisplayed();
    const values = await browser.execute(() =>
      [...document.querySelectorAll<HTMLElement>("#ask-method-list [role=option]")].map(
        (option) => option.dataset.value ?? "",
      ),
    );
    const ping = values.find((value) => value.endsWith(`#${PING_METHOD}`)) ?? "";
    expect(ping).not.toBe("");
    await pick("#ask-method", ping);
    await $("#ask-name").setValue(SIDEBAR_CREATED_NAME);
    await $("#ask-submit").click();
    await expect($("#ask-dialog")).not.toBeExisting();
    const created = join(WORKSPACE, "postman", "collections", "payment", `${SIDEBAR_CREATED_NAME}.request.yaml`);
    await browser.waitUntil(() => existsSync(created) && readFileSync(created, "utf8").includes(PING_METHOD), {
      timeout: PLAN_TIMEOUT_MS,
      timeoutMsg: "the request made from the sidebar never named its method",
    });
    expect(readFileSync(created, "utf8")).toContain(ECHO_LOCATION);
    await expect($("#request-method-path")).toHaveValue(PING_METHOD);
    await expect($("#request-proto")).toHaveAttribute("data-health", "ok", { wait: PLAN_TIMEOUT_MS });
  });

  it("givenARequestWithoutAMethod_whenSent_thenItAsksForOneAndOffersThePicker", async () => {
    await $("#create-node").click();
    await $("label=gRPC request").click();
    await $("#ask-create-name").setValue(UNNAMED_METHOD);
    await $("#ask-submit").click();
    await expect($("#ask-dialog")).not.toBeExisting();
    await expect($("#request-editor")).toHaveAttribute("data-node", expect.stringContaining(UNNAMED_METHOD));
    await expect($("#request-proto")).toHaveAttribute("data-health", "none", { wait: PLAN_TIMEOUT_MS });
    await expect($("#request-proto")).toHaveText("choose a proto");

    await $("#request-send").click();
    await expect($("#pick-method-first")).toBeDisplayed();
    await expect($("#pick-method-first")).toHaveText(expect.stringContaining("Pick a method first."));
    await expect($("#response-failure")).not.toBeExisting();
    await $("#pick-method-first-open").click();
    await expect($("#method-picker")).toBeDisplayed();
    await browser.waitUntil(async () => (await methodRows()).length === 2, {
      timeout: PLAN_TIMEOUT_MS,
      timeoutMsg: "the methods never arrived",
    });
    await browser.keys("Escape");
    await expect($("#method-picker")).not.toBeExisting();
  });

  it("givenADeclaredProtoThatDoesNotLoad_whenThePickerOpens_thenItsRowSaysWhereAndOpensProtos", async () => {
    const before = readFileSync(RESOURCES_FILE, "utf8");
    writeFileSync(BROKEN_FILE, BROKEN_PROTO);
    writeFileSync(RESOURCES_FILE, before.replace(`    - ${REMOVED}\n`, `    - ${REMOVED}\n    - ${BROKEN_SPEC}\n`));
    try {
      await open("Echo");
      await expect($("#request-method-path")).toHaveValue(ECHO_METHOD);
      await $("#request-pick-method").click();
      await browser.waitUntil(async () => (await methodRows()).length === 3, {
        timeout: PLAN_TIMEOUT_MS,
        timeoutMsg: "the broken proto never got its row",
      });
      // Methods under their file's heading, the file that does not load after them under its own.
      expect(await methodRows()).toEqual([ECHO_METHOD, PING_METHOD, BROKEN_FILE]);
      expect(await groupHeadings()).toEqual([ECHO_PROTO, NOT_LOADED]);
      const row = `#method-picker-rows [data-kind=proto][data-id="${BROKEN_FILE}"]`;
      await expect($(row)).toHaveText(expect.stringContaining("failed · 4:"));
      // The failure is the row's, not the window's.
      await expect($("#failure-alert [role=alert]")).not.toBeExisting();
      expect(await text("#failure-alert")).not.toContain("broken.proto");

      await $(row).click();
      await expect($("#method-picker")).not.toBeExisting();
      await expect($("#protos-pane")).toBeDisplayed();
      await $("#protos-close").click();
      await expect($("#protos-pane")).not.toBeExisting();
    } finally {
      writeFileSync(RESOURCES_FILE, before);
      // The checkout scan would find it and list it beside what the next test reads.
      rmSync(BROKEN_FILE, { force: true });
    }
  });

  it("givenAWorkspaceDeclaringNoProtos_whenThePickerOpens_thenItOffersTheProtosFoundAndTheirReviewCompilesThem", async () => {
    const before = readFileSync(RESOURCES_FILE, "utf8");
    writeFileSync(RESOURCES_FILE, before.replace(/localResources:\n {2}specs:\n( {4}- .*\n)+/, ""));
    try {
      await $("#request-pick-method").click();
      await expect($("#method-picker-notice")).toHaveAttribute("data-notice", "no-protos", { wait: PLAN_TIMEOUT_MS });
      await expect($("#method-picker-notice")).toHaveText(
        expect.stringContaining("This workspace declares no protos."),
      );
      await browser.waitUntil(async () => (await methodRows()).includes(ECHO_METHOD), {
        timeout: PLAN_TIMEOUT_MS,
        timeoutMsg: "the found protos' methods never arrived",
      });
      // Found, not declared: each file's heading says so, and streaming methods are marked.
      expect((await groupHeadings()).every((heading) => heading.endsWith("· not declared"))).toBe(true);
      await expect($(`#method-picker-rows [data-id$="#${STREAM_METHOD}"]`)).toHaveText(
        expect.stringContaining("streaming, not supported"),
      );
      await expect($("#method-picker")).not.toHaveText(expect.stringContaining("Nothing matches."));

      // The request's own echo.proto is offered with the two the walk found, not left behind.
      await expect($("#method-picker-declare-found")).toHaveText("Declare the 3 found");
      await $("#method-picker-declare-found").click();
      await expect($("#method-picker")).not.toBeExisting();
      await expect($("#protos-review")).toBeDisplayed({ wait: PLAN_TIMEOUT_MS });
      expect(await $$("#protos-review [data-planned]").length).toBeGreaterThan(0);
      // Declared relative, and compiled with the roots the plan sets up: echo.proto's
      // root-relative import of echo/common.proto resolves before anything is written (record 087).
      const planned = await browser.execute(() =>
        [...document.querySelectorAll<HTMLElement>("#protos-review [data-planned]")].map((row) => ({
          declared: row.dataset.planned ?? "",
          loads: row.dataset.loads ?? "",
          text: row.textContent ?? "",
        })),
      );
      for (const row of planned) {
        expect(row.declared.startsWith("../src/main/proto/")).toBe(true);
        expect(row.loads).toBe("true");
        expect(row.text).toContain(IN_WORKSPACE);
      }
      expect(await $$("#protos-review [data-planned-link]").length).toBe(0);
      await $("#protos-cancel").click();
      await $("#protos-close").click();
      await expect($("#protos-pane")).not.toBeExisting();
    } finally {
      writeFileSync(RESOURCES_FILE, before);
    }
  });
});
