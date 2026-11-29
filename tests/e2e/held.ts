// Motion read without a clock. Every animation the app starts through `element.animate` while a
// `held` run is going is paused the moment it is made; the spec then puts it at chosen points of
// its timeline, reads what the page draws there, and finishes it. A machine under load delays when
// an animation starts and how far a timer gets, never what a paused animation draws at a given
// time - so nothing here sleeps, and nothing races a 150ms slide.
//
// `motion.rs` calls `animate` by name on the element (`Reflect.get`), so a wrapper on
// `Element.prototype` sees every one. The app's own follow-ups are timers (a banner unmounts one
// `BANNER_MS` after it leaves, ADR-056), so everything about one capture is read in the microtask
// that follows the `animate` call, before any timer of the app's can fire.
import { browser } from "@wdio/globals";

/** What a capture waits for before it fails: a bound on a stuck app, not a timing assumption. */
const CAPTURE_TIMEOUT_MS = 5_000;
/** `settle`: one frame after the end state, or this long when the page runs no frames. */
const FRAME_TIMEOUT_MS = 250;

export interface Box {
  left: number;
  top: number;
  width: number;
  height: number;
}

/** What the page draws for the captured element at one time of its animation. */
export interface Sample {
  at: number;
  opacity: string;
  transform: string;
  flexGrow: string;
  box: Box;
  /** The boxes of `measure`'s selectors at that time; null for one not on the page. */
  measured: Record<string, Box | null>;
}

export interface Captured {
  from: Record<string, string>;
  to: Record<string, string>;
  duration: number;
  easing: string;
  samples: Sample[];
  /** Whether each of `exists`' selectors matched when the animation was made. */
  exists: Record<string, boolean>;
}

export type Step =
  /** Clicks the first element `selector` names, from inside the page. */
  | { click: string }
  /**
   * Waits for the next animation made on an element matching `target` whose keyframes name
   * `property`, and samples it at each of `at` (ms into it). It is left paused at the last one.
   */
  | {
      capture: string;
      property: string;
      at?: number[];
      measure?: string[];
      exists?: string[];
    }
  /** Waits until `until` names an element (or, with `absent`, none), then one frame more. */
  | { settle: string; absent?: boolean }
  /** How many animations on `count` naming `property` were made so far in this run. */
  | { count: string; property: string };

export type Outcome = Captured | number | null;

/**
 * Runs `steps` in one page call with every new animation held, then finishes each still paused.
 * Returns one outcome per `capture` (null when none came) and per `count`, in order.
 */
