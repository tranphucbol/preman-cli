import { $, $$, browser, expect } from "@wdio/globals";
import { Key } from "webdriverio";

/** The shortcut modifier: Command on macOS, Control elsewhere, as the menus and the page read it. */
export const MOD = process.platform === "darwin" ? Key.Command : Key.Ctrl;

/**
 * Whether the clock budgets are asserted: `PREMAN_SKIP_PERF=1` turns them off, as it does the
 * cargo ones (ADR-030), where the hardware is not what `docs/performance.md` was measured on.
 */
export const CLOCK_BUDGETS = process.env.PREMAN_SKIP_PERF !== "1";

/**
 * Whether the suite runs as root, as it does in the headless box (record 098). Root writes through
 * any file mode, so a spec that makes the file system refuse a write cannot run there.
 */
export const AS_ROOT = process.getuid?.() === 0;

export const ROW_SELECTOR = "[role=treeitem]";
export const TAB_SELECTOR = "#tab-strip [role=tab]";

/** Calls a shell command from the page, as the page's own bridge would; `null` when it fails. */
export async function invoke<T>(command: string, args: Record<string, unknown> = {}): Promise<T | null> {
  const value: unknown = await browser.executeAsync(
    (name: string, payload: Record<string, unknown>, done: (value: unknown) => void) => {
      const internals = (
        window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string, a: unknown) => Promise<unknown> } }
      ).__TAURI_INTERNALS__;
      internals.invoke(name, payload).then(done, () => done(null));
    },
    command,
    args,
  );
  return value as T | null;
}

/** The intents the page handed the shell since launch, oldest first. */
export async function intents(): Promise<Record<string, unknown>[]> {
  return (await invoke<Record<string, unknown>[]>("e2e_intents")) ?? [];
}

/** Swaps the shell's catalog for a named sample and waits for its first row to be painted. */
export async function loadSample(name: string, nodes: number): Promise<void> {
  await browser.execute(() => {
    delete document.documentElement.dataset.catalogNodes;
  });
  await invoke("e2e_load_sample", { name });
  await browser.waitUntil(
    async () => (await browser.execute(() => document.documentElement.dataset.catalogNodes ?? "")) === `${nodes}.0`,
    { timeoutMsg: `the ${name} sample never painted` },
  );
}

/** A `data-*` measurement the page wrote on the root element. */
export async function measurement(name: string): Promise<number> {
  // The page writes it a frame after the row it times is mounted, so a wait for rows can win.
  await browser
    .waitUntil(() => browser.execute((key: string) => key in document.documentElement.dataset, name))
    .catch(() => undefined);
  return Number(await browser.execute((key: string) => document.documentElement.dataset[key] ?? "NaN", name));
}

/** Whether the page is hidden (a locked screen, an occluded window): it then runs no frames. */
export async function pageHidden(): Promise<boolean> {
  return browser.execute(() => document.visibilityState === "hidden");
}

/** The names of the painted tree rows, top to bottom. */
export function rowNames(): Promise<string[]> {
  return browser.execute((selector: string) => {
    const rows = [...document.querySelectorAll<HTMLElement>(selector)];
    const offset = (row: HTMLElement): number => new DOMMatrixReadOnly(getComputedStyle(row).transform).m42;
    return rows.sort((a, b) => offset(a) - offset(b)).map((row) => row.children[1]?.textContent ?? "");
  }, ROW_SELECTOR);
}

/** The titles of the open tabs, left to right, and which one is active. */
export async function tabState(): Promise<{ titles: string[]; active: string | null }> {
  return browser.execute((selector: string) => {
    const tabs = [...document.querySelectorAll<HTMLElement>(selector)];
    const title = (tab: HTMLElement): string => tab.getAttribute("title") ?? "";
    const active = tabs.find((tab) => tab.getAttribute("aria-selected") === "true");
    return { titles: tabs.map(title), active: active ? title(active) : null };
  }, TAB_SELECTOR);
}

export function row(name: string): ChainablePromiseElement {
  return $(`${ROW_SELECTOR}[data-node-id$="/${name}"], ${ROW_SELECTOR}[data-node-id$="/${name}.request.yaml"]`);
}

type ChainablePromiseElement = ReturnType<typeof $>;

/**
 * Back to the editor from Settings, which covers it and its tabs. Each spec file starts with its own
 * app (`launch.ts`), so this only matters after a spec opened Settings itself.
 */
export async function closeSettings(): Promise<void> {
  const close = $("#close-settings");
  if (await close.isExisting()) await close.click();
}

/** The tree as a fresh launch shows it: everything unfolded, nothing filtered or selected. */
export async function waitForTree(count: number): Promise<void> {
  await browser.waitUntil(async () => (await $$(ROW_SELECTOR).length) === count, {
    timeoutMsg: `the tree never showed ${count} rows`,
  });
  await expect($("#tree")).toBeDisplayed();
}

/**
 * Picks `value` in the select whose trigger `selector` names, as a reader does: opens its list,
 * then clicks the option. Waits for the option first: a select whose choices arrive with the
 * catalog would otherwise be picked from before they did.
 */
