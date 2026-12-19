// The README's scenes recorded from the Tauri app: Electron's `test/app/media/`, driven through the
// embedded WebDriver instead of Playwright. Each scene file writes `apps/desktop/media/<name>.gif`.
//
// Frames are WebDriver screenshots, which the plugin takes as a WKWebView snapshot: the web contents
// at their own pixel size, no title bar and no screen-recording permission, the same picture
// Electron's DevTools screencast gives. A snapshot arrives only when asked for, so the recorder asks
// in a loop and each frame lasts until the next one, as `concatList` already assumes.
//
// A snapshot loop gets one or two frames a second, too few to show a transition. On a Linux display
// (the headless box, `cargo xtask evidence`, record 132) the recorder grabs the app's window off the
// X server with ffmpeg at 30 frames a second instead, so a pull request sees the motion itself.
import { spawn, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { $, browser, expect } from "@wdio/globals";
import { Key } from "webdriverio";

import { APP_PID_ENV, bringToFront } from "../launch.js";
import { MOD } from "../support.js";
import {
  BADGE_MS,
  END_PAUSE_MS,
  KEY_DELAY_MS,
  KEY_GLYPHS,
  OVERLAY_SCRIPT,
  POINTER_MOVE_MS,
  STEP_PAUSE_MS,
} from "./pace.js";
import { CANVAS_ENV } from "./theme.js";
import { concatList, type Frame } from "./timeline.js";

const HERE = dirname(fileURLToPath(import.meta.url));
export const MEDIA_DIRECTORY = resolve(HERE, "..", "..", "..", "apps", "desktop", "media");
// Electron's caps (`test/app/media/scenes.ts`, `recorder.ts`), so both READMEs cost the same.
const GIF_MAX_BYTES = 2 * 1024 * 1024;
const MAX_GIF_SECONDS = 25;
const MAX_FRAME_SECONDS = 2.5;
const GIF_WIDTH_PX = 1100;
const GIF_FPS = 12;
const GIF_FILTER =
  `fps=${GIF_FPS},scale=${GIF_WIDTH_PX}:-1:flags=lanczos,` +
  "split[frames][copy];[copy]palettegen=stats_mode=diff[palette];" +
  "[frames][palette]paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle";
/** When set, each scene is also written there as an MP4 a pull request can play; never committed. */
const VIDEO_DIRECTORY_ENV = "PREMAN_MEDIA_VIDEO_DIR";
/** When set, the GIF goes there instead of `MEDIA_DIRECTORY`, so a recording made as evidence for a
 * pull request never touches the README's tracked GIFs. */
const GIF_DIRECTORY_ENV = "PREMAN_MEDIA_GIF_DIR";
const VIDEO_FILTER = "fps=30,scale='min(1600,iw)':-2:flags=lanczos,format=yuv420p";
const VIDEO_CODEC = ["-c:v", "libx264", "-preset", "slow", "-crf", "18", "-movflags", "+faststart"];
const GRAB_FPS = 30;
const GRAB_FILE = "window.mkv";
// Near lossless and cheap to encode, so the grab keeps up with the display; the MP4 and the GIF are
// encoded from it after the scene.
const GRAB_CODEC = ["-c:v", "libx264", "-preset", "ultrafast", "-crf", "8", "-pix_fmt", "yuv444p"];
/** ffmpeg prints `frame=` once it has grabbed; the scene starts only then. */
const GRAB_STARTED = /frame=\s*[1-9]/;
const GRAB_START_TIMEOUT_MS = 15_000;
const GRAB_STOP_TIMEOUT_MS = 30_000;
const CANVAS_PROPERTY = "--color-canvas";
const FFMPEG = "ffmpeg";
const CONCAT_FILE = "frames.ffconcat";
const FRAMES_PREFIX = "preman-tauri-frames-";
const FRAME_DIGITS = 5;
const MS_PER_SECOND = 1000;
const CENTRE = 2;
const DRAG_STEPS = 8;
const DRAG_STEP_MS = 60;
/** WebDriver's spelling of each chord key the badge names. */
const CHORD_KEYS: Record<string, string> = { Mod: MOD, Enter: Key.Enter, Shift: Key.Shift };
/** The badge names the key the platform presses: `Ctrl` on Linux, where the evidence box runs. */
const GLYPHS: Record<string, string> = process.platform === "darwin" ? KEY_GLYPHS : { ...KEY_GLYPHS, Mod: "Ctrl" };

export const pause = (ms = STEP_PAUSE_MS): Promise<void> => browser.pause(ms);

export async function typeSlowly(text: string): Promise<void> {
  for (const character of text) {
    await browser.keys(character);
    await browser.pause(KEY_DELAY_MS);
  }
}

/** Moves the drawn pointer to a point in the page, without waiting for it to get there. */
function point(x: number, y: number): Promise<void> {
  return browser.execute(
    (left: number, top: number) => {
      const pointer = document.getElementById("readme-pointer");
      if (pointer) pointer.style.transform = `translate(${left}px, ${top}px)`;
    },
    x,
    y,
  );
}

/** Moves the drawn pointer onto `selector`, then clicks it there. */
export async function clickVisibly(selector: string): Promise<void> {
  const element = $(selector);
  await element.waitForDisplayed();
  const at = await element.getLocation();
  const size = await element.getSize();
  await point(Math.round(at.x + size.width / CENTRE), Math.round(at.y + size.height / CENTRE));
  await browser.pause(POINTER_MOVE_MS);
  await element.click();
}

/** Moves the drawn pointer onto `selector` and rests the real one there, so its tooltip opens. */
export async function hoverVisibly(selector: string): Promise<void> {
  const element = $(selector);
  await element.waitForDisplayed();
  const at = await element.getLocation();
  const size = await element.getSize();
  await point(Math.round(at.x + size.width / CENTRE), Math.round(at.y + size.height / CENTRE));
  await browser.pause(POINTER_MOVE_MS);
  await element.moveTo();
}

/** Moves the drawn pointer to a point, then presses and releases there. */
export async function clickAtVisibly(x: number, y: number): Promise<void> {
  await point(x, y);
  await browser.pause(POINTER_MOVE_MS);
  await browser.action("pointer").move({ x, y }).down().up().perform();
}

/** Presses at `from`, carries the press to `to` and lets go; the drawn pointer follows the moves. */
export async function dragVisibly(from: { x: number; y: number }, to: { x: number; y: number }): Promise<void> {
  await point(from.x, from.y);
  await browser.pause(POINTER_MOVE_MS);
  await browser.execute(() => {
    const pointer = document.getElementById("readme-pointer");
    if (!pointer) return;
    const follow = (event: PointerEvent): void => {
      pointer.style.transform = `translate(${event.clientX}px, ${event.clientY}px)`;
    };
    pointer.dataset.transition = pointer.style.transition;
    pointer.style.transition = "none";
    document.addEventListener("pointermove", follow, true);
    (window as unknown as { __readmeFollow?: typeof follow }).__readmeFollow = follow;
  });
  const steps = { x: (to.x - from.x) / DRAG_STEPS, y: (to.y - from.y) / DRAG_STEPS };
  let action = browser.action("pointer").move(from).down();
  for (let step = 1; step <= DRAG_STEPS; step += 1) {
    const x = Math.round(from.x + steps.x * step);
    const y = Math.round(from.y + steps.y * step);
    action = action.move({ x, y, duration: DRAG_STEP_MS });
  }
  await action.up().perform();
  await browser.execute(() => {
    const pointer = document.getElementById("readme-pointer");
    const holder = window as unknown as { __readmeFollow?: (event: PointerEvent) => void };
    if (holder.__readmeFollow) document.removeEventListener("pointermove", holder.__readmeFollow, true);
    if (pointer) pointer.style.transition = pointer.dataset.transition ?? "";
  });
}

/** `Mod+Enter` shows `⌘ ↵` for a moment, then presses it. */
export async function pressVisibly(chord: string): Promise<void> {
  const parts = chord.split("+");
  const label = parts.map((key) => GLYPHS[key] ?? key.toUpperCase()).join(" ");
  await browser.execute(
    (text: string, ms: number) => {
      const badge = document.getElementById("readme-badge");
      if (!badge) return;
      badge.textContent = text;
      badge.style.opacity = "1";
      const holder = window as unknown as { __readmeBadge?: number };
      clearTimeout(holder.__readmeBadge);
      holder.__readmeBadge = window.setTimeout(() => {
        badge.style.opacity = "0";
      }, ms);
    },
    label,
    BADGE_MS,
  );
  const keys = parts.map((key) => CHORD_KEYS[key] ?? key.toLowerCase());
  await browser.keys(keys.length === 1 ? (keys[0] ?? "") : keys);
}

interface Moment {
  label: string;
  /** Wall-clock seconds; written out as seconds into the recording. */
  at: number;
  /** The element's box in CSS pixels, and the page's width then, when a selector was given. */
  box?: { x: number; y: number; w: number; h: number };
  viewport?: number;
}

let recording = false;
let moments: Moment[] = [];

const wallClock = (): number => Date.now() / MS_PER_SECOND;

/**
 * Notes when something happens in the scene, and where `selector` is then, into
 * `<scene>.moments.json` beside the MP4: an evidence video times its captions and highlights from
 * it instead of guessing.
 */
export async function moment(label: string, selector?: string): Promise<void> {
  if (!recording) throw new Error("moment() runs inside a scene's run()");
  const at = wallClock();
  if (!selector) {
    moments.push({ label, at });
    return;
  }
  const { box, viewport } = await browser.execute((query: string) => {
    const rect = document.querySelector(query)?.getBoundingClientRect();
    return {
      box: rect && { x: rect.x, y: rect.y, w: rect.width, h: rect.height },
      viewport: window.innerWidth,
    };
  }, selector);
  if (!box) throw new Error(`moment("${label}"): nothing matches ${selector}`);
  moments.push({ label, at, box, viewport });
}

/** `origin` is the wall-clock second of the recording's first frame. */
function writeMoments(name: string, origin: number): void {
  const videos = process.env[VIDEO_DIRECTORY_ENV];
  const timed = moments.map((moment) => ({ ...moment, at: Math.max(0, moment.at - origin) }));
  if (videos && timed.length > 0)
    writeFileSync(join(videos, `${name}.moments.json`), `${JSON.stringify(timed, null, 2)}\n`);
  recording = false;
  moments = [];
}

interface Recording {
  stop(name: string): Promise<{ path: string; bytes: number; seconds: number; origin: number }>;
}

/** Where the scene's GIF goes, and its MP4 when one is asked for; `input` is ffmpeg's input. */
function write(directory: string, input: string[], name: string): string {
  const gifs = process.env[GIF_DIRECTORY_ENV] ?? MEDIA_DIRECTORY;
  mkdirSync(gifs, { recursive: true });
  const path = join(gifs, `${name}.gif`);
  encode(directory, [...input, "-filter_complex", GIF_FILTER, "-loop", "0", path]);
  const videos = process.env[VIDEO_DIRECTORY_ENV];
  if (videos) {
    mkdirSync(videos, { recursive: true });
    encode(directory, [...input, "-vf", VIDEO_FILTER, ...VIDEO_CODEC, join(videos, `${name}.mp4`)]);
  }
  return path;
}

function startRecording(): Promise<Recording> {
  const display = process.env.DISPLAY;
  const pid = Number(process.env[APP_PID_ENV]) || undefined;
  if (process.platform === "linux" && display !== undefined && pid !== undefined) return startGrab(display, pid);
  return startSnapshots();
}

/**
 * The app's window on the display, in screen pixels and even-sized for x264. It is the active one:
 * `bringToFront` just activated it, and `search --pid` also finds GTK's screen-sized helper windows.
 */
function appWindow(pid: number): { x: number; y: number; width: number; height: number } {
  const active = xdotool(["getactivewindow"]).trim();
  const owner = Number(xdotool(["getwindowpid", active]).trim());
  if (owner !== pid)
    throw new Error(`the active window on ${process.env.DISPLAY} is not the app's (${owner} != ${pid})`);
  const shell = Object.fromEntries(
    xdotool(["getwindowgeometry", "--shell", active])
      .split("\n")
      .map((line) => line.split("="))
      .filter((pair) => pair.length === 2)
      .map(([key, value]) => [key, Number(value)]),
  );
  const width = shell.WIDTH ?? 0;
  const height = shell.HEIGHT ?? 0;
  if (width === 0 || height === 0) throw new Error(`the app's window on ${process.env.DISPLAY} has no size`);
  return { x: shell.X ?? 0, y: shell.Y ?? 0, width: width - (width % 2), height: height - (height % 2) };
}

function xdotool(args: string[]): string {
  const result = spawnSync("xdotool", args, { encoding: "utf8" });
  if (result.error || result.status !== 0)
    throw new Error(`xdotool ${args.join(" ")}: ${result.stderr || result.error}`);
  return result.stdout;
}

/** Grabs the app's window off the X display until stopped; grabbing has begun when this returns. */
async function startGrab(display: string, pid: number): Promise<Recording> {
  bringToFront(pid);
  const area = appWindow(pid);
  const directory = mkdtempSync(join(tmpdir(), FRAMES_PREFIX));
  const grab = spawn(
    FFMPEG,
    [
      "-y",
      "-hide_banner",
      "-loglevel",
      "error",
      "-stats",
      "-f",
      "x11grab",
      "-framerate",
      String(GRAB_FPS),
      "-draw_mouse",
      "0",
      "-video_size",
      `${area.width}x${area.height}`,
      "-i",
      `${display}+${area.x},${area.y}`,
      // x11grab stamps each frame with the wall clock; keeping the stamps times the moments exactly.
      "-copyts",
      ...GRAB_CODEC,
      GRAB_FILE,
    ],
    { cwd: directory, stdio: ["pipe", "ignore", "pipe"] },
  );
  let log = "";
  const exited = new Promise<number | null>((done) => grab.once("close", done));
  await new Promise<void>((started, failed) => {
    const timer = setTimeout(
      () => failed(new Error(`ffmpeg did not start grabbing ${display}: ${log}`)),
      GRAB_START_TIMEOUT_MS,
    );
    grab.once("error", (error) => {
      clearTimeout(timer);
      failed(new Error(`ffmpeg did not run (${error.message})`));
    });
    grab.stderr.on("data", (chunk: Buffer) => {
      log = (log + chunk.toString("utf8")).slice(-2000);
      if (GRAB_STARTED.test(log)) {
        clearTimeout(timer);
        started();
      }
    });
    void exited.then(() => {
      clearTimeout(timer);
      failed(new Error(`ffmpeg stopped before grabbing ${display}: ${log}`));
    });
  });
  recording = true;
  console.log(`grabbing ${area.width}x${area.height} at ${GRAB_FPS} fps from ${display}`);
  return {
    async stop(name) {
      try {
        // `q` lets ffmpeg finish the file; a signal would leave it without an index.
        grab.stdin.end("q");
        const timer = setTimeout(() => grab.kill("SIGKILL"), GRAB_STOP_TIMEOUT_MS);
        const code = await exited;
        clearTimeout(timer);
        if (code !== 0) throw new Error(`ffmpeg grab exited ${code}: ${log}`);
        const file = join(directory, GRAB_FILE);
        const path = write(directory, ["-i", GRAB_FILE], name);
        return {
          path,
          bytes: statSync(path).size,
          seconds: duration(file),
          origin: probeNumber(file, "format=start_time"),
        };
      } finally {
        rmSync(directory, { recursive: true, force: true });
      }
    },
  };
}

function probeNumber(file: string, entry: string): number {
  const result = spawnSync("ffprobe", ["-v", "error", "-show_entries", entry, "-of", "csv=p=0", file], {
    encoding: "utf8",
  });
  return Number(result.stdout.trim()) || 0;
}

const duration = (file: string): number =>
  probeNumber(file, "format=duration") - probeNumber(file, "format=start_time");

/** Snapshots the page until stopped; the first frame is taken before this returns. */
async function startSnapshots(): Promise<Recording> {
  const directory = mkdtempSync(join(tmpdir(), FRAMES_PREFIX));
  const frames: Frame[] = [];
  const started = performance.now();
  const origin = wallClock();
  recording = true;
  const seconds = (): number => (performance.now() - started) / MS_PER_SECOND;
  let stopped = false;
  const shoot = async (): Promise<void> => {
    const at = seconds();
    const png = await browser.takeScreenshot();
    const file = `frame-${String(frames.length).padStart(FRAME_DIGITS, "0")}.png`;
    writeFileSync(join(directory, file), Buffer.from(png, "base64"));
    // A snapshot shows the page somewhere between asking and answering; the middle is closest.
    frames.push({ file, timestamp: (at + seconds()) / CENTRE });
  };
  await shoot();
  const loop = (async () => {
    while (!stopped) await shoot();
  })();
  return {
    async stop(name) {
      try {
        stopped = true;
        await loop;
        await shoot();
        const list = concatList(frames, seconds(), MAX_FRAME_SECONDS);
        writeFileSync(join(directory, CONCAT_FILE), list.script);
        const path = write(directory, ["-f", "concat", "-safe", "0", "-i", CONCAT_FILE], name);
        return { path, bytes: statSync(path).size, seconds: list.seconds, origin };
      } finally {
        rmSync(directory, { recursive: true, force: true });
      }
    },
  };
}

function encode(directory: string, args: string[]): void {
  const result = spawnSync(FFMPEG, ["-y", "-v", "error", ...args], {
    cwd: directory,
    encoding: "utf8",
  });
  if (result.error) throw new Error(`ffmpeg did not run (${result.error.message}); install it (brew install ffmpeg).`);
  if (result.status !== 0) throw new Error(`ffmpeg failed: ${result.stderr}`);
}

export interface Scene {
  /** Unrecorded: whatever the first frame should already show. */
  setup?(): Promise<void>;
  /** Recorded. */
  run(): Promise<void>;
}

/** Waits until the page paints the canvas of the theme the media config seeded. */
async function expectTheme(): Promise<void> {
  const canvas = process.env[CANVAS_ENV];
  if (!canvas) throw new Error(`${CANVAS_ENV} is not set; wdio.media.conf.ts sets it.`);
  await browser.waitUntil(
    async () =>
      (await browser.execute(
        (property: string) => document.documentElement.style.getPropertyValue(property).trim(),
        CANVAS_PROPERTY,
      )) === canvas,
    { timeoutMsg: `${CANVAS_PROPERTY} never became ${canvas}: the seeded theme did not apply.` },
  );
}

/** Records one scene into `<name>.gif` and checks it stays as small as Electron's. */
export async function scene(name: string, definition: Scene): Promise<void> {
  await expectTheme();
  await browser.execute(OVERLAY_SCRIPT);
  await definition.setup?.();
  await pause();
  const recording = await startRecording();
  await definition.run();
  await pause(END_PAUSE_MS);
  const media = await recording.stop(name);
  writeMoments(name, media.origin);
  console.log(`${media.path}: ${media.bytes} bytes, ${media.seconds.toFixed(1)} s`);
  // The size cap is the README's; evidence for a pull request is never committed.
  if (!process.env[GIF_DIRECTORY_ENV]) expect(media.bytes).toBeLessThanOrEqual(GIF_MAX_BYTES);
  expect(media.seconds).toBeLessThanOrEqual(MAX_GIF_SECONDS);
}
