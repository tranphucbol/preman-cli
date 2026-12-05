import { $, browser, expect } from "@wdio/globals";
import { requireVisible } from "../front.js";
import { type Box, type Captured, centre, held, only } from "../held.js";
import { closeAll, closeSettings, loadSample, open, pick, waitForTree } from "../support.js";

// The three script animations `apps/web/src/motion.rs` ports from Electron's Motion: the sidebar slide
// (`data-sliding` in `App.tsx`), the tab underline (`layoutId` in `Tabs.tsx`) and a banner's
// arrival and leave (`BANNER_MOTION` in `Banner.tsx`), each with its reduced-motion restatement.
const HTTP_NODES = 10;
const FIXTURE_ROW_COUNT = 7;
const DRAWER_EASING = "cubic-bezier(0.32, 0.72, 0, 1)";
const OUT_EASING = "cubic-bezier(0.23, 1, 0.32, 1)";
const SIDEBAR_SLIDE_MS = 180;
// At `currentTime == duration` an animation without a fill no longer applies and the pane reads
// its own style, so the last frame the slide draws is sampled a millisecond before.
const SIDEBAR_LAST_FRAME_MS = SIDEBAR_SLIDE_MS - 1;
const UNDERLINE_MS = 150;
const DETAIL_MS = 150;
const DETAIL_LAST_FRAME_MS = DETAIL_MS - 1;
const ENVIRONMENTS_TOGGLE = "#section-environments";
const ENVIRONMENT_LIST = "#sidebar-environments [role=radiogroup]";
const BANNER_MS = 180;
const UNDERLINE_AT_REST = "translateX(0px) scaleX(1)";
const UNDERLINE_FROM_ELSEWHERE = /^translateX\(-?[\d.e-]+px\) scaleX\([\d.e-]+\)$/;
const BANNER = "#auth-override-banner [role=alert]";
const LOGIN_TAB = '#tab-strip [role=tab][title="Login"]';
const INCLUDE_AUTHORIZATION = "input[type=checkbox][aria-label='Include authorization']";
/** `BANNER_AWAY_TRANSFORM`: a leaving banner rises this far as it fades. */
const BANNER_RISE_PX = 4;
const TOLERANCE_PX = 1;

/** Answers `(prefers-reduced-motion: reduce)` as matching, the way the OS setting would. */
async function reduceMotion(): Promise<void> {
  await browser.execute(() => {
    const page = window as unknown as { __realMatchMedia?: typeof window.matchMedia };
    page.__realMatchMedia ??= window.matchMedia.bind(window);
    const real = page.__realMatchMedia;
    window.matchMedia = (query: string) => real(query === "(prefers-reduced-motion: reduce)" ? "all" : query);
  });
}

async function restoreMotion(): Promise<void> {
  await browser.execute(() => {
    const page = window as unknown as { __realMatchMedia?: typeof window.matchMedia };
    if (page.__realMatchMedia) window.matchMedia = page.__realMatchMedia;
  });
}

async function running(selector: string): Promise<number> {
  return browser.execute((target: string) => document.querySelector(target)?.getAnimations().length ?? 0, selector);
}

/** Side Login sends its own `authorization` header; bearer auth then replaces it, and says so. */
async function overriddenHeaders(): Promise<void> {
  await open("Side Login");
  await $("#request-tab-auth").click();
  await pick("#auth-type", "bearer");
  await $("#request-tab-headers").click();
  await expect($(BANNER)).toBeDisplayed();
}

/** Opens `name` and leaves it on the section `section`, its underline at rest. */
async function openOnSection(name: string, section: string): Promise<void> {
  await open(name);
  await $(section).click();
  await expect($(`${section} [data-underline]`)).toBeExisting();
  // Whatever it is still running ends now rather than on the clock, which a loaded machine slows.
  await browser.execute((target: string) => {
    for (const animation of document.querySelector(target)?.getAnimations() ?? []) animation.finish();
  }, `${section} [data-underline]`);
  await browser.waitUntil(async () => (await running(`${section} [data-underline]`)) === 0);
}