export async function pick(selector: string, value: string): Promise<void> {
  await expect($(selector)).toBeDisplayed();
  const list = `${selector}-list`;
  if (!(await $(list).isExisting())) await $(selector).click();
  await expect($(list)).toBeDisplayed();
  await browser.waitUntil(
    () =>
      browser.execute(
        (target: string, next: string) =>
          [...document.querySelectorAll<HTMLElement>(`${target} [role=option]`)].some(
            (option) => option.dataset.value === next,
          ),
        list,
        value,
      ),
    { timeoutMsg: `${selector} never offered ${value}` },
  );
  await browser.execute(
    (target: string, next: string) => {
      const option = [...document.querySelectorAll<HTMLElement>(`${target} [role=option]`)].find(
        (each) => each.dataset.value === next,
      );
      if (!option) throw new Error(`no ${next} in ${target}`);
      option.click();
    },
    list,
    value,
  );
  await expect($(list)).not.toBeExisting();
}

/** Closes every open tab, discarding whatever an unsaved one holds. */
export async function closeAll(): Promise<void> {
  while ((await $$(TAB_SELECTOR).length) > 0) {
    await $(`${TAB_SELECTOR} button`).click();
    if (await $("#close-confirm").isExisting()) await $("#close-discard").click();
  }
}

const SETTLE_PAUSE_MS = 100;
/** `atRest`: two frames after the animations end, or this long when the page runs no frames. */
const FRAME_TIMEOUT_MS = 250;

/**
 * Brings every animation on the page to its end and waits for that end to be painted, so a
 * screenshot shows the page at rest. A popover's fade-in and a button's change of colour are CSS
 * transitions, which record 078's hold does not catch; a shot taken the moment an assertion passes
 * catches them midway, half transparent or between two colours.
 */
export async function atRest(): Promise<void> {
  await browser.waitUntil(
    () =>
      browser.execute(() => {
        // An endless animation (a spinner) has no end, and is not what a shot is about.
        const finite = document
          .getAnimations()
          .filter((animation) => animation.effect?.getComputedTiming().iterations !== Infinity);
        for (const animation of finite) animation.finish();
        return finite.every((animation) => animation.playState === "finished");
      }),
    { timeoutMsg: "the page never came to rest" },
  );
  await browser.executeAsync((timeout: number, done: () => void) => {
    const timer = setTimeout(done, timeout);
    // The second frame's callback runs after the first frame, the one drawing the end, is painted.
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        clearTimeout(timer);
        done();
      }),
    );
  }, FRAME_TIMEOUT_MS);
}

/** Where a row rests once the tree has stopped moving: a removed row slides its neighbours up. */
export async function settled(name: string): Promise<{ x: number; y: number }> {
  let last = await row(name).getLocation();
  await browser.waitUntil(async () => {
    await browser.pause(SETTLE_PAUSE_MS);
    const next = await row(name).getLocation();
    const still = next.x === last.x && next.y === last.y;
    last = next;
    return still;
  });
  return last;
}

/**
 * Opens each named request from the sidebar, waiting for its tab to become the active one. The row
 * is clicked where it rests: right after a move or a delete the tree is still sliding, and a click
 * then lands on the row passing under the pointer.
 */
export async function open(...names: string[]): Promise<void> {
  for (const name of names) {
    await settled(name);
    await row(name).click();
    await expect($(`${TAB_SELECTOR}[aria-selected=true][title="${name}"]`)).toBeDisplayed();
  }
}

/**
 * The embedded WebDriver's right click never raises `contextmenu` in WKWebView, so the spec raises
 * it where the click would have landed, the way `pick` picks an <option>.
 */
export async function rightClick(name: string): Promise<void> {
  const target = row(name);
  const at = await target.getLocation();
  const size = await target.getSize();
  await browser.execute(
    (id: string | null, x: number, y: number) => {
      const element = document.querySelector(`[data-node-id="${id}"]`);
      if (!element) throw new Error(`no row ${id}`);
      element.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: x, clientY: y }));
    },
    await target.getAttribute("data-node-id"),
    Math.round(at.x + size.width / 3),
    Math.round(at.y + size.height / 2),
  );
}

/** Waits for the item, because a submenu mounts a moment after its row is picked. */
export async function pickItem(label: string): Promise<void> {
  let found: WebdriverIO.Element | undefined;
  await browser.waitUntil(
    async () => {
      for (const item of await $$("[role=menuitem]")) {
        if ((await item.getText()) === label) {
          found = item;
          return true;
        }
      }
      return false;
    },
    { timeoutMsg: `no menu item ${label}` },
  );
  if (!found) throw new Error(`no menu item ${label}`);
  await found.click();
}

/**
 * The classes under `selector` that no rule in the page's stylesheets names: a utility Tailwind
 * never generated because no `@source` it scanned says it. CodeMirror's own classes are skipped;
 * it styles them from JavaScript.
 */
export function unstyledClasses(selector: string): Promise<string[]> {
  return browser.execute((query: string) => {
    const selectors: string[] = [];
    const collect = (rules: CSSRuleList): void => {
      for (const rule of rules) {
        if (rule instanceof CSSStyleRule) selectors.push(rule.selectorText);
        if ("cssRules" in rule) collect((rule as CSSGroupingRule).cssRules);
      }
    };
    for (const sheet of document.styleSheets) collect(sheet.cssRules);
    const root = document.querySelector(query);
    if (!root) throw new Error(`nothing matches ${query}`);
    const classes = new Set<string>();
    for (const element of [root, ...root.querySelectorAll("*")]) {
      for (const name of element.classList) if (!name.startsWith("cm-") && !name.startsWith("ͼ")) classes.add(name);
    }
    return [...classes].filter((name) => !selectors.some((text) => text.includes(`.${CSS.escape(name)}`))).sort();
  }, selector);
}
