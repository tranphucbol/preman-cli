import { $, expect } from "@wdio/globals";
import { closeAll, closeSettings, open, waitForTree } from "../support.js";

// A send from the real workspace runs through preman-runner (ADR-039), not the stub's replay.
// Nothing listens on the fixture's configured gRPC port, so the run's one outcome is a transport
// failure.
const FIXTURE_ROW_COUNT = 7;
const ECHO_ID = "postman/collections/payment/Echo.request.yaml";
const DESCRIPTOR_ONLY_ID = "postman/collections/payment/Descriptor Only.request.yaml";
// One segment: the parser wants <package>.<Service>.<Method>, so the run stops before sending.
const UNPARSABLE_METHOD = "Echo";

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
    await expect($("#response-warnings")).toHaveText(expect.stringContaining("Ran from the embedded descriptor: "));
    await expect($("#response-warnings")).toHaveText(expect.stringContaining("does-not-exist.proto is not on disk"));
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
