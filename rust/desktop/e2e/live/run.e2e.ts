import { $, expect } from "@wdio/globals";
import { closeAll, closeSettings, open, waitForTree } from "../support.js";

// A send from the real workspace runs through core-runner-rs (ADR-039), not the stub's replay.
// Nothing listens on the fixture's configured gRPC port, so the run's one outcome is a transport
// failure. Runs before workspace.e2e.ts, which renames Echo.
const FIXTURE_ROW_COUNT = 7;
const ECHO_ID = "postman/collections/payment/Echo.request.yaml";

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
  });
});
