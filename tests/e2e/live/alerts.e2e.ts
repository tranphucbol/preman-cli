import { chmodSync, mkdirSync, statSync } from "node:fs";
import { join } from "node:path";

import { $, browser, expect } from "@wdio/globals";
import { Key } from "webdriverio";

import { AS_ROOT, closeAll, closeSettings, open, pickItem, rightClick, waitForTree } from "../support.js";

// A failed action with no pane of its own floats in a corner of the workspace, bottom right unless
// Settings says top right, instead of pushing the workspace down (record 097); a request's own
// failure is a banner in its editor and floats only while that editor is covered. The failures are
// made real here: the collection folder is made read-only, so the file system refuses a duplicate
// into it and a save of a request in it.
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const COLLECTION = join(WORKSPACE, "postman", "collections", "payment");
const READ_ONLY = 0o555;
const FIXTURE_ROW_COUNT = 7;
const ALERT = "#failure-alert [role=alert]";
const DISMISS = "#failure-alert button[aria-label=Dismiss]";
const COPY = "#failure-alert button[aria-label='Copy error']";
/** `--spacing-gutter`: an alert is 12px in from the editor's pane at the default density. */
const GUTTER_PX = 12;
/** The editor's pane: the island under Islands, the column edge to edge under Classic. */
const EDITOR_PANE = "main";
/** The request line the top corner hangs from. */
const ALERT_ANCHOR = "#request-editor [data-alert-anchor]";
const SEND = "#request-send";
const REQUEST_BANNER = "#request-failure-banner [role=alert]";
const AUTHORITY = "#request-authority";
const TOLERANCE_PX = 1;
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;

interface Box {
  top: number;
  right: number;
  bottom: number;
  left: number;
}

function box(selector: string): Promise<Box | null> {
  return browser.execute((target: string) => {
    const element = document.querySelector(target);
    if (!element) return null;
    const { top, right, bottom, left } = element.getBoundingClientRect();
    return { top, right, bottom, left };
  }, selector);
}

function viewport(): Promise<{ width: number; height: number }> {
  return browser.execute(() => ({ width: window.innerWidth, height: window.innerHeight }));
}

async function screenshot(name: string): Promise<void> {
  if (!SCREENSHOT_DIR) return;
  // An alert arriving is mid-fade for 180ms; the picture is of the alert at rest.
  await browser.waitUntil(() =>
    browser.execute(() =>
      [...document.querySelectorAll("#alerts *, #request-failure-banner *")].every(
        (el) => el.getAnimations().length === 0,
      ),
    ),
  );
  mkdirSync(SCREENSHOT_DIR, { recursive: true });
  await browser.saveScreenshot(join(SCREENSHOT_DIR, name));
}

/** Duplicates Echo into the read-only collection, which the file system refuses. */
async function failADuplicate(): Promise<void> {
  await readOnly(async () => {
    await rightClick("Echo");
    await pickItem("Duplicate");
    await $(ALERT).waitForDisplayed({ timeoutMsg: "the refused duplicate never raised an alert" });
  });
}

/** Runs `act` with the collection folder read-only, so the file system refuses what it writes. */
async function readOnly(act: () => Promise<void>): Promise<void> {
  const mode = statSync(COLLECTION).mode;
  chmodSync(COLLECTION, READ_ONLY);
  try {
    await act();
  } finally {
    chmodSync(COLLECTION, mode);
  }
}

async function editAuthority(value: string): Promise<void> {
  await $(AUTHORITY).setValue(value);
  // Fields commit on blur: move the focus to the next field, as a reader would.
  await $("#request-method-path").click();
  await expect($("#request-editor")).toHaveAttribute("data-dirty", "true");
}

