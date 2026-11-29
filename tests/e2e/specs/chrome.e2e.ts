import { execFileSync } from "node:child_process";
import { $, $$, browser, expect } from "@wdio/globals";
import { Key } from "webdriverio";
import { closeAll, closeSettings, invoke, loadSample, open, waitForTree } from "../support.js";

// The window chrome the user compared against Electron's side by side (handoff
// `desktop-bugs-chrome.md`): the title bar that moves the window, the environment picker's list,
// and every menu hanging from the control that opened it.
const FIXTURE_ROW_COUNT = 7;
// `http-ws`: QC is its only environment, so it is the one chosen.
const HTTP_NODES = 10;
// The picker's sentinels (`shell.rs`); a NUL never appears in an environment's name.
const NO_ENVIRONMENT = "\u0000none";
const CREATE_ENVIRONMENT = "\u0000create";
const CREATE_PERSONAL_ENVIRONMENT = "\u0000create-personal";
/** Radix's `sideOffset` on a dropdown and a select, and Select's collision padding. */
const SIDE_OFFSET_PX = 4;
const SELECT_PADDING_PX = 10;
const TOLERANCE_PX = 1;
const GESTURE_SETTLE_MS = 200;

interface Box {
  left: number;
  top: number;
  right: number;
  bottom: number;
  width: number;
}

function box(selector: string): Promise<Box | null> {
  return browser.execute((target: string) => {
    const rect = document.querySelector(target)?.getBoundingClientRect();
    return rect ? { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom, width: rect.width } : null;
  }, selector);
}

/** A surface's resting box: once its enter scale has finished, so the edges are where they stay. */
async function settledBox(selector: string): Promise<Box> {
  await expect($(selector)).toBeDisplayed();
  await browser.waitUntil(
    () => browser.execute((target: string) => document.querySelector(target)?.getAnimations().length === 0, selector),
    { timeoutMsg: `${selector} never settled` },
  );
  const found = await box(selector);
  if (!found) throw new Error(`no ${selector}`);
  return found;
}

/** Has the shell write the title bar's gestures down instead of moving the window. */
async function recordWindowGestures(): Promise<void> {
  await invoke("e2e_record_gestures", { on: true });
}

async function stopRecording(): Promise<void> {
  await invoke("e2e_record_gestures", { on: false });
}

/** What the shell was asked for; the page's IPC is asynchronous, so wait until it has `count`. */
async function gestures(count: number): Promise<string[]> {
  if (count > 0) {
    await browser.waitUntil(async () => ((await invoke<string[]>("e2e_gestures")) ?? []).length >= count, {
      timeoutMsg: `fewer than ${count} gestures arrived`,
    });
  } else {
    // Nothing is meant to come: give anything that would a moment to arrive.
    await browser.pause(GESTURE_SETTLE_MS);
  }
  return (await invoke<string[]>("e2e_gestures")) ?? [];
}

/** A primary press (and, with `release`, its release) on `selector`, `detail` clicks deep. */
async function press(selector: string, detail: number, release?: { dx: number }): Promise<void> {
  await browser.execute(
    (target: string, clicks: number, moved: number | null) => {
      const element = document.querySelector(target);
      if (!element) throw new Error(`no ${target}`);
      const rect = element.getBoundingClientRect();
      const at = { clientX: rect.left + rect.width / 2, clientY: rect.top + rect.height / 2 };
      const init = { bubbles: true, cancelable: true, button: 0, detail: clicks, ...at };
      element.dispatchEvent(new MouseEvent("mousedown", init));
      if (moved !== null) {
        element.dispatchEvent(new MouseEvent("mouseup", { ...init, clientX: at.clientX + moved }));
      }
    },
    selector,
    detail,
    release ? release.dx : null,
  );
}

function optionValues(list: string): Promise<string[]> {
  return browser.execute(
    (target: string) =>
      [...document.querySelectorAll<HTMLElement>(`${target} [role=option]`)].map((option) => option.dataset.value ?? ""),
    list,
  );
}

function highlighted(list: string): Promise<string | null> {
  return browser.execute(
    (target: string) => document.querySelector<HTMLElement>(`${target} [data-highlighted]`)?.dataset.value ?? null,
    list,
  );
}

function focusedId(): Promise<string> {
  return browser.execute(() => document.activeElement?.id ?? "");
}

