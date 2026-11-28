import { readFileSync } from "node:fs";
import { join } from "node:path";
import { $, browser, expect } from "@wdio/globals";
import { row, waitForTree } from "../support.js";

// The values the Rust appearance crate must reach, copied from the TypeScript themes it is
// proven against (`rust/desktop/appearance/tests/parity.rs`).
const DEFAULT_THEME = { id: "preman-dark", canvas: "#0e1016", status: "preman Dark · dark · default" };
const NEXT_THEME = { id: "solarized-light", canvas: "#fdf6e3", status: "Solarized · light · default" };
// `app/src/window.rs` pins the e2e build's content to this, as `test/app/harness.ts` does.
const PINNED_VIEWPORT = { width: 1200, height: 800 };
const COMPACT_BAR = "36px";
const STATE_FILE = "state.json";
const FIXTURE_ROW_COUNT = 7;
const PING_MESSAGE = '"text": "ping"';
const THEME_COUNT = 43;
const SWATCH_COUNT = 9;
const COMPACT_ROW_LABEL = "24px row";
const MISSING_FAMILY = "Preman Missing Mono";

function rootStyle(property: string): Promise<string> {
  return browser.execute(
    (name: string) => document.documentElement.style.getPropertyValue(name).trim(),
    property,
  );
}

function savedPreferences(): Record<string, unknown> {
  const profile = process.env.PREMAN_PROFILE_DIR;
  if (!profile) throw new Error("PREMAN_PROFILE_DIR is not set; wdio.conf.ts makes it");
  const state = JSON.parse(readFileSync(join(profile, STATE_FILE), "utf8")) as {
    preferences: Record<string, unknown>;
  };
  return state.preferences;
}

describe("the Tauri shell", () => {
  it("givenALaunch_whenTheWindowOpens_thenItShowsTheLayoutAndTheDefaultTheme", async () => {
    await expect(browser).toHaveTitle("preman");
    await expect($("#title-bar")).toBeDisplayed();
    await expect($("#sidebar")).toBeDisplayed();
    await waitForTree(FIXTURE_ROW_COUNT);
    await expect($("#empty-editor")).toBeDisplayed();

    const viewport = await browser.execute(() => ({ width: window.innerWidth, height: window.innerHeight }));
    expect(viewport).toEqual(PINNED_VIEWPORT);

    expect(await rootStyle("--color-canvas")).toBe(DEFAULT_THEME.canvas);
    expect(await rootStyle("color-scheme")).toBe("dark");
    await expect($("#status-theme")).toHaveText(DEFAULT_THEME.status);
  });

  it("givenARequest_whenItsRowIsClicked_thenTheEditorIslandShowsItsMessage", async () => {
    await row("Ping").click();
    await expect($("#request-editor")).toBeDisplayed();
    await expect($("#response-pane")).toBeDisplayed();
    const editor = $("[data-editor='json-template'] .cm-editor");
    await expect(editor).toBeDisplayed();
    await expect($("[data-editor='json-template'] .cm-content")).toHaveText(expect.stringContaining(PING_MESSAGE));
  });

  it("givenSettings_whenAnotherThemeAndDensityArePicked_thenTheTokensChangeAndPersist", async () => {
    await $("#open-settings").click();
    await $(`#theme-${NEXT_THEME.id}`).click();

    await browser.waitUntil(async () => (await rootStyle("--color-canvas")) === NEXT_THEME.canvas, {
      timeoutMsg: `--color-canvas never became ${NEXT_THEME.canvas}`,
    });
    expect(await rootStyle("color-scheme")).toBe("light");
    await expect($("#status-theme")).toHaveText(NEXT_THEME.status);

    await $("#density-compact").click();
    await browser.waitUntil(async () => (await rootStyle("--spacing-bar")) === COMPACT_BAR, {
      timeoutMsg: `--spacing-bar never became ${COMPACT_BAR}`,
    });

    await browser.waitUntil(() => savedPreferences().density === "compact", {
      timeoutMsg: "the shell never wrote the preferences to the profile",
    });
    expect(savedPreferences()).toMatchObject({ themeId: NEXT_THEME.id, density: "compact" });
  });

  it("givenAppearance_whenItRenders_thenThemesAreSwatchCardsAndDensitiesNameTheirRow", async () => {
    if (!(await $("#settings").isExisting())) await $("#open-settings").click();
    const cards = await browser.execute(() =>
      [...document.querySelectorAll("[role=radiogroup][aria-label=Theme] > label")].map(
        (card) => card.querySelectorAll("[aria-hidden=true] > span").length,
      ),
    );
    expect(cards).toHaveLength(THEME_COUNT);
    expect(new Set(cards)).toEqual(new Set([SWATCH_COUNT]));
    await expect($(`#theme-${NEXT_THEME.id} input`)).toBeSelected();
    await expect($("#density-compact")).toHaveText(expect.stringContaining(COMPACT_ROW_LABEL));
  });

  it("givenAMissingFamily_whenItIsTypedThenLeft_thenTheHintIsLiveAndTheFamilyCommitsOnBlur", async () => {
    if (!(await $("#settings").isExisting())) await $("#open-settings").click();
    const field = $("#settings-font-mono");
    await field.setValue(MISSING_FAMILY);
    await expect($("p*=Not installed on this machine")).toBeDisplayed();
    expect(savedPreferences().fontMono ?? null).toBeNull();

    await $("#settings-font-sans").click();
    await browser.waitUntil(() => savedPreferences().fontMono === MISSING_FAMILY, {
      timeoutMsg: "the family was never committed on blur",
    });
    await field.clearValue();
    await $("#settings-font-sans").click();
    await browser.waitUntil(() => (savedPreferences().fontMono ?? null) === null, {
      timeoutMsg: "an emptied family never went back to the shipped stack",
    });
  });

  it("givenSettings_whenVariablesReplaceIt_thenOneFadesOutBeforeTheOtherFadesIn", async () => {
    if (!(await $("#settings").isExisting())) await $("#open-settings").click();
    // Read in the page: the swap is over in under a third of a second, a round trip each.
    const swap = await browser.execute(async () => {
      const settings = document.querySelector("#settings");
      document.querySelector<HTMLButtonElement>("#environment-variables")?.click();
      const fading = (element: Element | null | undefined): boolean =>
        element?.getAnimations().some((animation) =>
          (animation.effect as KeyframeEffect | null)?.getKeyframes().some((frame) => "opacity" in frame),
        ) ?? false;
      let out = false;
      let overlapped = false;
      for (let tick = 0; tick < 60; tick += 1) {
        await new Promise((resolve) => setTimeout(resolve, 5));
        out ||= settings?.isConnected === true && fading(settings.parentElement);
        const variables = document.querySelector("#variables-pane");
        overlapped ||= variables !== null && settings?.isConnected === true;
        if (variables) return { out, overlapped, in: fading(variables.parentElement) };
      }
      return { out, overlapped, in: false };
    });
    expect(swap).toEqual({ out: true, overlapped: false, in: true });
    await $("#variables-close").click();
    await expect($("#variables-pane")).not.toBeExisting();
  });
});
