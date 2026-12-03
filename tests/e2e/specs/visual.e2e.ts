import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { $, browser, expect } from "@wdio/globals";
import { Key } from "webdriverio";
import { closeAll, closeSettings, loadSample, open, waitForTree, unstyledClasses } from "../support.js";

// What Electron draws at the pinned 1200x800 and the default density, measured with Playwright on
// `packages/desktop/dist` (docs/migration/handoff/desktop-bugs-visual.md); the Tauri page has to match it.
const ELECTRON = {
  checkboxSize: 12,
  findFieldHeight: 30,
  findLeadPadding: "32px",
  replacePadding: "8px",
  counterMinWidth: "56px",
} as const;
// `controls::Switch` as `shell.css` draws it: 1.75rem by 1rem.
const SWITCH = { width: 28, height: 16 } as const;
const HTTP_NODES = 10;
const FIXTURE_ROW_COUNT = 7;
const BAR = "[role=search][aria-label=Find]";
const PARAM_BOX = "input[type=checkbox][aria-label='Include page']";
const SHOW_REPLACE = "button[aria-label='Replace (⌘⌥F)']";

// Off unless asked for: before/after pictures for the handoff, cropped by the rect saved beside.
const OUTPUT_DIR = process.env.PREMAN_SCREENSHOT_DIR;

async function picture(name: string, selector: string): Promise<void> {
  if (!OUTPUT_DIR) return;
  const rect = await browser.execute((query: string) => {
    const box = document.querySelector(query)?.getBoundingClientRect();
    return box ? { x: box.x, y: box.y, width: box.width, height: box.height, scale: window.devicePixelRatio } : null;
  }, selector);
  await browser.saveScreenshot(join(OUTPUT_DIR, `${name}.png`));
  writeFileSync(join(OUTPUT_DIR, `${name}.json`), JSON.stringify(rect));
}

interface Box {
  readonly x: number;
  readonly width: number;
  readonly height: number;
}

function box(selector: string): Promise<Box | null> {
  return browser.execute((query: string) => {
    const rect = document.querySelector(query)?.getBoundingClientRect();
    return rect ? { x: rect.x, width: rect.width, height: rect.height } : null;
  }, selector);
}

function style(selector: string, property: string, pseudo: string | null = null): Promise<string> {
  return browser.execute(
    (query: string, name: string, element: string | null) => {
      const target = document.querySelector(query);
      return target ? getComputedStyle(target, element).getPropertyValue(name) : "";
    },
    selector,
    property,
    pseudo,
  );
}

/** A token as the page resolves it, so a colour is compared to a colour and never to a hex. */
function token(name: string): Promise<string> {
  return browser.execute((variable: string) => {
    const probe = document.createElement("div");
    probe.style.color = `var(${variable})`;
    document.body.append(probe);
    const resolved = getComputedStyle(probe).color;
    probe.remove();
    return resolved;
  }, name);
}

describe("the Electron look, in WebKit", () => {
  before(async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    await loadSample("http-ws", HTTP_NODES);
    await closeAll();
  });

  afterEach(async () => {
    if (await $("#close-confirm").isExisting()) await $("#close-discard").click();
    await closeAll();
  });

  after(async () => {
    await loadSample("ws", FIXTURE_ROW_COUNT);
    await waitForTree(FIXTURE_ROW_COUNT);
  });

  it("givenTheStatusBar_whenItRenders_thenItNamesNoTheme", async () => {
    await expect($("#toggle-console")).toBeDisplayed();
    await picture("status", "footer");
    await expect($("#status-theme")).not.toExist();
  });

  it("givenTheBodyEditor_whenReplaceOpens_thenTheBarIsLaidOutAsElectronLaysItOut", async () => {
    await open("Login");
    await $("[data-editor='json-template'] .cm-content").click();
    await browser.keys([Key.Command, "f"]);
    await $(SHOW_REPLACE).click();
    const replace = `${BAR} input[aria-label=Replace]`;
    await expect($(replace)).toBeDisplayed();
    // The caret turns over `transition-transform`; picture it once it has settled.
    await browser.waitUntil(async () => (await style(`${BAR} button svg`, "rotate")) === "90deg", {
      timeoutMsg: "the replace caret never turned",
    });
    await $(`${BAR} input[aria-label=Find]`).click();
    await picture("find", BAR);

    // Every class the Electron find bar is written with has a rule in this page's stylesheet.
    expect(await unstyledClasses(BAR)).toEqual([]);
    const find = await box(`${BAR} input[aria-label=Find]`);
    const replacement = await box(replace);
    expect(replacement?.x).toBe(find?.x);
    expect(find?.height).toBe(ELECTRON.findFieldHeight);
    expect(replacement?.height).toBe(ELECTRON.findFieldHeight);
    expect(await style(`${BAR} input[aria-label=Find]`, "padding-left")).toBe(ELECTRON.findLeadPadding);
    expect(await style(replace, "padding-left")).toBe(ELECTRON.replacePadding);
    expect(await style(`${BAR} span.tabular-nums`, "min-width")).toBe(ELECTRON.counterMinWidth);
  });

  it("givenAKeyValueGrid_whenARowIsToggled_thenItsCheckboxIsChromiumsTwelvePixelBox", async () => {
    await open("Profile");
    await $("#request-tab-params").click();
    await expect($(PARAM_BOX)).toBeChecked();
    await picture("checkbox", `${PARAM_BOX}`);

    const checked = await box(PARAM_BOX);
    expect(checked?.width).toBe(ELECTRON.checkboxSize);
    expect(checked?.height).toBe(ELECTRON.checkboxSize);
    expect(await style(PARAM_BOX, "appearance")).toBe("none");
    expect(await style(PARAM_BOX, "background-color")).toBe(await token("--color-accent"));
    expect(await style(PARAM_BOX, "background-color", "::before")).toBe(await token("--color-canvas"));

    await $(PARAM_BOX).click();
    await expect($(PARAM_BOX)).not.toBeChecked();
    await picture("checkbox-unchecked", PARAM_BOX);
    expect(await style(PARAM_BOX, "background-color")).toBe(await token("--color-control"));
    expect(await style(PARAM_BOX, "border-top-color")).toBe(await token("--color-ink-dim"));
  });

  it("givenSettings_whenTheUpdatesViewRenders_thenItsOnOffSettingIsTheTokenDrawnSwitch", async () => {
    await $("#open-settings").click();
    await $("#settings-tab-updates").click();
    const auto = "#update-auto-check";
    await expect($(auto)).toExist();
    await expect($(auto)).toHaveAttribute("role", "switch");
    await browser.execute((query: string) => document.querySelector(query)?.scrollIntoView(), auto);
    const rect = await box(auto);
    expect(rect?.width).toBe(SWITCH.width);
    expect(rect?.height).toBe(SWITCH.height);
    expect(await style(auto, "appearance")).toBe("none");
    // On is `ok`, never the accent: the accent is the one fill a pane gives the thing to press.
    if (!(await $(auto).isSelected())) await $(auto).click();
    expect(await style(auto, "background-color")).toBe(await token("--color-ok"));
    await closeSettings();
  });
});
