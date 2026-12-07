import { cpSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createServer, type IncomingMessage, type Server, type ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { $, browser, expect } from "@wdio/globals";
import { closeAll, closeSettings, pick, waitForTree } from "../support.js";

// A response's field fed to the next request by the real engine. The spec copies the HTTP
// fixture's flow without Profile's token variable and its wire, and Login's script without the
// line that puts the token in the environment: Profile is then refused until a variable reads
// the token out of Login's response, which the spec makes with the path picker.
const HERE = dirname(fileURLToPath(import.meta.url));
const HTTP_FIXTURE = resolve(HERE, "..", "..", "fixtures", "http-ws", "postman");
const WORKSPACE = process.env.PREMAN_WORKSPACE ?? "";
const FIXTURE_ROW_COUNT = 7;
const FLOW_ID = "postman/flows/login-profile.flow";
const FLOW_FILE = join(WORKSPACE, FLOW_ID);
const LOGIN_FILE = join(WORKSPACE, "postman", "collections", "admin", "Login.request.yaml");
const ADMIN_URL = "http://127.0.0.1:9";
const TOKEN = "jwt-123";
const TOKEN_PATH = "body.data.token";
const TOKEN_ITEM = "v0tok001";
const TOKEN_WIRE = "c0nn0003";
const ENVIRONMENT_LINE = 'pm.environment.set("token", body.data.token);';
const PROFILE = "pr0f1le1";
const RUN_TIMEOUT_MS = 30_000;
const DRAG_STEP_MS = 60;
/** Steps up from the fit, close enough to read a card's rows. */
const ZOOM_STEPS = 3;
const ROOMY_WINDOW = { width: 1600, height: 1000 };
const SCREENSHOT_DIR = process.env.PREMAN_SCREENSHOT_DIR;

interface Point {
  x: number;
  y: number;
}

interface FlowFile {
  flow: {
    nodes: Record<string, { config: { requestVariables?: Record<string, string>[] } }>;
    connections: Record<string, { target: string; targetPort: string }>;
    scenarios: Record<string, { data: Record<string, { key: string; value: string }> }>;
  };
}

/** The authorization each profile call carried, in order. */
const seen: string[] = [];

function reply(response: ServerResponse, status: number, body: unknown, cookie = false): void {
  const text = JSON.stringify(body);
  response.writeHead(status, {
    "content-type": "application/json",
    "content-length": Buffer.byteLength(text),
    // Login's script checks the session cookie survives.
    ...(cookie ? { "set-cookie": "sid=session-abc; Path=/" } : {}),
  });
  response.end(text);
}

function route(request: IncomingMessage, response: ServerResponse): void {
  request.resume();
  request.on("end", () => {
    const url = new URL(request.url ?? "/", "http://localhost");
    if (url.pathname === "/login") {
      reply(response, 200, { reason_code: "SUCCESSFUL", data: { token: TOKEN } }, true);
    } else if (url.pathname === "/profile") {
      seen.push(request.headers.authorization ?? "");
      if (request.headers.authorization === `Bearer ${TOKEN}`) {
        reply(response, 200, { return_code: "OK", query: Object.fromEntries(url.searchParams) });
      } else {
        reply(response, 401, { return_code: "UNAUTHENTICATED" });
      }
    } else {
      reply(response, 404, { return_code: "NOT_FOUND" });
    }
  });
}

async function shoot(name: string): Promise<void> {
  if (!SCREENSHOT_DIR) return;
  mkdirSync(SCREENSHOT_DIR, { recursive: true });
  await browser.saveScreenshot(join(SCREENSHOT_DIR, `${name}.png`));
}

async function runAdmin(): Promise<string> {
  await $("#flow-run-options").click();
  await pick("#flow-scenario", "sc0admin");
  await $("#flow-run-options").click();
  await expect($("#flow-run-panel")).not.toBeExisting();
  const before = await stopSentence();
  await $("#flow-run").click();
  // The server answers at once, so the run may be over before Cancel could be seen.
  await browser.waitUntil(async () => (await stopSentence()) !== before && !(await $("#flow-cancel").isExisting()), {
    timeout: RUN_TIMEOUT_MS,
    timeoutMsg: `the run never ended; the drawer still said "${before}"`,
  });
  return stopSentence();
}

async function stopSentence(): Promise<string> {
  return (await $("#flow-stop").isExisting()) ? $("#flow-stop").getText() : "";
}

async function settled(): Promise<void> {
  await browser.waitUntil(
    () =>
      browser.execute(() => {
        const canvas = document.querySelector<HTMLElement>("#flow-canvas");
        return !!canvas && Math.abs(Number(canvas.dataset.width) - canvas.clientWidth) < 1;
      }),
    { timeoutMsg: "the canvas never caught up with its width" },
  );
}

async function point(selector: string, top?: number): Promise<Point> {
  await settled();
  return browser.execute(
    (target: string, down: number | null) => {
      const rect = document.querySelector(target)!.getBoundingClientRect();
      const y = down === null ? rect.top + rect.height / 2 : rect.top + down;
      return { x: Math.round(rect.left + rect.width / 2), y: Math.round(y) };
    },
    selector,
    top ?? null,
  );
}

async function drag(from: Point, to: Point): Promise<void> {
  await browser
    .action("pointer")
    .move(from)
    .down()
    .move({ x: from.x + 6, y: from.y + 6, duration: DRAG_STEP_MS })
    .move({ x: to.x, y: to.y, duration: DRAG_STEP_MS * 2 })
    .up()
    .perform();
}

function flowOnDisk(): FlowFile {
  return JSON.parse(readFileSync(FLOW_FILE, "utf8")) as FlowFile;
}

describe("a response's field fed to the next request", () => {
  let server: Server;
  let original = { width: 0, height: 0 };

  before(async () => {
    await closeSettings();
    await waitForTree(FIXTURE_ROW_COUNT);
    original = await browser.getWindowSize();
    await browser.setWindowSize(ROOMY_WINDOW.width, ROOMY_WINDOW.height);
    server = createServer(route);
    await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
    const origin = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
    const postman = join(WORKSPACE, "postman");
    cpSync(join(HTTP_FIXTURE, "collections", "admin"), join(postman, "collections", "admin"), { recursive: true });
    cpSync(
      join(HTTP_FIXTURE, "environments", "QC.environment.yaml"),
      join(postman, "environments", "QC.environment.yaml"),
    );
    const login = readFileSync(LOGIN_FILE, "utf8");
    if (!login.includes(ENVIRONMENT_LINE)) throw new Error("Login's script no longer sets the token");
    writeFileSync(LOGIN_FILE, login.replace(ENVIRONMENT_LINE, ""));

    const doc = JSON.parse(readFileSync(join(HTTP_FIXTURE, "flows", "login-profile.flow"), "utf8")) as FlowFile;
    const profile = doc.flow.nodes[PROFILE].config;
    profile.requestVariables = profile.requestVariables?.filter((entry) => entry.id !== TOKEN_ITEM);
    delete doc.flow.connections[TOKEN_WIRE];
    for (const scenario of Object.values(doc.flow.scenarios)) {
      for (const datum of Object.values(scenario.data)) {
        if (datum.value === ADMIN_URL) datum.value = origin;
      }
    }
    mkdirSync(join(postman, "flows"), { recursive: true });
    writeFileSync(FLOW_FILE, `${JSON.stringify(doc, null, "\t")}\n`);
    await $(`[data-flow="${FLOW_ID}"]`).waitForExist({ timeoutMsg: "the copied flow never reached the Flows section" });
  });

  after(async () => {
    await closeAll();
    await browser.setWindowSize(original.width, original.height);
    await new Promise<void>((done) => server.close(() => done()));
  });

  it("givenProfileWithoutItsToken_whenRun_thenTheServerRefusesIt", async () => {
    await $(`[data-flow="${FLOW_ID}"]`).click();
    await expect($(`[data-node="${PROFILE}"]`)).toBeExisting();
    await pick("#environment-select", "QC");
    expect(await runAdmin()).toMatch(/^Profile/);
    expect(seen.at(-1)).not.toBe(`Bearer ${TOKEN}`);
  });

  it("givenLoginsResponseDroppedOnProfile_whenItsTokenIsPicked_thenTheFileReadsItAndTheRunPasses", async () => {
    await drag(
      await point('[data-node="l0gin001"] [data-side=output][data-port="success"]'),
      await point(`[data-node="${PROFILE}"]`, 8),
    );
    await expect($("#flow-pick")).toBeDisplayed();
    await expect($("#flow-pick-title")).toHaveText("Select from Login");
    // Profile's auth reads {{token}} and the environment leaves it empty: the picker offers it.
    await expect($('#flow-pick [data-suggest="token"]')).toBeExisting();
    await $(`#flow-pick [data-pick-row="${TOKEN_PATH}"]`).click();
    await expect($("#flow-pick-path")).toHaveValue(TOKEN_PATH);
    await expect($("#flow-pick-name")).toHaveValue("token");
    await shoot("live-pick-popover");
    await $("#flow-pick-confirm").click();
    await expect($("#flow-pick")).not.toBeExisting();

    await browser.waitUntil(
      () => {
        const doc = flowOnDisk();
        const entry = doc.flow.nodes[PROFILE].config.requestVariables?.find((item) => item.value === TOKEN_PATH);
        return (
          !!entry &&
          entry.kind === "reference" &&
          entry.key === "token" &&
          Object.values(doc.flow.connections).some(
            (wire) => wire.target === PROFILE && wire.targetPort === `requestVariables|${entry.id}`,
          )
        );
      },
      { timeoutMsg: "the flow file never held the new variable and its wire" },
    );

    expect(await runAdmin()).toMatch(/^Completed/);
    expect(seen.at(-1)).toBe(`Bearer ${TOKEN}`);
    await shoot("live-picked-run");

    // Closer: Profile's variables, the one that reads the token among them.
    await $("#flow-drawer-close").click();
    for (let step = 0; step < ZOOM_STEPS; step += 1) await $('button[aria-label="Zoom in"]').click();
    await $("#flow-rail-outline").click();
    await $(`[data-outline="${PROFILE}"]`).click();
    await $("#flow-rail-outline").click();
    await settled();
    await shoot("live-card-variables");
  });

  it("givenTheRunThatReadTheToken_whenProfilesInputTabOpens_thenItShowsTheTokenNotTheWholeResponse", async () => {
    const token = `#flow-io-panel [data-io-port="token"]`;
    const text = (selector: string) =>
      browser.execute((target: string) => document.querySelector(target)?.textContent ?? "", selector);
    const reads = await browser.execute(
      (node: string) =>
        [...document.querySelectorAll(`[data-node="${node}"] [data-read]`)].map((read) => read.textContent ?? ""),
      PROFILE,
    );
    expect(reads).toContain(`"${TOKEN}"`);
    const press = await point(`[data-node="${PROFILE}"]`, 8);
    await browser.action("pointer").move(press).down().up().perform();
    await expect($("#flow-io-panel")).toBeExisting();
    await $("#flow-io-input").click();
    await browser.waitUntil(async () => (await text(`${token} [data-io-value]`)) === `"${TOKEN}"`, {
      timeoutMsg: "the input tab never showed the token the variable read",
    });
    expect(await text(`${token} [data-io-from]`)).toBe(`from Login · ${TOKEN_PATH}`);
    expect(await text(`${token} [data-io-value]`)).not.toContain("reason_code");
    await shoot("live-input-tab");
  });
});
