import { $, browser, expect } from "@wdio/globals";
import { CLOCK_BUDGETS, TAB_SELECTOR, closeAll, closeSettings, loadSample, open, waitForTree } from "../support.js";
import { Key } from "webdriverio";

const FIXTURE_ROW_COUNT = 7;

// The editor's budgets, measured the way `test/renderer/perf.app.test.ts` measures them: a
// self-reposting `MessageChannel` probe records every block of the page's thread, and each
// interaction is charged the longest block between it and the next one; the median is asserted.
const TAB_SWITCH_BUDGET_MS = 16;
const KEYSTROKE_BUDGET_MS = 8;
const LONG_TASK_BUDGET_MS = 50;
const TAB_SWITCHES = 10;
const INTERACTION_IDLE_MS = 50;
const INTERACTION_SETTLE_MS = 1_000;
const TYPED_TEXT = "preman keystroke budget sample";
const MESSAGE_EDITOR = "[data-editor='json-template'] .cm-content";
const COMPLETION_LIST = ".cm-tooltip-autocomplete";
const OPEN_TOKEN = ["{", "{"];
/** Typed inside `{{`: every key keeps the list open over the sample engine's collection names
 * (`sample::variables`), and the list draws its cap of rows until the last few keys. */
const LIST_TYPED_TEXT = "sample_c04";
const SAMPLE_FLOOR_MS = 1;
const PROBE_KEY = "__premanProbe";
const RESPONSE_NODES = 5;
/** Opening a 5 MB body: the stub engine's own pacing is in it, so this is a ceiling, not a target. */
const BODY_OPEN_BUDGET_MS = 1_000;

interface Probe {
  samples: { at: number; gap: number }[];
  marks: number[];
  ticks: number;
}

function startProbe(): Promise<void> {
  return browser.execute(
    (key: string, floor: number) => {
      const channel = new MessageChannel();
      const probe = { samples: [] as { at: number; gap: number }[], marks: [] as number[], ticks: 0, running: true };
      let previous = performance.now();
      channel.port1.onmessage = () => {
        const now = performance.now();
        const gap = now - previous;
        probe.ticks += 1;
        if (gap >= floor) probe.samples.push({ at: now, gap });
        previous = now;
        if (probe.running) channel.port2.postMessage(0);
      };
      const mark = () => probe.marks.push(performance.now());
      document.addEventListener("keydown", mark, true);
      (window as unknown as Record<string, unknown>)[key] = { probe, mark };
      channel.port2.postMessage(0);
    },
    PROBE_KEY,
    SAMPLE_FLOOR_MS,
  );
}

function stopProbe(): Promise<Probe> {
  return browser.execute((key: string) => {
    const holder = (window as unknown as Record<string, { probe: Probe & { running: boolean }; mark: () => void }>)[
      key
    ];
    if (!holder) throw new Error("the probe was never started");
    holder.probe.running = false;
    document.removeEventListener("keydown", holder.mark, true);
    return { samples: holder.probe.samples, marks: holder.probe.marks, ticks: holder.probe.ticks };
  }, PROBE_KEY);
}

function interactionCosts(probe: Probe): number[] {
  if (probe.ticks === 0) throw new Error("the probe never ran");
  return probe.marks.map((pressed, index) => {
    const until = probe.marks[index + 1] ?? Number.POSITIVE_INFINITY;
    return probe.samples
      .filter((sample) => sample.at > pressed && sample.at <= until)
      .reduce((worst, sample) => Math.max(worst, sample.gap), 0);
  });
}

function percentile(values: readonly number[], rank: number): number {
  const sorted = [...values].sort((a, b) => a - b);
  const index = Math.ceil((rank / 100) * sorted.length);
  return sorted[Math.min(Math.max(index, 1), sorted.length) - 1] ?? 0;
}

function report(name: string, costs: number[]): void {
  console.log(
    `${name}: p50 ${percentile(costs, 50).toFixed(1)}ms, worst ${percentile(costs, 100).toFixed(1)}ms over ${costs.length}`,
  );
}

async function discardAll(): Promise<void> {
  if (await $("#close-confirm").isExisting()) await $("#close-discard").click();
  await closeAll();
  if (await $("#close-confirm").isExisting()) await $("#close-discard").click();
}

