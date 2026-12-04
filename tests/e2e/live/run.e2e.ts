import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { $, browser, expect } from "@wdio/globals";
import { closeAll, closeSettings, open, waitForTree } from "../support.js";

// A send from the real workspace runs through preman-runner (ADR-039), not the stub's replay.
// Nothing listens on the fixture's configured gRPC port, so the run's one outcome is a transport
// failure.
const FIXTURE_ROW_COUNT = 7;
const ECHO_ID = "postman/collections/payment/Echo.request.yaml";
const DESCRIPTOR_ONLY_ID = "postman/collections/payment/Descriptor Only.request.yaml";
// One segment: the parser wants <package>.<Service>.<Method>, so the run stops before sending.
const UNPARSABLE_METHOD = "Echo";
// Ping's proto imports this one; a missing import under it fails the load with a long list of the
// include dirs tried, taller than the response pane.
const COMMON_PROTO = join(process.env.PREMAN_WORKSPACE ?? "", "src/main/proto/echo/common.proto");
const MISSING_IMPORT = 'import "nope/missing.proto";';
const PROTO_SYNTAX = 'syntax = "proto3";';

describe("a run in a real workspace", () => {
  before(async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
  });

  after(closeAll);

  it("givenAGrpcCallThatCannotConnect_whenSent_thenTheRunnerReportsTheFailure", async () => {
    await open("Echo");
    await expect($("#request-editor")).toHaveAttribute("data-node", ECHO_ID);
    await expect($("#request-method-path")).toHaveValue("test.echo.EchoService.Echo");
    await $("#request-send").click();
    await expect($("#response-failure")).toBeDisplayed();
    await expect($("#response-failure")).toHaveText(expect.stringContaining("UNAVAILABLE"));
    await expect($("#response-summary")).toHaveText(expect.stringContaining("transport"));
    await expect($("#response-pane[data-status='done']")).toBeDisplayed();
    await expect($("#request-send")).toBeDisplayed();
    // grpc-js's empty resolution note is the CLI's to keep; the page has nothing to show for it.
    await expect($("#response-failure")).not.toHaveText(expect.stringContaining("Resolution note"));
  });

  it("givenAProtoThatIsNotOnDisk_whenSent_thenTheResponseSaysItRanFromTheDescriptor", async () => {
    await open("Descriptor Only");
    await expect($("#request-editor")).toHaveAttribute("data-node", DESCRIPTOR_ONLY_ID);
    await $("#request-send").click();
    await expect($("#response-pane[data-status='done']")).toBeDisplayed();
    await expect($("#response-warnings")).toHaveText(expect.stringContaining("Ran from the embedded descriptor. "));
    await expect($("#response-warnings")).toHaveText(expect.stringContaining("does-not-exist.proto is not on disk"));
  });

  it("givenAFailureTallerThanThePane_whenShown_thenItsBoxFitsThePaneAndScrollsToTheEnd", async () => {
    const proto = readFileSync(COMMON_PROTO, "utf8");
    writeFileSync(COMMON_PROTO, proto.replace(PROTO_SYNTAX, `${PROTO_SYNTAX}\n${MISSING_IMPORT}`));
    try {
      await open("Ping");
      await $("#request-send").click();
      await expect($("#response-build-part")).toHaveText("proto");
      await expect($("#response-failure-box")).toHaveText(expect.stringContaining("include dirs tried:"));
      const fit = await browser.execute(() => {
        const pane = document.querySelector("#response-failure");
        const box = document.querySelector("#response-failure-box");
        if (!pane || !box) return null;
        box.scrollTop = box.scrollHeight;
        return {
          boxBottom: box.getBoundingClientRect().bottom,
          paneBottom: pane.getBoundingClientRect().bottom,
          scrolled: box.scrollTop,
          hidden: box.scrollHeight - box.clientHeight,
        };
      });
      expect(fit).not.toBeNull();
      // The box ends inside the pane, and every line of it can be scrolled to.
      expect(fit!.boxBottom).toBeLessThanOrEqual(fit!.paneBottom);
      expect(fit!.scrolled).toBe(fit!.hidden);
    } finally {
      writeFileSync(COMMON_PROTO, proto);
    }
  });

  it("givenAMethodPathThatDoesNotParse_whenSent_thenThePaneSaysNothingWasSentAndWhy", async () => {
    await open("Echo");
    await expect($("#request-method-path")).toHaveValue("test.echo.EchoService.Echo");
    await $("#request-method-path").setValue(UNPARSABLE_METHOD);
    await $("#request-authority").click();
    await $("#request-send").click();
    await expect($("#response-not-sent")).toBeDisplayed();
    await expect($("#response-not-sent")).toHaveText(expect.stringContaining("Not sent"));
    await expect($("#response-build-part")).toHaveText("method");
    await expect($("#response-failure")).toHaveText(expect.stringContaining("The method could not be resolved"));
    await expect($("#response-failure")).toHaveText(expect.stringContaining('cannot parse Method path "Echo"'));
    // A request that never left has no body, headers or timeline to offer.
    await expect($("#response-tab-body")).not.toBeExisting();
    await expect($("#response-summary")).not.toBeExisting();
  });
});