describe("the window's floating alerts", () => {
  before(async function () {
    if (AS_ROOT) this.skip();
    expect(WORKSPACE).not.toBe("");
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    await open("Echo");
    await $("#request-editor").waitForDisplayed();
  });

  afterEach(async () => {
    if (await $(DISMISS).isExisting()) await $(DISMISS).click();
    await $("#failure-alert").waitForExist({ reverse: true, timeoutMsg: "an alert outlived its test" });
  });

  after(async () => {
    await closeAll();
  });

  it("givenAWindowFailure_whenItsAlertArrives_thenItFloatsInTheCornerAndTheWorkspaceDoesNotMove", async () => {
    await screenshot("alerts-before.png");
    const before = await box("#request-editor");
    await failADuplicate();
    const after = await box("#request-editor");
    expect(after).toEqual(before);

    const alert = await box(ALERT);
    const pane = await box(EDITOR_PANE);
    const { height } = await viewport();
    // A gutter in from the editor's pane, so the status bar under it, and its console toggle, stay clear.
    expect(alert).not.toBeNull();
    expect(Math.abs((pane?.right ?? 0) - (alert?.right ?? 0) - GUTTER_PX)).toBeLessThanOrEqual(TOLERANCE_PX);
    expect(Math.abs((pane?.bottom ?? 0) - (alert?.bottom ?? 0) - GUTTER_PX)).toBeLessThanOrEqual(TOLERANCE_PX);
    const statusBar = await box("footer");
    expect(alert?.bottom ?? height).toBeLessThan(statusBar?.top ?? 0);
    expect(await browser.execute(() => getComputedStyle(document.querySelector("#alerts")!).position)).toBe("absolute");
    await expect($(COPY)).toBeDisplayed();
    await screenshot("alerts-failure.png");
  });

  it("givenAFailureAlert_whenItsCloseButtonIsClicked_thenItLeavesAndTheWorkspaceStaysPut", async () => {
    await failADuplicate();
    const before = await box("#request-editor");
    await $(DISMISS).click();
    await $("#failure-alert").waitForExist({ reverse: true, timeoutMsg: "the alert never left" });
    expect(await box("#request-editor")).toEqual(before);
  });

  it("givenFocusInsideAnAlert_whenEscapeIsPressed_thenTheAlertCloses", async () => {
    await failADuplicate();
    await $(COPY).click();
    await browser.keys(Key.Escape);
    await $("#failure-alert").waitForExist({ reverse: true, timeoutMsg: "Escape did not close the alert" });
  });

  it("givenSettings_whenTopRightIsPicked_thenTheNextAlertFloatsInTheTopCornerAndBottomRightBringsItBack", async () => {
    await $("#open-settings").click();
    await expect($("#alert-position-bottom-right input")).toBeSelected();
    await $("#alert-position-top-right").click();
    await expect($("#alert-position-top-right input")).toBeSelected();
    await screenshot("alerts-settings.png");
    await closeSettings();
    await expect($("#alerts")).toHaveAttribute("data-position", "top-right");

    const before = await box("#request-editor");
    await failADuplicate();
    expect(await box("#request-editor")).toEqual(before);
    const alert = await box(ALERT);
    const pane = await box(EDITOR_PANE);
    // It hangs a gutter below the request line, so Send and the tabs above it stay clear.
    const requestLine = await box(ALERT_ANCHOR);
    expect(Math.abs((alert?.top ?? 0) - (requestLine?.bottom ?? 0) - GUTTER_PX)).toBeLessThanOrEqual(TOLERANCE_PX);
    expect(Math.abs((pane?.right ?? 0) - (alert?.right ?? 0) - GUTTER_PX)).toBeLessThanOrEqual(TOLERANCE_PX);
    const send = await box(SEND);
    expect(send?.bottom ?? Infinity).toBeLessThan(alert?.top ?? 0);
    await screenshot("alerts-top-right.png");
    await $(DISMISS).click();
    await $("#failure-alert").waitForExist({ reverse: true, timeoutMsg: "the top alert never left" });

    await $("#open-settings").click();
    await $("#alert-position-bottom-right").click();
    await closeSettings();
    await expect($("#alerts")).toHaveAttribute("data-position", "bottom-right");
  });

  it("givenAnAlertOverTheWorkspace_whenTheEditorUnderTheStackIsClicked_thenTheClickReachesIt", async () => {
    await failADuplicate();
    // The stack is as tall as its alerts and lets clicks through around them.
    const passes = await browser.execute(() => {
      const stack = document.querySelector("#alerts");
      return stack ? getComputedStyle(stack).pointerEvents : "";
    });
    expect(passes).toBe("none");
    expect(
      await browser.execute((target: string) => getComputedStyle(document.querySelector(target)!).pointerEvents, ALERT),
    ).toBe("auto");
  });

  it("givenARefusedSave_whenItsEditorIsOnScreen_thenItIsABannerThereAndFloatsOnlyWhileSettingsCoversIt", async () => {
    const original = await $(AUTHORITY).getValue();
    await editAuthority("localhost:1");
    await readOnly(async () => {
      await $("#request-save").click();
      await $(REQUEST_BANNER).waitForDisplayed({ timeoutMsg: "the refused save never raised a banner" });
    });
    await expect($("#failure-alert")).not.toBeExisting();
    await screenshot("request-failure-banner.png");

    await $("#open-settings").click();
    await $(ALERT).waitForDisplayed({ timeoutMsg: "the covered editor's failure never floated" });
    await screenshot("request-failure-floating.png");
    await closeSettings();
    await $(REQUEST_BANNER).waitForDisplayed({ timeoutMsg: "the failure never came back to its editor" });
    await expect($("#failure-alert")).not.toBeExisting();

    await $("#request-failure-banner").$("button=Dismiss").click();
    await $("#request-failure-banner").waitForExist({ reverse: true, timeoutMsg: "the banner never left" });
    await editAuthority(original);
    await $("#request-save").click();
    await expect($("#request-editor")).toHaveAttribute("data-dirty", "false");
  });
});