async function boxOf(selector: string): Promise<Box> {
  const found = await browser.execute((target: string) => {
    const rect = document.querySelector(target)?.getBoundingClientRect();
    return rect ? { left: rect.left, top: rect.top, width: rect.width, height: rect.height } : null;
  }, selector);
  if (!found) throw new Error(`${selector} is not on the page`);
  return found;
}

/**
 * An underline that slid from the trigger `from` was boxed in to the trigger `to`: at its first
 * frame it is centred on the old trigger, at its last on its own, as a shared `layoutId` draws it.
 */
function expectSlide(slid: Captured, from: Box, to: string): void {
  const [first, last] = slid.samples;
  const target = last.measured[to];
  expect(target).not.toBeNull();
  expect(Math.abs(centre(first.box) - centre(from))).toBeLessThanOrEqual(TOLERANCE_PX);
  expect(Math.abs(centre(last.box) - centre(target!))).toBeLessThanOrEqual(TOLERANCE_PX);
  expect(first.box.width / last.box.width).toBeCloseTo(from.width / target!.width, 2);
}

/** The banner's sample `index` is drawn at `opacity`, `rise` pixels from where its first was. */
function expectBannerAt(captured: Captured, index: number, opacity: string, rise: number): void {
  const sample = captured.samples[index];
  expect(Number(sample.opacity)).toBeCloseTo(Number(opacity), 3);
  expect(Math.abs(sample.box.top - captured.samples[0].box.top - rise)).toBeLessThanOrEqual(0.5);
}

