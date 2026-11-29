import { $, browser, expect } from "@wdio/globals";

// ADR-029: the window buttons sit centred in the title bar, whose height is the density's bar
// token, so each density puts the close button at its own height. A WebDriver session reaches
// only the page, so the e2e build exposes the button's frame as a command.
const FRAME_COMMAND = "e2e_traffic_light_frame";
// `window::traffic_light_position`: the buttons start this far from the window's left edge.
const INSET_X = 12;
const DENSITIES = ["compact", "default", "comfortable"] as const;
const BAR_TOKEN = "--spacing-bar";
const RESIZE_SETTLE_MS = 300;
const RESIZE_STEP_PX = 40;

/** [left, top, height] in points from the window's top-left. */
type Frame = [number, number, number] | null;

function closeButtonFrame(): Promise<Frame> {
  return browser.executeAsync((command: string, done: (frame: Frame) => void) => {
    const internals = (window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string) => Promise<Frame> } })
      .__TAURI_INTERNALS__;
    internals.invoke(command).then(done, () => done(null));
  }, FRAME_COMMAND);
}

function rootStyle(property: string): Promise<string> {
  return browser.execute(
    (name: string) => document.documentElement.style.getPropertyValue(name).trim(),
    property,
  );
}

/** Where the button's middle sits relative to the bar's middle; 0 is centred. */
function offCentre(frame: Frame, bar: number): number {
  if (frame === null) return Number.NaN;
  return frame[1] + frame[2] / 2 - bar / 2;
}

describe("the macOS window buttons", () => {
  before(function () {
    if (process.platform !== "darwin") this.skip();
  });

  it("givenEachDensity_whenItIsPicked_thenTheCloseButtonMovesToTheMiddleOfTheNewBar", async () => {
    await $("#open-settings").click();
    const tops: Record<string, number> = {};
    for (const density of DENSITIES) {
      await $(`#density-${density}`).click();
      await browser.waitUntil(async () => (await rootStyle(BAR_TOKEN)) !== "", { timeoutMsg: "no bar token" });
      const bar = Number.parseFloat(await rootStyle(BAR_TOKEN));
      await browser.waitUntil(async () => Math.abs(offCentre(await closeButtonFrame(), bar)) <= 0.5, {
        timeoutMsg: `the close button never centred in the ${bar}px ${density} bar: ${JSON.stringify(await closeButtonFrame())}`,
      });
      const frame = await closeButtonFrame();
      expect(frame?.[0]).toBe(INSET_X);
      tops[density] = frame?.[1] ?? Number.NaN;
    }
    console.log(`close button top per density: ${JSON.stringify(tops)}`);
    expect(tops.compact).toBeLessThan(tops.default);
    expect(tops.default).toBeLessThan(tops.comfortable);
    await $("#close-settings").click();
  });

  it("givenAPlacedButton_whenTheWindowIsResized_thenItStaysWhereTheDensityPutIt", async () => {
    const before = await closeButtonFrame();
    const { width, height } = await browser.getWindowSize();
    await browser.setWindowSize(width - RESIZE_STEP_PX, height - RESIZE_STEP_PX);
    await browser.pause(RESIZE_SETTLE_MS);
    expect(await closeButtonFrame()).toEqual(before);
    await browser.setWindowSize(width, height);
  });
});
