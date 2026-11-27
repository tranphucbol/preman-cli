import { readFileSync } from "node:fs";
import { join } from "node:path";
import { $, browser, expect } from "@wdio/globals";
import { pick, row, waitForTree } from "../support.js";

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
    await pick("#theme-select", NEXT_THEME.id);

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
});
