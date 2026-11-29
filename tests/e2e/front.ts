// The app's window in front of the spec driving it. WebKit hides a page whose window is covered by
// another app's, and a hidden page advances no animation and runs no `requestAnimationFrame`
// (ADR-053): a motion spec reading one then fails on timing, saying nothing about why.
import { APP_PID_ENV, bringToFront, screenLocked } from "./launch.js";

const VISIBLE_TIMEOUT_MS = 3_000;
const VISIBLE_POLL_MS = 50;
/** Set to 1 to run the motion specs on a hidden page instead of failing them. */
export const HIDDEN_OK_ENV = "PREMAN_E2E_HIDDEN_OK";

function appPid(pid: number | undefined): number | undefined {
  return pid ?? (Number(process.env[APP_PID_ENV]) || undefined);
}

function visible(session: WebdriverIO.Browser): Promise<boolean> {
  return session.execute(() => document.visibilityState === "visible");
}

/**
 * Brings the app with process id `pid` (by default the worker's own) to the front and waits a
 * little for its page to say it is visible. Returns whether it is; never fails, as only a spec
 * that measures motion needs it.
 */
export async function toFront(session: WebdriverIO.Browser, pid?: number): Promise<boolean> {
  const why = bringToFront(appPid(pid));
  if (why !== null) console.warn(`could not bring the app to the front: ${why}`);
  const deadline = Date.now() + VISIBLE_TIMEOUT_MS;
  while (!(await visible(session))) {
    if (Date.now() > deadline) return false;
    await new Promise((resolve) => setTimeout(resolve, VISIBLE_POLL_MS));
  }
  return true;
}

/**
 * For a spec that reads motion: brings the window to the front again and fails, saying so, when
 * the page stays hidden. Another app's window may have come over it since the spec file began.
 */
export async function requireVisible(session: WebdriverIO.Browser, pid?: number): Promise<void> {
  if (await toFront(session, pid)) return;
  // The motion specs hold each animation and set its time (held.ts), so a hidden page reads the
  // same frames (ADR-064). A hidden page is therefore a warning; HIDDEN_OK_ENV=0 makes it a failure.
  if (process.env[HIDDEN_OK_ENV] !== "0") {
    console.warn(`the test window is hidden; the motion specs read held frames (${HIDDEN_OK_ENV}=0 fails instead)`);
    return;
  }
  if (screenLocked()) {
    throw new Error(
      "the test window is hidden because the screen is locked (document.hidden is true), so no " +
        "animation runs: unlock the screen and keep the preman e2e window uncovered while the motion specs run",
    );
  }
  throw new Error(
    "the test window is covered by another app (document.hidden is true), so no animation runs: " +
      "keep the preman e2e window uncovered while the motion specs run" +
      (process.platform === "darwin"
        ? "; if it never comes forward, give the terminal Automation access to System Events"
        : ""),
  );
}
