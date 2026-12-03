import { join } from "node:path";
import { $, $$, browser, expect } from "@wdio/globals";
import { TAB_SELECTOR, closeAll, closeSettings, loadSample, open, pick, row, waitForTree } from "../support.js";

// Off unless asked for: the pictures are for the handoff next to Electron's, not an assertion.
const OUTPUT_DIR = process.env.PREMAN_SCREENSHOT_DIR;
const FIXTURE_ROW_COUNT = 7;
// Default last: `shell.e2e.ts` runs next in the same app and expects the default look.
const DENSITIES = ["compact", "comfortable", "default"] as const;
const OPEN_TABS = ["Echo", "Ping", "Deep Echo"];
const ACTIVE_TAB = "Echo";
const HTTP_NODES = 10;
const RESPONSE_NODES = 5;
const STREAM_FRAMES = 12;

async function useDefaults(density: string): Promise<void> {
  await $("#open-settings").click();
  await pick("#settings-theme", "preman-dark");
  await $("#window-style-islands").click();
  await $(`#density-${density}`).click();
  await closeSettings();
}

describe("the sidebar and tab strip, pictured", () => {
  before(function () {
    if (!OUTPUT_DIR) this.skip();
  });

  it("givenTheFixture_whenThreeTabsAreOpen_thenEachDensityIsSaved", async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    await closeAll();
    for (const name of OPEN_TABS) await row(name).click();
    await $(`${TAB_SELECTOR}[title="${ACTIVE_TAB}"]`).click();
    await expect($(`${TAB_SELECTOR}[aria-selected=true][title="${ACTIVE_TAB}"]`)).toBeDisplayed();

    for (const density of DENSITIES) {
      await useDefaults(density);
      await browser.saveScreenshot(join(OUTPUT_DIR ?? "", `tauri-sidebar-tabs-${density}.png`));
    }
    // The specs share one app: leave no tabs behind for the next one.
    await closeAll();
  });
});

describe("the request editor and response pane, pictured", () => {
  before(function () {
    if (!OUTPUT_DIR) this.skip();
  });

  afterEach(closeAll);

  after(async () => {
    if (!OUTPUT_DIR) return;
    await loadSample("ws", FIXTURE_ROW_COUNT);
  });

  async function shoot(name: string): Promise<void> {
    // A hidden page (a locked screen) never advances an animation, so an entering body would be
    // pictured at its first keyframe: settle every animation at its end instead.
    await browser.execute(() => {
      for (const animation of document.getAnimations()) {
        // An endless one (the in-flight bar) has no end to settle at.
        if (animation.effect?.getComputedTiming().iterations !== Infinity) animation.finish();
      }
    });
    await browser.pause(400);
    await browser.saveScreenshot(join(OUTPUT_DIR ?? "", `${name}.png`));
  }

  it("givenTheFixture_whenEchoFailsToConnect_thenTheFailureIsSaved", async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    await useDefaults("default");
    await closeAll();
    await open("Echo");
    await shoot("tauri-editor-grpc");
    await $("#request-send").click();
    await expect($("#response-failure")).toBeDisplayed();
    await shoot("tauri-response-failure");
  });

  it("givenTheHttpFixture_whenLoginIsSent_thenTheEditorAndBodyAreSaved", async () => {
    await loadSample("http-ws", HTTP_NODES);
    await open("Login");
    await shoot("tauri-editor-http");
    await $("#request-send").click();
    await expect($("#response-pane[data-status='done']")).toBeDisplayed();
    await shoot("tauri-response-body");
    await $("#toggle-console").click();
    await shoot("tauri-console");
    await $("#console-hide").click();
  });

  it("givenTheResponsesSample_whenTheStreamCloses_thenTheStreamViewerIsSaved", async () => {
    await loadSample("responses", RESPONSE_NODES);
    await open("Event Stream");
    await $("#request-send").click();
    await browser.waitUntil(async () => (await $$("[data-frame]").length) === STREAM_FRAMES, { timeout: 10_000 });
    await $("[data-frame] button").click();
    await shoot("tauri-response-stream");
    await open("Large Body");
    await $("#request-send").click();
    await expect($("#response-pane[data-status='done']")).toBeDisplayed();
    await expect($("#body-range")).toBeDisplayed();
    await shoot("tauri-response-large-body");
  });
});

describe("the window chrome, pictured", () => {
  before(function () {
    if (!OUTPUT_DIR) this.skip();
  });

  after(async () => {
    if (!OUTPUT_DIR) return;
    await closeAll();
    await loadSample("ws", FIXTURE_ROW_COUNT);
  });

  /** Once the surface has finished entering, so it is pictured where and how it rests. */
  async function shootSettled(selector: string, name: string): Promise<void> {
    await expect($(selector)).toBeDisplayed();
    await browser.waitUntil(
      () => browser.execute((target: string) => document.querySelector(target)?.getAnimations().length === 0, selector),
      { timeoutMsg: `${selector} never settled` },
    );
    await browser.pause(200);
    await browser.saveScreenshot(join(OUTPUT_DIR ?? "", `${name}.png`));
  }

  it("givenTheHttpFixture_whenTheEnvironmentPickerAndTheDuplicateMenuOpen_thenBothAreSaved", async () => {
    await closeSettings();
    await useDefaults("default");
    await loadSample("http-ws", HTTP_NODES);
    await closeAll();
    await open("Login");
    await $("#environment-select").click();
    await shootSettled("#environment-select-list", "tauri-env-picker-open");
    await browser.keys(["Escape"]);
    await expect($("#environment-select-list")).not.toBeExisting();
    await $("#environment-variables").click();
    await $("#variables-duplicate").click();
    await shootSettled("[role=menu]", "tauri-variables-duplicate-menu");
    await browser.keys(["Escape"]);
    await $("#variables-close").click();
  });
});
