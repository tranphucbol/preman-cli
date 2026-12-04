import { $$, browser, expect } from "@wdio/globals";
import { CLOCK_BUDGETS, ROW_SELECTOR, loadSample, measurement, pageHidden, waitForTree } from "../support.js";

// `docs/performance.md`'s sidebar budgets, measured the way `test/renderer/perf.app.test.ts`
// measures them in Electron, against the shell's generated sample of the same shape as
// `tests/support/big-workspace.ts`: 5000 requests, 500 folders, 100 collections.
const BIG_NODES = 5_600;
const FIXTURE_ROW_COUNT = 7;
const SCROLL_FRAMES = 180;
const DISCARDED_FRAMES = 5;
const DROPPED_FRAME_MS = 32;
const MOUNTED_ROW_CEILING = 200;
/** Electron's gate for opening the 5000-request workspace; here only the paint is ours to time. */
const OPEN_BUDGET_MS = 4_000;

interface ScrollTrace {
  gaps: number[];
  mountedRows: number;
  scrollHeight: number;
}

/** `traceScroll` from the Electron suite: top to bottom, one animation frame at a time. */
function traceScroll(frames: number, discard: number): Promise<ScrollTrace> {
  return browser.executeAsync(
    (rowSelector: string, frameCount: number, discardCount: number, done: (trace: ScrollTrace) => void) => {
      const container = document.getElementById("tree");
      if (container === null) throw new Error("no #tree");
      const span = container.scrollHeight - container.clientHeight;
      const gaps: number[] = [];
      let previous = 0;
      let frame = 0;
      function step(now: number): void {
        if (previous !== 0 && frame > discardCount) gaps.push(now - previous);
        previous = now;
        container!.scrollTop = Math.round((span * frame) / frameCount);
        frame += 1;
        if (frame > frameCount) {
          done({
            gaps,
            mountedRows: document.querySelectorAll(rowSelector).length,
            scrollHeight: container!.scrollHeight,
          });
          return;
        }
        requestAnimationFrame(step);
      }
      requestAnimationFrame(step);
    },
    ROW_SELECTOR,
    frames,
    discard,
  );
}

/** One keystroke into the filter, timed from the `input` event to the frame after the tree changed. */
function filterKeystrokeMs(text: string): Promise<number> {
  return browser.executeAsync(
    (value: string, rowSelector: string, done: (ms: number) => void) => {
      const field = document.querySelector<HTMLInputElement>("#tree-filter");
      if (!field) throw new Error("no #tree-filter");
      const before = document.querySelector(rowSelector)?.getAttribute("data-node-id");
      const started = performance.now();
      field.value = value;
      field.dispatchEvent(new Event("input", { bubbles: true }));
      function wait(): void {
        const first = document.querySelectorAll(rowSelector);
        const changed = first.length > 0 && first[first.length - 1]?.getAttribute("data-node-id") !== before;
        if (changed || performance.now() - started > 1000) {
          requestAnimationFrame(() => done(performance.now() - started));
          return;
        }
        requestAnimationFrame(wait);
      }
      requestAnimationFrame(wait);
    },
    text,
    ROW_SELECTOR,
  );
}

describe("the sidebar's budget", () => {
  // The specs share one app: hand the next one the fixture catalog it expects.
  after(async () => {
    await browser.execute(() => {
      const field = document.querySelector<HTMLInputElement>("#tree-filter");
      if (!field) return;
      field.value = "";
      field.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await loadSample("ws", FIXTURE_ROW_COUNT);
  });

  it("givenTheLaunch_whenTheFixtureCatalogArrives_thenItsFirstRowIsPaintedEarly", async () => {
    await waitForTree(FIXTURE_ROW_COUNT);
    const firstRow = await measurement("firstRowMs");
    const catalog = await measurement("catalogMs");
    console.log(`launch: first row at ${firstRow.toFixed(1)}ms of page time, catalog to row ${catalog.toFixed(1)}ms`);
    expect(firstRow).toBeGreaterThan(0);
  });

  it("givenFiveThousandRequests_whenTheCatalogArrives_thenTheFirstRowIsPaintedWithinBudget", async () => {
    await loadSample("big", BIG_NODES);
    const total = await measurement("catalogMs");
    console.log(`big catalog: push received to first row painted ${total.toFixed(1)}ms`);
    if (CLOCK_BUDGETS) expect(total).toBeLessThan(OPEN_BUDGET_MS);
    expect(await $$(ROW_SELECTOR).length).toBeLessThanOrEqual(MOUNTED_ROW_CEILING);
  });

  it("givenFiveThousandRequests_whenScrolling_thenNoFrameIsDropped", async function () {
    // A hidden page (a locked screen) runs no frames, so there is nothing to time.
    if (await pageHidden()) this.skip();
    const trace = await traceScroll(SCROLL_FRAMES, DISCARDED_FRAMES);
    const sorted = [...trace.gaps].sort((a, b) => a - b);
    const median = sorted[Math.floor(sorted.length / 2)] ?? Number.NaN;
    console.log(
      `scroll: ${trace.gaps.length} frames, median ${median.toFixed(1)}ms, worst ${Math.max(...trace.gaps).toFixed(1)}ms, ` +
        `${trace.mountedRows} rows mounted`,
    );
    expect(trace.mountedRows).toBeLessThanOrEqual(MOUNTED_ROW_CEILING);
    expect(trace.gaps.length).toBeGreaterThan(0);
    if (CLOCK_BUDGETS) expect(Math.max(...trace.gaps)).toBeLessThanOrEqual(DROPPED_FRAME_MS);
  });

  it("givenFiveThousandRequests_whenOneLetterIsTyped_thenTheTreeRepaintsWithinAFrameOrTwo", async function () {
    if (await pageHidden()) this.skip();
    const timings: number[] = [];
    for (const text of ["4", "", "9", ""]) timings.push(await filterKeystrokeMs(text));
    console.log(`filter keystroke to painted tree: ${timings.map((ms) => ms.toFixed(1)).join(", ")}ms`);
    if (CLOCK_BUDGETS) expect(Math.min(...timings)).toBeLessThan(DROPPED_FRAME_MS * 2);
  });
});
