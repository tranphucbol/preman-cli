import { pause, pressVisibly, scene } from "./record.js";
import { openFromPalette, ready, waitForOk, waitForTab } from "./steps.js";

describe("the README's media", () => {
  it("palette", async () => {
    await scene("palette", {
      setup: ready,
      async run() {
        await openFromPalette("login");
        await waitForTab("Login");
        await pause();
        await pressVisibly("Mod+Enter");
        await waitForOk();
        await pause();
        // Login's script stored the token Profile's bearer auth reads, so this one is a 200 too.
        await openFromPalette("prof");
        await waitForTab("Profile");
        await pause();
        await pressVisibly("Mod+Enter");
        await waitForOk();
        await pause();
      },
    });
  });
});
