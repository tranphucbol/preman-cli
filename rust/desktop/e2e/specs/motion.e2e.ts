import { $, browser, expect } from "@wdio/globals";
import { closeAll, closeSettings, loadSample, open, pick, waitForTree } from "../support.js";

// The three script animations `ui/src/motion.rs` ports from Electron's Motion: the sidebar slide
// (`data-sliding` in `App.tsx`), the tab underline (`layoutId` in `Tabs.tsx`) and a banner's
// arrival and leave (`BANNER_MOTION` in `Banner.tsx`), each with its reduced-motion restatement.
const HTTP_NODES = 10;
const FIXTURE_ROW_COUNT = 7;
const DRAWER_EASING = "cubic-bezier(0.32, 0.72, 0, 1)";
const OUT_EASING = "cubic-bezier(0.23, 1, 0.32, 1)";
const SIDEBAR_SLIDE_MS = 180;
const UNDERLINE_MS = 150;
const BANNER_MS = 180;
const UNDERLINE_AT_REST = "translateX(0px) scaleX(1)";
const UNDERLINE_FROM_ELSEWHERE = /^translateX\(-?[\d.e-]+px\) scaleX\([\d.e-]+\)$/;
const BANNER = "#auth-override-banner [role=alert]";
const LOGIN_TAB = '#tab-strip [role=tab][title="Login"]';
const INCLUDE_AUTHORIZATION = "input[type=checkbox][aria-label='Include authorization']";

/** One running keyframe effect, read as the page sees it. */
interface Seen {
  from: Record<string, string>;
  to: Record<string, string>;
  duration: number;
  easing: string;
}

/**
 * Clicks `trigger` in the page and watches `target` for a keyframe effect on `property` for up to
 * `watchMs`; returns the first one, or null. Clicking from inside the page keeps the WebDriver
 * round trip out of a 150ms animation.
 */
async function animationAfterClick(
  trigger: string,
  target: string,
  property: string,
  watchMs = 300,
): Promise<Seen | null> {
  return browser.execute(
    async (click: string, watched: string, name: string, budget: number) => {
      const pick = (frame: ComputedKeyframe): Record<string, string> =>
        Object.fromEntries(
          Object.entries(frame).filter(
            ([key]) => !["offset", "easing", "composite", "computedOffset"].includes(key),
          ) as [string, string][],
        );
      document.querySelector<HTMLElement>(click)?.click();
      const started = performance.now();
      while (performance.now() - started < budget) {
        await new Promise((resolve) => setTimeout(resolve, 5));
        for (const animation of document.querySelector(watched)?.getAnimations() ?? []) {
          const effect = animation.effect as KeyframeEffect | null;
          const frames = effect?.getKeyframes() ?? [];
          if (!effect || !frames.some((frame) => name in frame)) continue;
          const timing = effect.getTiming();
          return {
            from: pick(frames[0]),
            to: pick(frames[frames.length - 1]),
            duration: Number(timing.duration),
            easing: String(timing.easing),
          };
        }
      }
      return null;
    },
    trigger,
    target,
    property,
    watchMs,
  );
}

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
  await browser.waitUntil(async () => (await running(`${section} [data-underline]`)) === 0);
}

