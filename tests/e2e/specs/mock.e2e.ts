import { $, $$, browser, expect } from "@wdio/globals";

import { closeSettings, waitForTree } from "../support.js";

// The mock server pane on the sample engine: `crates/preman-protocol/src/sample.rs` answers the
// Mock* calls with a listening mock, five calls, routes with one conflict, and port 4010 busy.
const FIXTURE_ROW_COUNT = 7;
const SAMPLE_ADDRESS = "127.0.0.1:53412";
const BUSY_PORT = "4010";
const CALL_SELECTOR = "#mock-calls [role=option]";

async function typePort(value: string): Promise<void> {
  await browser.execute((text: string) => {
    const field = document.querySelector<HTMLInputElement>("#mock-port");
    if (!field) throw new Error("no #mock-port");
    field.focus();
    field.value = text;
    field.dispatchEvent(new Event("input", { bubbles: true }));
  }, value);
}

describe("the mock server pane", () => {
  before(async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
  });

  it("givenAListeningMock_whenTheSidebarRowIsClicked_thenThePaneOpensWithItsCalls", async () => {
    const row = $("#sidebar-mock-row");
    await expect(row).toHaveAttribute("data-mock-state", "Listening");
    await expect(row).toHaveAttribute("aria-label", expect.stringContaining(SAMPLE_ADDRESS));
    await row.click();
    await expect($("#mock-pane")).toBeDisplayed();
    await expect($("#mock-state")).toHaveText("Listening");
    await expect($("#mock-address")).toHaveText(`http://${SAMPLE_ADDRESS}`);
    await browser.waitUntil(async () => (await $$(CALL_SELECTOR).length) === 5, {
      timeoutMsg: "the five sample calls were never listed",
    });
    await expect($("#mock-count")).toHaveText("5 calls");
    const first = await $$(CALL_SELECTOR)[0].getText();
    expect(first).toContain("POST");
    expect(first).toContain("/login");
    expect(first).toContain("Login, Wrong password");
  });

  it("givenTheCalls_whenNoRouteIsPicked_thenOnlyTheUnmatchedCallShows", async () => {
    await $("#mock-pane [aria-label='Answer'] button:nth-child(3)").click();
    await browser.waitUntil(async () => (await $$(CALL_SELECTOR).length) === 1, {
      timeoutMsg: "the filter never left one call",
    });
    expect(await $$(CALL_SELECTOR)[0].getText()).toContain("/hooks/payment");
    await $("#mock-pane [aria-label='Answer'] button:nth-child(1)").click();
  });

  it("givenACall_whenSelected_thenItsHeadersAndBodyShow", async () => {
    const login = $(`${CALL_SELECTOR}[data-call='1']`);
    await login.click();
    await expect($("#mock-call-target")).toHaveText("/login");
    await expect($("#mock-facts")).toHaveText(expect.stringContaining("Answered 200"));
    await expect($("#mock-facts")).toHaveText(expect.stringContaining("Signed in"));
    await expect($("#mock-call")).toHaveText(expect.stringContaining("Open as request"));
    const exchange = $("#mock-exchange");
    await expect(exchange).toHaveText(expect.stringContaining("user-agent"));
    await expect(exchange).toHaveText(expect.stringContaining("curl/8.7.1"));
    await expect(exchange).toHaveText(expect.stringContaining('"user":"ada"'));
    await $("#mock-side-response").click();
    await expect($("#mock-exchange")).toHaveText(expect.stringContaining("t-1"));
  });

  it("givenTheRoutesView_whenShown_thenTheConflictIsNamed", async () => {
    await $("#mock-view-routes").click();
    await expect($("#mock-routes")).toBeDisplayed();
    await expect($("#mock-count")).toHaveText("4 routes from 4 requests");
    await expect($("[data-conflict]")).toHaveText(
      expect.stringContaining("Side Login and Callback Login both answer GET /profile"),
    );
    const conflicted = await $$("[data-picked='Conflict']").length;
    expect(conflicted).toBe(2);
    await expect($("#mock-without-examples")).toHaveText("5 requests have no saved examples.");
    await expect($("#mock-journal")).toHaveText(`Tests read calls from http://${SAMPLE_ADDRESS}/__preman/calls.`);
    await $("#mock-view-calls").click();
  });

  // The sample workspace holds gRPC requests only, so there is no request to keep an example under;
  // the dialog itself is driven by the live spec on the HTTP fixture.
  it("givenAWorkspaceWithoutHttpRequests_whenACallIsSavedAsExample_thenItSaysToCreateOne", async () => {
    await $(`${CALL_SELECTOR}[data-call='4']`).click();
    await expect($("#mock-call-target")).toHaveText("/hooks/payment");
    await expect($("#mock-save-example")).toBeEnabled();
    await $("#mock-save-example").click();
    await expect($("#failure-alert")).toHaveText(expect.stringContaining("no HTTP request to keep an example"));
    await expect($("#ask-dialog")).not.toExist();
    await $("#failure-alert button[aria-label='Dismiss']").click();
    await expect($("#failure-alert")).not.toExist();
  });

  it("givenABusyPort_whenStarted_thenTheBannerOffersAFreePort", async () => {
    await $("#mock-pane button[aria-label='Stop mock server']").click();
    await expect($("#mock-state")).toHaveText("Stopped");
    await expect($("#sidebar-mock-row")).toHaveAttribute("data-mock-state", "Stopped");
    await typePort(BUSY_PORT);
    await $("#mock-pane button[aria-label='Start mock server']").click();
    await expect($("#mock-failure")).toHaveText(
      expect.stringContaining(`Port ${BUSY_PORT} is in use. Start on another port or let preman pick one.`),
    );
    await $("#mock-pick-port").click();
    await expect($("#mock-state")).toHaveText("Listening");
    await expect($("#mock-failure")).not.toExist();
    await $("#mock-close").click();
    await expect($("#mock-pane")).not.toExist();
  });
});
