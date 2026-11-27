import { $, $$, browser, expect } from "@wdio/globals";

export const ROW_SELECTOR = "[role=treeitem]";
export const TAB_SELECTOR = "[role=tab]";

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
    async () =>
      (await browser.execute(() => document.documentElement.dataset.catalogNodes ?? "")) === `${nodes}.0`,
    { timeoutMsg: `the ${name} sample never painted` },
  );
}

/** A `data-*` measurement the page wrote on the root element. */
export async function measurement(name: string): Promise<number> {
  return Number(await browser.execute((key: string) => document.documentElement.dataset[key] ?? "NaN", name));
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
 * The specs share one app, and `shell.e2e.ts` leaves Settings open over the editor and its tabs:
 * back to the editor before a spec that needs it.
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