describe("the window chrome", () => {
  before(async () => {
    await closeSettings();
    // The fixture catalog arrives first; a sample swapped in before it would be replaced by it.
    await waitForTree(FIXTURE_ROW_COUNT);
    await loadSample("http-ws", HTTP_NODES);
    await closeAll();
  });

  after(async () => {
    await loadSample("ws", FIXTURE_ROW_COUNT);
    await waitForTree(FIXTURE_ROW_COUNT);
  });

  afterEach(async () => {
    await stopRecording();
    await browser.keys([Key.Escape]);
    if (await $("#variables-close").isExisting()) await $("#variables-close").click();
  });

  describe("the title bar", () => {
    it("givenThePageLoaded_whenItsMarkupIsRead_thenNoTauriDragRegionIsLeftForTheRefusedPlugin", async () => {
      expect(await $$("[data-tauri-drag-region]").length).toBe(0);
    });

    it("givenAPressOnTheBar_whenItIsNotOnAControl_thenTheWindowIsAskedToDrag", async () => {
      await recordWindowGestures();
      await press("#title-bar", 1);
      await press("#title-bar > div:nth-child(2)", 1);
      expect(await gestures(2)).toEqual(["drag", "drag"]);
    });

    it("givenAPressOnAControlInTheBar_whenItLands_thenTheWindowStaysPut", async () => {
      await recordWindowGestures();
      await press("#workspace-picker", 1);
      await press("#workspace-picker span", 1);
      await press("#open-settings", 1);
      expect(await gestures(0)).toEqual([]);
    });

    it("givenADoubleClickOnTheBar_whenReleasedWhereItPressed_thenTheSystemDoubleClickActionRuns", async () => {
      await recordWindowGestures();
      await press("#title-bar > div:nth-child(2)", 2, { dx: 0 });
      // A second press that wanders before it lets go is a drag, as on AppKit's own title bar.
      await press("#title-bar > div:nth-child(2)", 2, { dx: 12 });
      await press("#workspace-picker", 2, { dx: 0 });
      expect(await gestures(1)).toEqual(["title-bar-double-click"]);
      expect(await gestures(0)).toEqual(["title-bar-double-click"]);
    });

    it("givenTheSystemZoomsOnDoubleClick_whenTheShellIsAsked_thenTheWindowZoomsAndBack", async function () {
      let action = "";
      try {
        action = execFileSync("defaults", ["read", "-g", "AppleActionOnDoubleClick"], { encoding: "utf8" }).trim();
      } catch {
        // No key: the system default, which is a zoom.
      }
      if (process.platform !== "darwin" || action === "Minimize" || action === "None") this.skip();
      const before = await invoke<{ width: number; height: number }>("e2e_bounds");
      await invoke("control_window", { action: "title-bar-double-click" });
      await browser.waitUntil(
        async () => (await invoke<{ width: number }>("e2e_bounds"))?.width !== before?.width,
        { timeoutMsg: "the window never zoomed" },
      );
      await invoke("control_window", { action: "title-bar-double-click" });
      await browser.waitUntil(
        async () => {
          const now = await invoke<{ width: number; height: number }>("e2e_bounds");
          return now?.width === before?.width && now?.height === before?.height;
        },
        { timeoutMsg: "the window never came back" },
      );
    });
  });

  describe("the environment picker", () => {
    const list = "#environment-select-list";

    it("givenThePicker_whenOpened_thenRadixsListHangsUnderItInsideTheWindow", async () => {
      await $("#environment-select").click();
      const trigger = await box("#environment-select");
      const surface = await settledBox(list);
      const width = await browser.execute(() => document.documentElement.clientWidth);
      expect(trigger).not.toBeNull();
      expect(Math.abs(surface.top - (trigger!.bottom + SIDE_OFFSET_PX))).toBeLessThanOrEqual(TOLERANCE_PX);
      expect(surface.width).toBeGreaterThanOrEqual(trigger!.width - TOLERANCE_PX);
      expect(surface.right).toBeLessThanOrEqual(width - SELECT_PADDING_PX + TOLERANCE_PX);
      await expect($("#environment-select")).toHaveAttribute("aria-expanded", "true");
    });

    it("givenTheOpenList_whenRead_thenItHasElectronsRowsTickSeparatorAndCommands", async () => {
      await $("#environment-select").click();
      await expect($(list)).toBeDisplayed();
      expect(await optionValues(list)).toEqual([NO_ENVIRONMENT, "QC", CREATE_ENVIRONMENT, CREATE_PERSONAL_ENVIRONMENT]);
      const rows = await browser.execute((target: string) => {
        const options = [...document.querySelectorAll<HTMLElement>(`${target} [role=option]`)];
        return options.map((option) => ({
          text: option.textContent ?? "",
          selected: option.getAttribute("aria-selected"),
          tick: option.querySelector(".text-accent svg") !== null,
          leadingIcon: option.firstElementChild?.tagName.toLowerCase() === "svg",
          separatorBefore: option.previousElementSibling?.getAttribute("role") === "separator",
        }));
      }, list);
      expect(rows.map((each) => each.text)).toEqual([
        "No environment",
        "QC",
        "New environment…",
        "New personal environment…",
      ]);
      expect(rows.map((each) => each.selected)).toEqual(["false", "true", "false", "false"]);
      expect(rows.map((each) => each.tick)).toEqual([false, true, false, false]);
      expect(rows.map((each) => each.leadingIcon)).toEqual([false, false, true, true]);
      expect(rows.map((each) => each.separatorBefore)).toEqual([false, false, true, false]);
    });

    it("givenTheOpenList_whenDrivenByKeys_thenItMovesWithoutWrappingAndPicksWithEnter", async () => {
      await open("Profile");
      await $("#environment-select").click();
      await expect($(list)).toBeDisplayed();
      expect(await focusedId()).toBe("environment-select-list");
      expect(await highlighted(list)).toBe("QC");
      await browser.keys([Key.ArrowUp]);
      expect(await highlighted(list)).toBe(NO_ENVIRONMENT);
      await browser.keys([Key.ArrowUp]);
      expect(await highlighted(list)).toBe(NO_ENVIRONMENT);
      await browser.keys([Key.End]);
      expect(await highlighted(list)).toBe(CREATE_PERSONAL_ENVIRONMENT);
      await browser.keys([Key.Home]);
      await browser.keys([Key.Enter]);
      await expect($(list)).not.toBeExisting();
      await expect($("#environment-select")).toHaveValue(NO_ENVIRONMENT);
      expect(await focusedId()).toBe("environment-select");

      await $("#environment-select").click();
      await expect($(list)).toBeDisplayed();
      await browser.keys(["q"]);
      expect(await highlighted(list)).toBe("QC");
      // Radix's typeahead takes a space typed right after a letter as part of the search.
      await browser.keys([Key.Space]);
      await expect($(list)).toBeDisplayed();
      await browser.keys([Key.Enter]);
      await expect($(list)).not.toBeExisting();
      await expect($("#environment-select")).toHaveValue("QC");
    });

    it("givenTheOpenList_whenEscapeIsPressed_thenItClosesAndTheTriggerHasTheFocus", async () => {
      await $("#environment-select").click();
      await expect($(list)).toBeDisplayed();
      await browser.keys([Key.Escape]);
      await expect($(list)).not.toBeExisting();
      expect(await focusedId()).toBe("environment-select");
      await expect($("#environment-select")).toHaveValue("QC");
    });

    // Radix's `SelectContentImpl` closes on `window` blur and resize. Both close as a dismissal,
    // so the trigger takes the focus back, as Electron's does (measured, see
    // rust/handoff/desktop-followups.md).
    for (const [event, named] of [
      ["blur", "Blur"],
      ["resize", "Resize"],
    ]) {
      it(`givenTheOpenList_whenTheWindowFires${named}_thenItClosesAndTheTriggerHasTheFocus`, async () => {
        await $("#environment-select").click();
        await expect($(list)).toBeDisplayed();
        await browser.execute((name) => window.dispatchEvent(new Event(name)), event);
        await expect($(list)).not.toBeExisting();
        expect(await focusedId()).toBe("environment-select");
        await expect($("#environment-select")).toHaveValue("QC");
      });
    }

    it("givenTheOpenList_whenAClickLandsOutside_thenItClosesAndTheTriggerHasTheFocus", async () => {
      await $("#environment-select").click();
      await expect($(list)).toBeDisplayed();
      const surface = await settledBox(list);
      const [width, height] = await browser.execute(() => [innerWidth, innerHeight]);
      const outside = { x: Math.round(width / 2), y: Math.round(height - 60) };
      expect(outside.y).toBeGreaterThan(surface.bottom);
      await browser
        .action("pointer")
        .move(outside)
        .down()
        .up()
        .perform();
      await expect($(list)).not.toBeExisting();
      expect(await focusedId()).toBe("environment-select");
      await expect($("#environment-select")).toHaveValue("QC");
    });

    it("givenAnOpenListInAScrollingPane_whenThePaneScrolls_thenTheListFollowsItsTrigger", async () => {
      await open("Side Login");
      await $("#request-tab-auth").click();
      await expect($("#auth-type")).toBeDisplayed();
      await $("#auth-type").click();
      const before = await settledBox("#auth-type-list");
      const trigger = await box("#auth-type");
      expect(Math.abs(before.top - (trigger!.bottom + SIDE_OFFSET_PX))).toBeLessThanOrEqual(TOLERANCE_PX);
      // floating-ui's `autoUpdate` listens for a scroll on every ancestor of the trigger. The pane
      // is padded so it has somewhere to scroll to; what scrolls it is the page, as a wheel or a
      // keyboard scroll the backdrop does not stop would.
      const scrolled = await browser.execute(() => {
        let pane = document.querySelector("#auth-type")?.parentElement ?? null;
        while (pane && !/(auto|scroll)/.test(getComputedStyle(pane).overflowY)) {
          pane = pane.parentElement;
        }
        if (!pane) return 0;
        pane.dataset.e2eScrolled = "";
        pane.style.paddingBottom = "2000px";
        pane.scrollTop += 40;
        return pane.scrollTop;
      });
      expect(scrolled).toBeGreaterThan(0);
      try {
        await browser.waitUntil(
          async () => {
            const moved = await box("#auth-type");
            const surface = await box("#auth-type-list");
            return (
              moved !== null &&
              surface !== null &&
              Math.abs(moved.top - (trigger!.top - scrolled)) <= TOLERANCE_PX &&
              Math.abs(surface.top - (moved.bottom + SIDE_OFFSET_PX)) <= TOLERANCE_PX
            );
          },
          { timeoutMsg: "the open list stayed where the trigger was before the pane scrolled" },
        );
        const after = await box("#auth-type-list");
        expect(Math.abs(after!.left - before.left)).toBeLessThanOrEqual(TOLERANCE_PX);
      } finally {
        await browser.execute(() => {
          const pane = document.querySelector<HTMLElement>("[data-e2e-scrolled]");
          if (!pane) return;
          pane.scrollTop = 0;
          pane.style.removeProperty("padding-bottom");
          delete pane.dataset.e2eScrolled;
        });
      }
      await browser.keys([Key.Escape]);
      await expect($("#auth-type-list")).not.toBeExisting();
    });
  });

  describe("menus hang from their trigger", () => {
    it("givenTheVariablesPane_whenDuplicateIsClicked_thenItsMenuEndsUnderTheButton", async () => {
      await $("#environment-variables").click();
      await expect($("#variables-duplicate")).toBeDisplayed();
      await $("#variables-duplicate").click();
      const trigger = await box("#variables-duplicate");
      const menu = await settledBox("[role=menu]");
      expect(Math.abs(menu.right - trigger!.right)).toBeLessThanOrEqual(TOLERANCE_PX);
      expect(Math.abs(menu.top - (trigger!.bottom + SIDE_OFFSET_PX))).toBeLessThanOrEqual(TOLERANCE_PX);
      await expect($("[role=menu]")).toHaveText(expect.stringContaining("Duplicate “QC”…"));
      await browser.keys([Key.Escape]);
      await expect($("[role=menu]")).not.toBeExisting();
      expect(await focusedId()).toBe("variables-duplicate");
    });

    it("givenTheWorkspacePicker_whenClicked_thenItsMenuStartsUnderIt", async () => {
      await $("#workspace-picker").click();
      const trigger = await box("#workspace-picker");
      const menu = await settledBox("[role=menu]");
      expect(Math.abs(menu.left - trigger!.left)).toBeLessThanOrEqual(TOLERANCE_PX);
      expect(Math.abs(menu.top - (trigger!.bottom + SIDE_OFFSET_PX))).toBeLessThanOrEqual(TOLERANCE_PX);
    });

    it("givenASelectInsideACentredDialog_whenOpened_thenItsListStillHangsUnderTheTrigger", async () => {
      await open("Login");
      await $("#create-node").click();
      await expect($("#ask-dialog")).toBeDisplayed();
      await settledBox("#ask-dialog");
      await $("#ask-create-destination").click();
      const trigger = await box("#ask-create-destination");
      const surface = await settledBox("#ask-create-destination-list");
      expect(Math.abs(surface.left - trigger!.left)).toBeLessThanOrEqual(TOLERANCE_PX);
      expect(Math.abs(surface.top - (trigger!.bottom + SIDE_OFFSET_PX))).toBeLessThanOrEqual(TOLERANCE_PX);
      await browser.keys([Key.Escape]);
      await expect($("#ask-create-destination-list")).not.toBeExisting();
      await expect($("#ask-dialog")).toBeDisplayed();
      await $("#ask-cancel").click();
    });
  });
});