export async function held(steps: Step[]): Promise<Outcome[]> {
  return browser.execute(
    async (plan: Step[], captureTimeout: number, frameTimeout: number) => {
      interface Entry {
        target: Element;
        animation: Animation;
        used: boolean;
        /** Animations made in one task share a batch: the panes of one slide move together. */
        batch: number;
      }
      interface Recorder {
        armed: boolean;
        log: Entry[];
        wake: (() => void)[];
        batch: number;
        inTask: boolean;
      }
      const page = window as unknown as { __e2eHeld?: Recorder };
      if (!page.__e2eHeld) {
        const recorder: Recorder = { armed: false, log: [], wake: [], batch: 0, inTask: false };
        const real = Element.prototype.animate;
        Element.prototype.animate = function (this: Element, ...args: Parameters<Element["animate"]>) {
          const animation = real.apply(this, args);
          if (recorder.armed) {
            animation.pause();
            if (!recorder.inTask) {
              recorder.batch += 1;
              recorder.inTask = true;
              queueMicrotask(() => {
                recorder.inTask = false;
              });
            }
            recorder.log.push({ target: this, animation, used: false, batch: recorder.batch });
            for (const wake of recorder.wake.splice(0)) wake();
          }
          return animation;
        };
        page.__e2eHeld = recorder;
      }
      const recorder = page.__e2eHeld;
      const BOOKKEEPING = ["offset", "easing", "composite", "computedOffset"];
      const frame = (keyframe: ComputedKeyframe | undefined): Record<string, string> =>
        Object.fromEntries(
          Object.entries(keyframe ?? {}).filter(([key]) => !BOOKKEEPING.includes(key)) as [string, string][],
        );
      const names = (entry: Entry, property: string): boolean =>
        ((entry.animation.effect as KeyframeEffect | null)?.getKeyframes() ?? []).some((each) => property in each);
      const box = (element: Element | null): Box | null => {
        if (!element) return null;
        const rect = element.getBoundingClientRect();
        return { left: rect.left, top: rect.top, width: rect.width, height: rect.height };
      };
      const nextTurn = (): Promise<void> =>
        new Promise((resolve) => {
          recorder.wake.push(resolve);
          setTimeout(resolve, 50);
        });
      const outcomes: (Captured | number | null)[] = [];
      recorder.log = [];
      recorder.armed = true;
      try {
        for (const step of plan) {
          if ("click" in step) {
            document.querySelector<HTMLElement>(step.click)?.click();
          } else if ("capture" in step) {
            const find = (): Entry | undefined =>
              recorder.log.find(
                (entry) => !entry.used && entry.target.matches(step.capture) && names(entry, step.property),
              );
            const deadline = performance.now() + captureTimeout;
            let entry = find();
            while (!entry && performance.now() < deadline) {
              await nextTurn();
              entry = find();
            }
            if (!entry) {
              outcomes.push(null);
              continue;
            }
            entry.used = true;
            const exists = Object.fromEntries(
              (step.exists ?? []).map((selector) => [selector, document.querySelector(selector) !== null]),
            );
            const effect = entry.animation.effect as KeyframeEffect;
            const keyframes = effect.getKeyframes();
            const timing = effect.getTiming();
            const samples: Sample[] = [];
            // The sidebar and the editor trade `flex-grow` in one slide: sampling one alone would
            // draw a frame the app never does.
            const together = recorder.log.filter(
              (each) => each.batch === entry.batch && each.animation.playState === "paused",
            );
            for (const at of step.at ?? []) {
              for (const each of together) each.animation.currentTime = at;
              const style = getComputedStyle(entry.target);
              samples.push({
                at,
                opacity: style.opacity,
                transform: style.transform,
                flexGrow: style.flexGrow,
                box: box(entry.target)!,
                measured: Object.fromEntries(
                  (step.measure ?? []).map((selector) => [selector, box(document.querySelector(selector))]),
                ),
              });
            }
            outcomes.push({
              from: frame(keyframes[0]),
              to: frame(keyframes.at(-1)),
              duration: Number(timing.duration),
              easing: String(timing.easing),
              samples,
              exists,
            });
          } else if ("settle" in step) {
            const deadline = performance.now() + captureTimeout;
            const done = (): boolean => (document.querySelector(step.settle) === null) === (step.absent === true);
            while (!done() && performance.now() < deadline) await nextTurn();
            await new Promise((resolve) => {
              requestAnimationFrame(resolve);
              setTimeout(resolve, frameTimeout);
            });
          } else {
            outcomes.push(
              recorder.log.filter((entry) => entry.target.matches(step.count) && names(entry, step.property)).length,
            );
          }
        }
      } finally {
        recorder.armed = false;
        // An animation the app cancelled (a slide turned back) stays idle: finishing it would revive it.
        for (const entry of recorder.log) if (entry.animation.playState === "paused") entry.animation.finish();
        recorder.log = [];
      }
      return outcomes;
    },
    steps,
    CAPTURE_TIMEOUT_MS,
    FRAME_TIMEOUT_MS,
  );
}

/** The one capture a single-capture run returned, failing with `what` when none came. */
export function only(outcomes: Outcome[], what: string): Captured {
  const captured = outcomes.find((outcome): outcome is Captured => typeof outcome === "object" && outcome !== null);
  if (!captured) throw new Error(`${what}: no animation was made`);
  return captured;
}

/** The horizontal centre of a box. */
export function centre(box: Box): number {
  return box.left + box.width / 2;
}