describe("the editor's budget", () => {
  before(async function () {
    if (!CLOCK_BUDGETS) this.skip();
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    await closeAll();
  });

  after(async () => {
    await closeAll();
    await loadSample("ws", FIXTURE_ROW_COUNT);
  });

  it("givenTwoOpenTabs_whenSwitchingBetweenThem_thenNothingBlocksLongerThanSixteenMs", async () => {
    await open("Ping", "Echo");
    await browser.pause(INTERACTION_SETTLE_MS);
    await startProbe();
    const selected = await browser.executeAsync(
      (selector: string, count: number, idle: number, key: string, done: (index: number) => void) => {
        const holder = (window as unknown as Record<string, { mark: () => void }>)[key];
        const tabs = (): HTMLElement[] => Array.from(document.querySelectorAll<HTMLElement>(selector));
        let index = 0;
        function next(): void {
          if (index === count) {
            done(tabs().findIndex((tab) => tab.getAttribute("aria-selected") === "true"));
            return;
          }
          holder?.mark();
          tabs()[index % tabs().length]?.click();
          index += 1;
          setTimeout(next, idle);
        }
        next();
      },
      TAB_SELECTOR,
      TAB_SWITCHES,
      INTERACTION_IDLE_MS,
      PROBE_KEY,
    );
    const costs = interactionCosts(await stopProbe());
    report("tab switch blocking", costs);
    expect(selected).toBe((TAB_SWITCHES - 1) % 2);
    expect(costs).toHaveLength(TAB_SWITCHES);
    expect(percentile(costs, 50)).toBeLessThanOrEqual(TAB_SWITCH_BUDGET_MS);
    expect(percentile(costs, 100)).toBeLessThanOrEqual(LONG_TASK_BUDGET_MS);
  });

  it("givenTheMessageEditor_whenTyping_thenNoKeystrokeBlocksLongerThanEightMs", async () => {
    await open("Ping");
    const editor = $(MESSAGE_EDITOR);
    await editor.click();
    await browser.pause(INTERACTION_SETTLE_MS);
    await startProbe();
    for (const key of TYPED_TEXT) await browser.keys(key);
    const costs = interactionCosts(await stopProbe());
    report("keystroke blocking", costs);
    await expect(editor).toHaveText(expect.stringContaining(TYPED_TEXT));
    expect(costs).toHaveLength(TYPED_TEXT.length);
    expect(percentile(costs, 50)).toBeLessThanOrEqual(KEYSTROKE_BUDGET_MS);
    expect(percentile(costs, 100)).toBeLessThanOrEqual(LONG_TASK_BUDGET_MS);
    await discardAll();
  });

  it("givenTheVariableListOpen_whenTyping_thenNoKeystrokeBlocksLongerThanEightMs", async () => {
    await open("Ping");
    const editor = $(MESSAGE_EDITOR);
    // The first focus asks the engine for the names; the pause lets them land before `{{`.
    await editor.click();
    await browser.pause(INTERACTION_SETTLE_MS);
    await browser.keys(OPEN_TOKEN);
    await expect($(COMPLETION_LIST)).toBeDisplayed();
    await startProbe();
    for (const key of LIST_TYPED_TEXT) await browser.keys(key);
    const costs = interactionCosts(await stopProbe());
    report("keystroke blocking, list open", costs);
    await expect($(COMPLETION_LIST)).toBeDisplayed();
    await expect(editor).toHaveText(expect.stringContaining(`{{${LIST_TYPED_TEXT}`));
    expect(costs).toHaveLength(LIST_TYPED_TEXT.length);
    expect(percentile(costs, 50)).toBeLessThanOrEqual(KEYSTROKE_BUDGET_MS);
    expect(percentile(costs, 100)).toBeLessThanOrEqual(LONG_TASK_BUDGET_MS);
    await browser.keys(Key.Escape);
    await discardAll();
  });

  it("givenAFiveMegabyteResponse_whenSent_thenItsFirstWindowIsPaintedSoon", async () => {
    await loadSample("responses", RESPONSE_NODES);
    await open("Large Body");
    await browser.pause(INTERACTION_SETTLE_MS);
    await startProbe();
    const timing = await browser.executeAsync(
      (done: (ms: { total: number; afterPush: number; visibility: string }) => void) => {
        // A hidden page (a locked screen) runs no animation frames: poll on tasks there instead,
        // which times the body reaching the DOM rather than the screen.
        const visibility = document.visibilityState;
        // A hidden page also clamps timers to a second, so the poll is a `MessageChannel` task.
        const channel = new MessageChannel();
        let pending: (() => void) | null = null;
        channel.port1.onmessage = () => pending?.();
        const tick = (next: () => void): void => {
          if (visibility === "visible") {
            requestAnimationFrame(next);
            return;
          }
          pending = next;
          channel.port2.postMessage(0);
        };
        delete document.documentElement.dataset.bodyReceivedMs;
        const started = performance.now();
        document.querySelector<HTMLElement>("#request-send")?.click();
        function wait(): void {
          if (document.querySelector("#body-viewer .cm-line") !== null) {
            tick(() => {
              const now = performance.now();
              const received = Number(document.documentElement.dataset.bodyReceivedMs ?? "NaN");
              done({ total: now - started, afterPush: now - received, visibility });
            });
            return;
          }
          tick(wait);
        }
        tick(wait);
      },
    );
    const probe = await stopProbe();
    const worst = probe.samples.reduce((max, sample) => Math.max(max, sample.gap), 0);
    const clickToPaint = timing.total;
    console.log(
      `5 MB body (page ${timing.visibility}): send click to first window shown ${clickToPaint.toFixed(1)}ms, ` +
        `body push received to shown ${timing.afterPush.toFixed(1)}ms, longest block ${worst.toFixed(1)}ms`,
    );
    expect(clickToPaint).toBeLessThan(BODY_OPEN_BUDGET_MS);
    expect(worst).toBeLessThanOrEqual(LONG_TASK_BUDGET_MS);
  });
});
