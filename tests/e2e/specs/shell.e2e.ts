import { readFileSync } from "node:fs";
import { join } from "node:path";
import { $, browser, expect } from "@wdio/globals";
import { held, only } from "../held.js";
import { pick, row, waitForTree } from "../support.js";

// The values the Rust appearance crate must reach, copied from the TypeScript themes it is
// proven against (`crates/preman-appearance/tests/parity.rs`).
const DEFAULT_THEME = { id: "preman-dark", canvas: "#0e1016" };
const NEXT_THEME = { id: "solarized-light", canvas: "#fdf6e3" };
// `apps/desktop/src/window.rs` pins the e2e build's content to this, as `test/app/harness.ts` does.
const PINNED_VIEWPORT = { width: 1200, height: 800 };
// On Linux the app menu is a GTK menu bar inside the window, so the webview gets the pinned
// height less that bar's, which the theme and the fonts decide.
const MENU_IN_WINDOW = process.platform === "linux";
const MENU_BAR_CEILING_PX = 48;
const COMPACT_BAR = "36px";
const STATE_FILE = "state.json";
const FIXTURE_ROW_COUNT = 7;
const PING_MESSAGE = '"text": "ping"';
const THEME_COUNT = 43;
const SWATCH_COUNT = 11;
const COMPACT_ROW_LABEL = "24px row";
const MISSING_FAMILY = "Preman Missing Mono";

function rootStyle(property: string): Promise<string> {
  return browser.execute((name: string) => document.documentElement.style.getPropertyValue(name).trim(), property);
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
    if (MENU_IN_WINDOW) {
      expect(viewport.width).toBe(PINNED_VIEWPORT.width);
      expect(viewport.height).toBeLessThan(PINNED_VIEWPORT.height);
      expect(viewport.height).toBeGreaterThan(PINNED_VIEWPORT.height - MENU_BAR_CEILING_PX);
    } else {
      expect(viewport).toEqual(PINNED_VIEWPORT);
    }

    expect(await rootStyle("--color-canvas")).toBe(DEFAULT_THEME.canvas);
    expect(await rootStyle("color-scheme")).toBe("dark");
    // Electron's status bar names no theme: the theme is what the window is painted in.
    await expect($("#status-theme")).not.toExist();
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
    await pick("#settings-theme", NEXT_THEME.id);

    await browser.waitUntil(async () => (await rootStyle("--color-canvas")) === NEXT_THEME.canvas, {
      timeoutMsg: `--color-canvas never became ${NEXT_THEME.canvas}`,
    });
    expect(await rootStyle("color-scheme")).toBe("light");

    await $("#density-compact").click();
    await browser.waitUntil(async () => (await rootStyle("--spacing-bar")) === COMPACT_BAR, {
      timeoutMsg: `--spacing-bar never became ${COMPACT_BAR}`,
    });

    await browser.waitUntil(() => savedPreferences().density === "compact", {
      timeoutMsg: "the shell never wrote the preferences to the profile",
    });
    expect(savedPreferences()).toMatchObject({ themeId: NEXT_THEME.id, density: "compact" });
  });

  it("givenAppearance_whenTheThemeListOpens_thenEachThemeIsASwatchRowAndDensitiesNameTheirRow", async () => {
    if (!(await $("#settings").isExisting())) await $("#open-settings").click();
    await expect($("#settings-theme")).toHaveAttribute("value", NEXT_THEME.id);
    await expect($$("#settings-theme [aria-hidden=true] > span")).toBeElementsArrayOfSize(SWATCH_COUNT);
    const trigger = await $("#settings-theme").getSize("width");
    const chevronEnd = await browser.execute(() => {
      const button = document.querySelector("#settings-theme")!.getBoundingClientRect();
      const chevron = document.querySelector("#settings-theme > svg")!.getBoundingClientRect();
      return button.right - chevron.right;
    });
    // The chevron ends the full-width trigger, not the short value.
    expect(chevronEnd).toBeLessThan(trigger / 10);
    await $("#settings-theme").click();
    await expect($("#settings-theme-list")).toBeDisplayed();
    const rows = await browser.execute(() =>
      [...document.querySelectorAll("#settings-theme-list [role=option]")].map(
        (option) => option.querySelectorAll("[aria-hidden=true] > span").length,
      ),
    );
    expect(rows).toHaveLength(THEME_COUNT);
    expect(new Set(rows)).toEqual(new Set([SWATCH_COUNT]));
    await expect($(`#settings-theme-list [role=option][data-value=${NEXT_THEME.id}]`)).toHaveAttribute(
      "aria-selected",
      "true",
    );
    await browser.keys("Escape");
    await expect($("#settings-theme-list")).not.toBeExisting();
    await expect($("#density-compact")).toHaveText(expect.stringContaining(COMPACT_ROW_LABEL));
  });

  it("givenAMissingFamily_whenItIsTypedThenLeft_thenTheHintIsLiveAndTheFamilyCommitsOnBlur", async () => {
    if (!(await $("#settings").isExisting())) await $("#open-settings").click();
    const field = $("#settings-font-mono");
    await field.setValue(MISSING_FAMILY);
    await expect($("p*=Not installed. Using the shipped stack.")).toBeDisplayed();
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
    // Each fade is held where it starts: the swap waits for the fade-out's timer, not its frames.
    const [out, into] = await held([
      { click: "#environment-variables" },
      { capture: ":has(> #settings)", property: "opacity", at: [0], exists: ["#variables-pane"] },
      { capture: ":has(> #variables-pane)", property: "opacity", at: [0], exists: ["#settings"] },
    ]);
    const leaving = only([out], "settings fading out");
    const arriving = only([into], "variables fading in");
    expect([leaving.from.opacity, leaving.to.opacity]).toEqual(["1", "0"]);
    expect(leaving.exists["#variables-pane"]).toBe(false);
    expect([arriving.from.opacity, arriving.to.opacity]).toEqual(["0", "1"]);
    expect(arriving.exists["#settings"]).toBe(false);
    await $("#variables-close").click();
    await expect($("#variables-pane")).not.toBeExisting();
  });
});
