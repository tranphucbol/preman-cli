import { $, browser, expect } from "@wdio/globals";
import { Key } from "webdriverio";

import { ORIGIN_ENV } from "./origin.js";
import { clickVisibly, pause, pressVisibly, scene, typeSlowly } from "./record.js";
import { ready, waitForOk } from "./steps.js";

const ORIGIN = process.env[ORIGIN_ENV] ?? "";

describe("the README's media", () => {
  it("import", async () => {
    await scene("import", {
      setup: ready,
      async run() {
        await pressVisibly("Mod+K");
        await expect($("#palette-input")).toBeFocused();
        await typeSlowly("import");
        await pause(400);
        await expect($("#palette-rows [data-index='0']")).toHaveText(expect.stringContaining("Import from cURL"));
        await pressVisibly("Enter");
        await $("#import-text .cm-content").waitForDisplayed();
        // The box starts with the clipboard's command when it holds one; the scene types its own.
        await browser.keys([Key.Command, "a"]);
        await browser.keys(Key.Backspace);
        await pause(400);
        await typeSlowly(`curl ${ORIGIN}/echo -H 'x-trace: readme' -d 'hello=world'`);
        // The box plans when it is left, as Electron's does on blur.
        await browser.execute(() => (document.activeElement as HTMLElement | null)?.blur());
        await expect($("#import-submit")).toBeEnabled();
        await pause();
        await clickVisibly("#import-submit");
        // The import opens what it wrote, so once the pane is gone the new request is the active tab.
        await expect($("#import-pane")).not.toExist();
        await pause();
        await pressVisibly("Mod+Enter");
        await waitForOk();
        await pause();
      },
    });
  });
});