describe("the ported motion", () => {
  before(async () => {
    await requireVisible(browser);
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    await loadSample("http-ws", HTTP_NODES);
    await closeAll();
  });

  beforeEach(async () => {
    await requireVisible(browser);
  });

  afterEach(async () => {
    await restoreMotion();
    if (!(await $("#sidebar").isExisting())) await $("#toggle-sidebar").click();
    await expect($("#sidebar")).toBeExisting();
    if ((await $(ENVIRONMENTS_TOGGLE).getAttribute("aria-expanded")) === "false") await $(ENVIRONMENTS_TOGGLE).click();
    await expect($(ENVIRONMENT_LIST)).toBeExisting();
    await closeAll();
  });

  after(async () => {
    await loadSample("ws", FIXTURE_ROW_COUNT);
    await waitForTree(FIXTURE_ROW_COUNT);
  });

  it("givenTheSidebar_whenToggled_thenItSlidesShutAndOpenOnTheDrawerCurve", async () => {
    const before = await boxOf("#sidebar");
    const [shut] = await held([
      { click: "#toggle-sidebar" },
      { capture: "#sidebar", property: "flexGrow", at: [0, SIDEBAR_SLIDE_MS / 2, SIDEBAR_SLIDE_MS] },
    ]);
    const closing = only([shut], "the sidebar shutting");
    expect(closing.to.flexGrow).toBe("0");
    expect(Number(closing.from.flexGrow)).toBeGreaterThan(0);
    expect(closing.duration).toBe(SIDEBAR_SLIDE_MS);
    expect(closing.easing).toBe(DRAWER_EASING);
    const widths = closing.samples.map((sample) => sample.box.width);
    expect(Math.abs(widths[0] - before.width)).toBeLessThanOrEqual(TOLERANCE_PX);
    expect(widths[1]).toBeLessThan(widths[0]);
    expect(widths[2]).toBeLessThan(widths[1]);
    await expect($("#sidebar")).not.toBeExisting();
    await expect($("main")).toHaveAttribute("style", expect.stringContaining("flex: 1 1 0%"));
    await browser.waitUntil(async () => (await running("main")) === 0, { timeoutMsg: "the editor kept sliding" });

    const [reopened] = await held([
      { click: "#toggle-sidebar" },
      { capture: "#sidebar", property: "flexGrow", at: [0, SIDEBAR_SLIDE_MS / 2, SIDEBAR_LAST_FRAME_MS] },
    ]);
    const opening = only([reopened], "the sidebar opening");
    expect(opening.from.flexGrow).toBe("0");
    const share = Number(await $("#sidebar").getAttribute("data-share"));
    expect(Number(opening.to.flexGrow)).toBeCloseTo(share, 3);
    expect(opening.easing).toBe(DRAWER_EASING);
    const growing = opening.samples.map((sample) => sample.box.width);
    expect(growing[1]).toBeGreaterThan(growing[0]);
    expect(growing[2]).toBeGreaterThan(growing[1]);
    await browser.waitUntil(async () => (await $("#sidebar").getAttribute("data-sliding")) === null, {
      timeoutMsg: "the sidebar never settled",
    });
    expect(await running("#sidebar")).toBe(0);
    const grow = await browser.execute(() => Number(getComputedStyle(document.querySelector("#sidebar")!).flexGrow));
    expect(grow).toBeCloseTo(share, 3);
    expect(Math.abs((await boxOf("#sidebar")).width - growing[2])).toBeLessThanOrEqual(TOLERANCE_PX);
  });

  it("givenASidebarSlidingShut_whenToggledAgain_thenItSlidesBackFromWhereItGot", async () => {
    const share = Number(await $("#sidebar").getAttribute("data-share"));
    // The shut is held a third of the way, then the toggle turns it round from there.
    const [shut, back] = await held([
      { click: "#toggle-sidebar" },
      { capture: "#sidebar", property: "flexGrow", at: [SIDEBAR_SLIDE_MS / 3] },
      { click: "#toggle-sidebar" },
      { capture: "#sidebar", property: "flexGrow", at: [0] },
    ]);
    const turning = only([shut], "the sidebar shutting");
    const reopening = only([back], "the sidebar sliding back");
    expect(Number(turning.to.flexGrow)).toBe(0);
    const reached = Number(turning.samples[0].flexGrow);
    expect(reached).toBeGreaterThan(0);
    expect(reached).toBeLessThan(share);
    expect(Number(reopening.from.flexGrow)).toBeCloseTo(reached, 3);
    expect(Number(reopening.to.flexGrow)).toBeCloseTo(share, 3);
    await browser.waitUntil(async () => (await $("#sidebar").getAttribute("data-sliding")) === null, {
      timeoutMsg: "the sidebar never settled",
    });
    await expect($("#sidebar")).toBeExisting();
    expect(await running("#sidebar")).toBe(0);
  });

  it("givenReducedMotion_whenTheSidebarIsToggled_thenItSnaps", async () => {
    await reduceMotion();
    const [shutting] = await held([
      { click: "#toggle-sidebar" },
      { settle: "#sidebar", absent: true },
      { count: "#sidebar, main", property: "flexGrow" },
    ]);
    expect(shutting).toBe(0);
    const [opening] = await held([
      { click: "#toggle-sidebar" },
      { settle: "#sidebar" },
      { count: "#sidebar, main", property: "flexGrow" },
    ]);
    expect(opening).toBe(0);
    expect(await $("#sidebar").getAttribute("data-sliding")).toBeNull();
  });

  it("givenTheEnvironmentsSection_whenFoldedAndOpened_thenItsRowsShutAndOpenByHeight", async () => {
    const before = await boxOf(ENVIRONMENT_LIST);
    const [shut] = await held([
      { click: ENVIRONMENTS_TOGGLE },
      { capture: ENVIRONMENT_LIST, property: "height", at: [0, DETAIL_MS / 2, DETAIL_LAST_FRAME_MS] },
    ]);
    const shutting = only([shut], "the environments shutting");
    expect(shutting.to.height).toBe("0px");
    expect(shutting.easing).toBe(OUT_EASING);
    expect(shutting.duration).toBe(DETAIL_MS);
    const heights = shutting.samples.map((sample) => sample.box.height);
    expect(Math.abs(heights[0] - before.height)).toBeLessThanOrEqual(TOLERANCE_PX);
    expect(heights[1]).toBeLessThan(heights[0]);
    expect(heights[2]).toBeLessThan(heights[1]);
    await expect($(ENVIRONMENT_LIST)).not.toBeExisting();
    await expect($(ENVIRONMENTS_TOGGLE)).toHaveAttribute("aria-expanded", "false");

    const [opened] = await held([
      { click: ENVIRONMENTS_TOGGLE },
      { capture: ENVIRONMENT_LIST, property: "height", at: [0, DETAIL_MS / 2, DETAIL_LAST_FRAME_MS] },
    ]);
    const opening = only([opened], "the environments opening");
    expect(opening.from.height).toBe("0px");
    const growing = opening.samples.map((sample) => sample.box.height);
    expect(growing[1]).toBeGreaterThan(growing[0]);
    expect(growing[2]).toBeGreaterThan(growing[1]);
    await browser.waitUntil(async () => (await running(ENVIRONMENT_LIST)) === 0, {
      timeoutMsg: "the environments never settled",
    });
    expect(Math.abs((await boxOf(ENVIRONMENT_LIST)).height - before.height)).toBeLessThanOrEqual(TOLERANCE_PX);
  });

  it("givenReducedMotion_whenTheEnvironmentsSectionFolds_thenItsRowsOnlyFade", async () => {
    await reduceMotion();
    const [shut, heights] = await held([
      { click: ENVIRONMENTS_TOGGLE },
      { capture: ENVIRONMENT_LIST, property: "opacity", at: [0] },
      { count: ENVIRONMENT_LIST, property: "height" },
    ]);
    expect(only([shut], "the environments fading").to.opacity).toBe("0");
    expect(heights).toBe(0);
    await expect($(ENVIRONMENT_LIST)).not.toBeExisting();
    await $(ENVIRONMENTS_TOGGLE).click();
    await expect($(ENVIRONMENT_LIST)).toBeExisting();
  });

  it("givenRequestSubTabs_whenAnotherIsPicked_thenTheUnderlineSlidesToIt", async () => {
    await openOnSection("Login", "#request-tab-params");
    const from = await boxOf("#request-tab-params");
    const slid = only(
      await held([
        { click: "#request-tab-headers" },
        {
          capture: "#request-tab-headers [data-underline]",
          property: "transform",
          at: [0, UNDERLINE_MS],
          measure: ["#request-tab-headers"],
          exists: ["#request-tab-params [data-underline]"],
        },
      ]),
      "the underline sliding",
    );
    expect(slid.from.transform).toMatch(UNDERLINE_FROM_ELSEWHERE);
    expect(slid.to.transform).toBe(UNDERLINE_AT_REST);
    expect(slid.duration).toBe(UNDERLINE_MS);
    expect(slid.easing).toBe(OUT_EASING);
    expectSlide(slid, from, "#request-tab-headers");
    // The underline moves; the tab it left does not keep one of its own.
    expect(slid.exists["#request-tab-params [data-underline]"]).toBe(false);
    await browser.waitUntil(async () => (await running("#request-tab-headers [data-underline]")) === 0, {
      timeoutMsg: "the underline never came to rest",
    });
  });

  it("givenReducedMotion_whenAnotherSubTabIsPicked_thenTheUnderlineSnaps", async () => {
    await openOnSection("Login", "#request-tab-params");
    await reduceMotion();
    const [slides] = await held([
      { click: "#request-tab-body" },
      { settle: "#request-tab-body [data-underline]" },
      { count: "[data-underline]", property: "transform" },
    ]);
    expect(slides).toBe(0);
  });

  it("givenAnAuthOverrideBanner_whenItsCauseGoesAndComesBack_thenItLeavesAndArrives", async () => {
    await overriddenHeaders();
    const left = only(
      await held([
        { click: INCLUDE_AUTHORIZATION },
        {
          capture: BANNER,
          property: "opacity",
          at: [0, BANNER_MS],
          exists: ["[data-banner-presence=leaving]"],
        },
      ]),
      "the banner leaving",
    );
    expect(left.from).toEqual({ opacity: "1", transform: "translateY(0px)" });
    expect(left.to).toEqual({ opacity: "0", transform: "translateY(-4px)" });
    expect(left.duration).toBe(BANNER_MS);
    expect(left.easing).toBe(OUT_EASING);
    // Still drawn while it leaves, rising as it fades, then gone.
    expect(left.exists["[data-banner-presence=leaving]"]).toBe(true);
    expectBannerAt(left, 0, "1", 0);
    expectBannerAt(left, 1, "0", -BANNER_RISE_PX);
    await expect($(BANNER)).not.toBeExisting();

    const arrived = only(
      await held([{ click: INCLUDE_AUTHORIZATION }, { capture: BANNER, property: "opacity", at: [0, BANNER_MS] }]),
      "the banner arriving",
    );
    expect(arrived.from).toEqual({ opacity: "0", transform: "translateY(-4px)" });
    expect(arrived.to).toEqual({ opacity: "1", transform: "translateY(0px)" });
    expectBannerAt(arrived, 0, "0", 0);
    expectBannerAt(arrived, 1, "1", BANNER_RISE_PX);
    await browser.waitUntil(async () => (await running(BANNER)) === 0, { timeoutMsg: "the banner never settled" });
    await expect($(BANNER)).toBeDisplayed();
  });

  it("givenReducedMotion_whenABannerLeaves_thenItOnlyFades", async () => {
    await overriddenHeaders();
    await reduceMotion();
    const left = only(
      await held([{ click: INCLUDE_AUTHORIZATION }, { capture: BANNER, property: "opacity", at: [0, BANNER_MS] }]),
      "the banner leaving",
    );
    expect(left.from).toEqual({ opacity: "1" });
    expect(left.to).toEqual({ opacity: "0" });
    expectBannerAt(left, 1, "0", 0);
    await expect($(BANNER)).not.toBeExisting();
    const arrived = only(
      await held([{ click: INCLUDE_AUTHORIZATION }, { capture: BANNER, property: "opacity", at: [0] }]),
      "the banner arriving",
    );
    expect(arrived.from).toEqual({ opacity: "0" });
    expect(arrived.to).toEqual({ opacity: "1" });
  });

  it("givenTwoRequestTabsOnDifferentSections_whenSwitched_thenTheSectionUnderlineSlidesAcross", async () => {
    await openOnSection("Login", "#request-tab-params");
    await openOnSection("Side Login", "#request-tab-headers");
    const from = await boxOf("#request-tab-headers");
    const slid = only(
      await held([
        { click: LOGIN_TAB },
        {
          capture: "#request-tab-params [data-underline]",
          property: "transform",
          at: [0, UNDERLINE_MS],
          measure: ["#request-tab-params"],
        },
      ]),
      "the section underline sliding",
    );
    expect(slid.from.transform).toMatch(UNDERLINE_FROM_ELSEWHERE);
    expect(slid.to.transform).toBe(UNDERLINE_AT_REST);
    expect(slid.duration).toBe(UNDERLINE_MS);
    expect(slid.easing).toBe(OUT_EASING);
    expectSlide(slid, from, "#request-tab-params");
    await browser.waitUntil(async () => (await running("#request-tab-params [data-underline]")) === 0, {
      timeoutMsg: "the underline never came to rest",
    });
  });

  it("givenTwoRequestTabsOnTheSameSection_whenSwitched_thenTheUnderlineStaysStill", async () => {
    await openOnSection("Login", "#request-tab-headers");
    await openOnSection("Side Login", "#request-tab-headers");
    const [slides] = await held([
      { click: LOGIN_TAB },
      { settle: `${LOGIN_TAB}[aria-selected=true]` },
      { settle: "#request-tab-headers [data-underline]" },
      { count: "[data-underline]", property: "transform" },
    ]);
    expect(slides).toBe(0);
  });

  it("givenReducedMotion_whenARequestTabIsSwitched_thenTheUnderlineSnaps", async () => {
    await openOnSection("Login", "#request-tab-params");
    await openOnSection("Side Login", "#request-tab-headers");
    await reduceMotion();
    const [slides] = await held([
      { click: LOGIN_TAB },
      { settle: "#request-tab-params [data-underline]" },
      { count: "[data-underline]", property: "transform" },
    ]);
    expect(slides).toBe(0);
  });
});
