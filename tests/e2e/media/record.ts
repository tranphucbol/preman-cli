// The README's scenes recorded from the Tauri app: Electron's `test/app/media/`, driven through the
// embedded WebDriver instead of Playwright. Each scene file writes `apps/desktop/media/<name>.gif`.
//
// Frames are WebDriver screenshots, which the plugin takes as a WKWebView snapshot: the web contents
// at their own pixel size, no title bar and no screen-recording permission, the same picture
// Electron's DevTools screencast gives. A snapshot arrives only when asked for, so the recorder asks
// in a loop and each frame lasts until the next one, as `concatList` already assumes.
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { $, browser, expect } from "@wdio/globals";
import { Key } from "webdriverio";

import {
  BADGE_MS,
  END_PAUSE_MS,
  KEY_DELAY_MS,
  KEY_GLYPHS,
  OVERLAY_SCRIPT,
  POINTER_MOVE_MS,
  STEP_PAUSE_MS,
} from "../../../test/app/media/pace.js";
import { concatList, type Frame } from "../../../test/app/media/timeline.js";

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
const FFMPEG = "ffmpeg";
const CONCAT_FILE = "frames.ffconcat";
const FRAMES_PREFIX = "preman-tauri-frames-";
const FRAME_DIGITS = 5;
const MS_PER_SECOND = 1000;
const CENTRE = 2;
/** WebDriver's spelling of each chord key the badge names. */
const CHORD_KEYS: Record<string, string> = { Mod: Key.Command, Enter: Key.Enter, Shift: Key.Shift };

export const pause = (ms = STEP_PAUSE_MS): Promise<void> => browser.pause(ms);

export async function typeSlowly(text: string): Promise<void> {
  for (const character of text) {
    await browser.keys(character);
    await browser.pause(KEY_DELAY_MS);
  }
}

/** Moves the drawn pointer onto `selector`, then clicks it there. */
export async function clickVisibly(selector: string): Promise<void> {
  const element = $(selector);
  await element.waitForDisplayed();
  const at = await element.getLocation();
  const size = await element.getSize();
  const x = Math.round(at.x + size.width / CENTRE);
  const y = Math.round(at.y + size.height / CENTRE);
  await browser.execute(
    (left: number, top: number) => {
      const pointer = document.getElementById("readme-pointer");
      if (pointer) pointer.style.transform = `translate(${left}px, ${top}px)`;
    },
    x,
    y,
  );
  await browser.pause(POINTER_MOVE_MS);
  await element.click();
}

/** `Mod+Enter` shows `⌘ ↵` for a moment, then presses it. */
export async function pressVisibly(chord: string): Promise<void> {
  const parts = chord.split("+");
  const label = parts.map((key) => KEY_GLYPHS[key] ?? key.toUpperCase()).join(" ");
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

interface Recording {
  stop(name: string): Promise<{ path: string; bytes: number; seconds: number }>;
}

/** Snapshots the page until stopped; the first frame is taken before this returns. */
async function startRecording(): Promise<Recording> {
  const directory = mkdtempSync(join(tmpdir(), FRAMES_PREFIX));
  const frames: Frame[] = [];
  const started = performance.now();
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
        mkdirSync(MEDIA_DIRECTORY, { recursive: true });
        const path = join(MEDIA_DIRECTORY, `${name}.gif`);
        encode(directory, path);
        return { path, bytes: statSync(path).size, seconds: list.seconds };
      } finally {
        rmSync(directory, { recursive: true, force: true });
      }
    },
  };
}

function encode(directory: string, path: string): void {
  const args = ["-y", "-v", "error", "-f", "concat", "-safe", "0", "-i", CONCAT_FILE];
  const result = spawnSync(FFMPEG, [...args, "-filter_complex", GIF_FILTER, "-loop", "0", path], {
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

/** Records one scene into `<name>.gif` and checks it stays as small as Electron's. */
export async function scene(name: string, definition: Scene): Promise<void> {
  await browser.execute(OVERLAY_SCRIPT);
  await definition.setup?.();
  await pause();
  const recording = await startRecording();
  await definition.run();
  await pause(END_PAUSE_MS);
  const media = await recording.stop(name);
  console.log(`${media.path}: ${media.bytes} bytes, ${media.seconds.toFixed(1)} s`);
  expect(media.bytes).toBeLessThanOrEqual(GIF_MAX_BYTES);
  expect(media.seconds).toBeLessThanOrEqual(MAX_GIF_SECONDS);
}
