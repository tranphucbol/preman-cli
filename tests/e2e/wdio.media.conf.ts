// The README's GIFs from the Tauri app (`media/`), against Electron's scene workspace: a copy of
// tests/fixtures/http-ws named `admin-api`, its QC environment pointed at a server in this process.
// Gated twice, like Electron's: PREMAN_TAURI_APP=1, and PREMAN_README_MEDIA because a run rewrites
// the tracked GIFs under `apps/desktop/media/`. `cargo xtask media` sets both. Every scene is
// painted in one theme, catppuccin-dark unless PREMAN_MEDIA_THEME names another (record 119).
import { cpSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { createServer, type IncomingMessage, type ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { ORIGIN_ENV } from "./media/origin.js";
import { CANVAS_ENV, mediaTheme, seedTheme } from "./media/theme.js";
import { configFor } from "./wdio.conf.js";
import { WORKSPACE_ENV } from "./wdio.live.conf.js";

const HERE = dirname(fileURLToPath(import.meta.url));
const FIXTURE = resolve(HERE, "..", "..", "tests", "fixtures", "http-ws");
/** The app titles a workspace after its folder, so this is the name a GIF shows. */
const WORKSPACE_NAME = "admin-api";
const ENVIRONMENT_FILE = join("postman", "environments", "QC.environment.yaml");
const EMPTY_ORIGIN = "key: http_url\n    value: ''";
const FLOW_FILE = join("postman", "flows", "login-profile.flow");
/** The flow's admin scenario comes first; its http_url points nowhere until the scene's server. */
const ADMIN_ORIGIN = '"value": "http://127.0.0.1:9"';
const PARENT_PREFIX = "preman-media-ws-";
const LOCALHOST = "127.0.0.1";
// What test/helpers.ts `startHttpServer` answers on the three routes the scenes send to.
const TOKEN = "jwt-123";
const COOKIE = "sid=session-abc; Path=/; HttpOnly";

if (!process.env.PREMAN_README_MEDIA) {
  console.log("Tauri README media skipped: set PREMAN_README_MEDIA=1 (cargo xtask media does).");
  process.exit(0);
}

// The polling scene's order: pending until its fourth status call, then paid, and pending again
// after, so a second recording polls the same way.
const ORDERS_PREFIX = "/orders/";
const POLLS_UNTIL_PAID = 4;
const polls = new Map<string, number>();

function poll(path: string): { order: string; status: string } {
  const order = path.slice(ORDERS_PREFIX.length).split("/")[0] ?? "";
  const count = (polls.get(order) ?? 0) + 1;
  polls.set(order, count % POLLS_UNTIL_PAID);
  return { order, status: count >= POLLS_UNTIL_PAID ? "paid" : "pending" };
}

function reply(res: ServerResponse, status: number, payload: unknown, headers: Record<string, string> = {}): void {
  res.writeHead(status, { "content-type": "application/json", ...headers });
  res.end(JSON.stringify(payload));
}

function route(req: IncomingMessage, res: ServerResponse, body: string): void {
  const url = new URL(req.url ?? "/", `http://${LOCALHOST}`);
  const cookie = req.headers.cookie ?? "";
  const query = Object.fromEntries(url.searchParams);
  if (url.pathname === "/login") {
    reply(res, 200, { reason_code: "SUCCESSFUL", data: { token: TOKEN } }, { "set-cookie": COOKIE });
  } else if (url.pathname === "/profile") {
    if (req.headers.authorization === `Bearer ${TOKEN}`) reply(res, 200, { return_code: "OK", query, cookie, body });
    else reply(res, 401, { return_code: "UNAUTHENTICATED", message: "bad token" });
  } else if (url.pathname === "/echo") {
    reply(res, 200, { method: req.method, query, body, cookie });
  } else if (url.pathname.startsWith(ORDERS_PREFIX)) {
    reply(res, 200, poll(url.pathname));
  } else {
    reply(res, 404, { return_code: "NOT_FOUND", message: `no route for ${url.pathname}` });
  }
}

let origin: Promise<string> | undefined;

/** Started on the first worker's launch, in the launcher, and left to die with it. */
function server(): Promise<string> {
  origin ??= new Promise((done) => {
    const http = createServer((req, res) => {
      const chunks: Buffer[] = [];
      req.on("data", (chunk: Buffer) => chunks.push(chunk));
      req.on("end", () => route(req, res, Buffer.concat(chunks).toString("utf8")));
    });
    http.listen(0, LOCALHOST, () => {
      http.unref();
      done(`http://${LOCALHOST}:${(http.address() as AddressInfo).port}`);
    });
  });
  return origin;
}

function workspace(at: string): string {
  const root = join(mkdtempSync(join(tmpdir(), PARENT_PREFIX)), WORKSPACE_NAME);
  cpSync(FIXTURE, root, { recursive: true });
  const file = join(root, ENVIRONMENT_FILE);
  const source = readFileSync(file, "utf8");
  if (!source.includes(EMPTY_ORIGIN)) throw new Error(`${ENVIRONMENT_FILE} no longer has an empty http_url.`);
  writeFileSync(file, source.replace(EMPTY_ORIGIN, `key: http_url\n    value: '${at}'`));
  const flow = join(root, FLOW_FILE);
  const text = readFileSync(flow, "utf8");
  if (!text.includes(ADMIN_ORIGIN)) throw new Error(`${FLOW_FILE} no longer has the admin scenario's dead origin.`);
  writeFileSync(flow, text.replace(ADMIN_ORIGIN, `"value": "${at}"`));
  return root;
}

// Read once, so a misspelt `--theme` fails before any app starts.
const theme = mediaTheme();

export const config = configFor(
  ["./media/**/*.e2e.ts"],
  async () => {
    const at = await server();
    return { [WORKSPACE_ENV]: workspace(at), [ORIGIN_ENV]: at, [CANVAS_ENV]: theme.canvas };
  },
  (profile) => seedTheme(profile, theme),
);