describe("the ported motion", () => {
  before(async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    await loadSample("http-ws", HTTP_NODES);
    await closeAll();
  });

  afterEach(async () => {
    await restoreMotion();
    if (!(await $("#sidebar").isExisting())) await $("#toggle-sidebar").click();
    await expect($("#sidebar")).toBeExisting();
    await closeAll();
  });

  after(async () => {
    await loadSample("ws", FIXTURE_ROW_COUNT);
    await waitForTree(FIXTURE_ROW_COUNT);
  });

  it("givenTheSidebar_whenToggled_thenItSlidesShutAndOpenOnTheDrawerCurve", async () => {
    const shut = await animationAfterClick("#toggle-sidebar", "#sidebar", "flexGrow");
    expect(shut).not.toBeNull();
    expect(shut?.to.flexGrow).toBe("0");
    expect(Number(shut?.from.flexGrow)).toBeGreaterThan(0);
    expect(shut?.duration).toBe(SIDEBAR_SLIDE_MS);
    expect(shut?.easing).toBe(DRAWER_EASING);
    await expect($("#sidebar")).not.toBeExisting();
    await expect($("main")).toHaveAttribute("style", expect.stringContaining("flex: 1 1 0%"));
    await browser.waitUntil(async () => (await running("main")) === 0, { timeoutMsg: "the editor kept sliding" });

    const opened = await animationAfterClick("#toggle-sidebar", "#sidebar", "flexGrow");
    expect(opened).not.toBeNull();
    expect(opened?.from.flexGrow).toBe("0");
    const share = Number(await $("#sidebar").getAttribute("data-share"));
    expect(Number(opened?.to.flexGrow)).toBeCloseTo(share, 3);
    expect(opened?.easing).toBe(DRAWER_EASING);
    await browser.waitUntil(async () => (await $("#sidebar").getAttribute("data-sliding")) === null, {
      timeoutMsg: "the sidebar never settled",
    });
    expect(await running("#sidebar")).toBe(0);
    const grow = await browser.execute(() => Number(getComputedStyle(document.querySelector("#sidebar")!).flexGrow));
    expect(grow).toBeCloseTo(share, 3);
  });

  it("givenASidebarSlidingShut_whenToggledAgain_thenItSlidesBackFromWhereItGot", async () => {
    const share = Number(await $("#sidebar").getAttribute("data-share"));
    const back = await browser.execute(async (full: number) => {
      const toggle = document.querySelector<HTMLElement>("#toggle-sidebar");
      const shutting = () =>
        document
          .querySelector("#sidebar")
          ?.getAnimations()
          .find((animation) => Number((animation.effect as KeyframeEffect).getKeyframes().at(-1)?.flexGrow) < full);
      toggle?.click();
      // Under load a timer can outlast the whole slide, so hold the shut a third of the way instead.
      let shut = shutting();
      for (let tick = 0; tick < 400 && !shut; tick += 1) {
        await new Promise((resolve) => setTimeout(resolve, 5));
        shut = shutting();
      }
      shut?.pause();
      if (shut) shut.currentTime = 60;
      toggle?.click();
      for (let tick = 0; tick < 40; tick += 1) {
        await new Promise((resolve) => setTimeout(resolve, 5));
        const frames = document
          .querySelector("#sidebar")
          ?.getAnimations()
          .map((animation) => (animation.effect as KeyframeEffect).getKeyframes())
          .find((keyframes) => Number(keyframes.at(-1)?.flexGrow) > 0);
        if (frames) return { from: Number(frames[0].flexGrow), to: Number(frames.at(-1)?.flexGrow) };
      }
      return null;
    }, share);
    expect(back).not.toBeNull();
    expect(back?.from).toBeLessThan(share);
    expect(back?.to).toBeCloseTo(share, 3);
    await browser.waitUntil(async () => (await $("#sidebar").getAttribute("data-sliding")) === null, {
      timeoutMsg: "the sidebar never settled",
    });
    await expect($("#sidebar")).toBeExisting();
    expect(await running("#sidebar")).toBe(0);
  });

  it("givenReducedMotion_whenTheSidebarIsToggled_thenItSnaps", async () => {
    await reduceMotion();
    expect(await animationAfterClick("#toggle-sidebar", "#sidebar", "flexGrow", 100)).toBeNull();
    await expect($("#sidebar")).not.toBeExisting();
    expect(await animationAfterClick("#toggle-sidebar", "#sidebar", "flexGrow", 100)).toBeNull();
    await expect($("#sidebar")).toBeExisting();
    expect(await $("#sidebar").getAttribute("data-sliding")).toBeNull();
  });

  it("givenRequestSubTabs_whenAnotherIsPicked_thenTheUnderlineSlidesToIt", async () => {
    await open("Login");
    await $("#request-tab-params").click();
    await expect($("#request-tab-params [data-underline]")).toBeExisting();
    await browser.waitUntil(async () => (await running("#request-tab-params [data-underline]")) === 0);
    const slid = await animationAfterClick("#request-tab-headers", "#request-tab-headers [data-underline]", "transform");
    expect(slid).not.toBeNull();
    expect(slid?.from.transform).toMatch(UNDERLINE_FROM_ELSEWHERE);
    expect(slid?.to.transform).toBe(UNDERLINE_AT_REST);
    expect(slid?.duration).toBe(UNDERLINE_MS);
    expect(slid?.easing).toBe(OUT_EASING);
    await expect($("#request-tab-params [data-underline]")).not.toBeExisting();
    await browser.waitUntil(async () => (await running("#request-tab-headers [data-underline]")) === 0, {
      timeoutMsg: "the underline never came to rest",
    });
  });

  it("givenReducedMotion_whenAnotherSubTabIsPicked_thenTheUnderlineSnaps", async () => {
    await open("Login");
    await $("#request-tab-params").click();
    await expect($("#request-tab-params [data-underline]")).toBeExisting();
    await browser.waitUntil(async () => (await running("#request-tab-params [data-underline]")) === 0);
    await reduceMotion();
    expect(
      await animationAfterClick("#request-tab-body", "#request-tab-body [data-underline]", "transform", 100),
    ).toBeNull();
    await expect($("#request-tab-body [data-underline]")).toBeExisting();
  });

  it("givenAnAuthOverrideBanner_whenItsCauseGoesAndComesBack_thenItLeavesAndArrives", async () => {
    await overriddenHeaders();
    const left = await animationAfterClick(INCLUDE_AUTHORIZATION, BANNER, "opacity");
    expect(left).not.toBeNull();
    expect(left?.from).toEqual({ opacity: "1", transform: "translateY(0px)" });
    expect(left?.to).toEqual({ opacity: "0", transform: "translateY(-4px)" });
    expect(left?.duration).toBe(BANNER_MS);
    expect(left?.easing).toBe(OUT_EASING);
    // Still drawn while it leaves, then gone.
    await expect($("[data-banner-presence=leaving]")).toBeExisting();
    await expect($(BANNER)).not.toBeExisting();

    const arrived = await animationAfterClick(INCLUDE_AUTHORIZATION, BANNER, "opacity");
    expect(arrived).not.toBeNull();
    expect(arrived?.from).toEqual({ opacity: "0", transform: "translateY(-4px)" });
    expect(arrived?.to).toEqual({ opacity: "1", transform: "translateY(0px)" });
    await browser.waitUntil(async () => (await running(BANNER)) === 0, { timeoutMsg: "the banner never settled" });
    await expect($(BANNER)).toBeDisplayed();
  });

  it("givenReducedMotion_whenABannerLeaves_thenItOnlyFades", async () => {
    await overriddenHeaders();
    await reduceMotion();
    const left = await animationAfterClick(INCLUDE_AUTHORIZATION, BANNER, "opacity");
    expect(left?.from).toEqual({ opacity: "1" });
    expect(left?.to).toEqual({ opacity: "0" });
    await expect($(BANNER)).not.toBeExisting();
    const arrived = await animationAfterClick(INCLUDE_AUTHORIZATION, BANNER, "opacity");
    expect(arrived?.from).toEqual({ opacity: "0" });
    expect(arrived?.to).toEqual({ opacity: "1" });
  });

  it("givenTwoRequestTabsOnDifferentSections_whenSwitched_thenTheSectionUnderlineSlidesAcross", async () => {
    await openOnSection("Login", "#request-tab-params");
    await openOnSection("Side Login", "#request-tab-headers");
    const slid = await animationAfterClick(LOGIN_TAB, "#request-tab-params [data-underline]", "transform");
    expect(slid).not.toBeNull();
    expect(slid?.from.transform).toMatch(UNDERLINE_FROM_ELSEWHERE);
    expect(slid?.to.transform).toBe(UNDERLINE_AT_REST);
    expect(slid?.duration).toBe(UNDERLINE_MS);
    expect(slid?.easing).toBe(OUT_EASING);
    await browser.waitUntil(async () => (await running("#request-tab-params [data-underline]")) === 0, {
      timeoutMsg: "the underline never came to rest",
    });
  });

  it("givenTwoRequestTabsOnTheSameSection_whenSwitched_thenTheUnderlineStaysStill", async () => {
    await openOnSection("Login", "#request-tab-headers");
    await openOnSection("Side Login", "#request-tab-headers");
    expect(await animationAfterClick(LOGIN_TAB, "#request-tab-headers [data-underline]", "transform", 150)).toBeNull();
  });

  it("givenReducedMotion_whenARequestTabIsSwitched_thenTheUnderlineSnaps", async () => {
    await openOnSection("Login", "#request-tab-params");
    await openOnSection("Side Login", "#request-tab-headers");
    await reduceMotion();
    expect(await animationAfterClick(LOGIN_TAB, "#request-tab-params [data-underline]", "transform", 150)).toBeNull();
    await expect($("#request-tab-params [data-underline]")).toBeExisting();
  });
});

