#!/usr/bin/env node
// Turns a slide manifest into the evidence video for a UI change: each slide is an HTML page that
// headless Chrome photographs (a screenshot the app produced, its highlights, a subtitle strip), a
// recorded clip plays in the slide area above its strip, and ffmpeg fades one slide into the next.
// Writes evidence.mp4, evidence.gif, one check frame per slide and holds.txt, which holds each
// slide's measured hold: the frames of the file that match the slide, not the plan.
//
//   node evidence_video.mjs <manifest.json>
//
// Manifest (paths relative to the manifest):
//   { "out": "out",
//     "slides": [
//       { "image": "before.png", "subtitle": "The tab strip cut long names at eight characters" },
//       { "image": "after.png", "subtitle": "Long names now keep their extension visible",
//         "highlight": [{ "x": 120, "y": 40, "w": 260, "h": 44, "label": "full name" }] },
//       { "clip": "rename.mp4", "subtitle": "Renaming a request updates its tab at once" },
//       { "text": "The dark theme's tab colour was not captured", "subtitle": "..." } ] }
// Highlight boxes are in the image's own pixels, or in CSS pixels when the slide gives "viewport":
// the page's width in CSS pixels (window.innerWidth) when the screenshot was taken, so a rect from
// getBoundingClientRect() goes in as it is. An optional "hold" (seconds) raises a slide's hold; it
// never drops below what the slide's words need.
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, extname, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const WIDTH = 1600;
const HEIGHT = 1000;
const STRIP = 104;
const AREA = HEIGHT - STRIP;
const PADDING = 28;
const FPS = 30;
const BACKGROUND = "#0f1115";
const STRIP_BACKGROUND = "#07080a";
const SUBTITLE_COLOUR = "#eceff4";
const ACCENT = "#f5a524";
const ACCENT_TEXT = "#14161a";
const SUBTITLE_PX = 36;
const LABEL_PX = 28;
const TEXT_SLIDE_PX = 46;
const BOX_BORDER_PX = 5;
const LABEL_GAP_PX = 10;
const LABEL_ROOM_PX = 56;
const MAX_SUBTITLE_WORDS = 14;
const WARN_SLIDES = 6;
const MAX_SLIDES = 10;

const TRANSITION = 0.5;
const HIGHLIGHT_DELAY = 0.4;
const HIGHLIGHT_FADE = 0.35;
const WORDS_PER_SECOND = 3;
const MIN_HOLD = 2;
const HOLD_MARGIN = 0.5;
const CLIP_TAIL = 1;

const GIF_WIDTH = 960;
const GIF_FPS = 12;
const GIF_MAX_BYTES = 10 * 1024 * 1024;
const CHECK_WIDTH = 720;
// A frame matches its slide while it is within this many dB of the best match: x264 settles over the
// first frames after a fade (about 3 dB), while a fade's second frame already falls 6 dB or more.
const MATCH_DB = 3;
const INFINITE_PSNR = 99;

const CHROME_CANDIDATES = [
  process.env.CHROME,
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/Applications/Chromium.app/Contents/MacOS/Chromium",
  "/usr/bin/google-chrome",
  "/usr/bin/chromium",
  "/usr/bin/chromium-browser",
];
const IMAGE_TYPES = { ".png": "image/png", ".jpg": "image/jpeg", ".jpeg": "image/jpeg", ".webp": "image/webp" };

function fail(message) {
  console.error(`evidence_video: ${message}`);
  process.exit(1);
}

function run(program, args, what) {
  const result = spawnSync(program, args, { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
  if (result.error) fail(`${what}: ${program} did not run (${result.error.message})`);
  if (result.status !== 0) fail(`${what}: ${program} exited ${result.status}\n${result.stderr.slice(-4000)}`);
  return result;
}

function chrome() {
  const found = CHROME_CANDIDATES.find((path) => path && existsSync(path));
  if (!found) fail("no Chrome or Chromium found; set CHROME to its binary");
  return found;
}

function probe(path) {
  const { stdout } = run(
    "ffprobe",
    [
      "-v",
      "error",
      "-select_streams",
      "v:0",
      "-show_entries",
      "stream=width,height:format=duration",
      "-of",
      "json",
      path,
    ],
    `probe ${path}`,
  );
  const info = JSON.parse(stdout);
  const stream = info.streams?.[0];
  if (!stream) fail(`${path} has no video or image stream`);
  return { width: stream.width, height: stream.height, duration: Number(info.format?.duration ?? 0) };
}

const escape = (text) =>
  String(text).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);

const words = (text) => (text ? String(text).trim().split(/\s+/).filter(Boolean) : []);

function dataUrl(path) {
  const type = IMAGE_TYPES[extname(path).toLowerCase()];
  if (!type) fail(`${path}: an image slide takes PNG, JPEG or WebP`);
  return `data:${type};base64,${readFileSync(path).toString("base64")}`;
}

/** Where an image of `size` sits, contained, in the slide area. */
function fit(size) {
  const scale = Math.min((WIDTH - 2 * PADDING) / size.width, (AREA - 2 * PADDING) / size.height);
  const width = size.width * scale;
  const height = size.height * scale;
  return { scale, left: (WIDTH - width) / 2, top: (AREA - height) / 2, width, height };
}

function boxes(highlights, place) {
  return highlights
    .map(({ x, y, w, h, label }) => {
      const left = place.left + x * place.scale;
      const top = place.top + y * place.scale;
      const width = w * place.scale;
      const height = h * place.scale;
      const above = top - LABEL_ROOM_PX > 0;
      const tag = label
        ? `<div class="label" style="left:${left}px;${
            above ? `bottom:${AREA - top + LABEL_GAP_PX}px` : `top:${top + height + LABEL_GAP_PX}px`
          }">${escape(label)}</div>`
        : "";
      return `<div class="box" style="left:${left - BOX_BORDER_PX}px;top:${top - BOX_BORDER_PX}px;width:${width}px;height:${height}px"></div>${tag}`;
    })
    .join("");
}

function page(body, subtitle) {
  return `<!doctype html><html><head><meta charset="utf-8"><style>
html,body{margin:0;width:${WIDTH}px;height:${HEIGHT}px;overflow:hidden;background:${BACKGROUND};
  font-family:-apple-system,BlinkMacSystemFont,"Segoe UI","Inter",Roboto,sans-serif}
.area{position:absolute;left:0;top:0;width:${WIDTH}px;height:${AREA}px;overflow:hidden}
.area img{position:absolute;border-radius:6px;box-shadow:0 6px 28px rgba(0,0,0,.45)}
.box{position:absolute;border:${BOX_BORDER_PX}px solid ${ACCENT};border-radius:10px;
  box-shadow:0 0 0 9999px rgba(0,0,0,.28)}
.label{position:absolute;background:${ACCENT};color:${ACCENT_TEXT};font-size:${LABEL_PX}px;
  font-weight:650;padding:4px 14px;border-radius:8px;white-space:nowrap}
.text{position:absolute;inset:0;display:flex;align-items:center;justify-content:center;
  color:${SUBTITLE_COLOUR};font-size:${TEXT_SLIDE_PX}px;line-height:1.35;text-align:center;padding:0 14%}
.strip{position:absolute;left:0;top:${AREA}px;width:${WIDTH}px;height:${STRIP}px;background:${STRIP_BACKGROUND};
  display:flex;align-items:center;justify-content:center;color:${SUBTITLE_COLOUR};
  font-size:${SUBTITLE_PX}px;font-weight:500;letter-spacing:.01em}
</style></head><body>${body ? `<div class="area">${body}</div>` : ""}<div class="strip">${escape(subtitle ?? "")}</div></body></html>`;
}

function shoot(browser, html, png) {
  const file = png.replace(/\.png$/, ".html");
  writeFileSync(file, html);
  run(
    browser,
    [
      "--headless=new",
      "--disable-gpu",
      "--hide-scrollbars",
      "--force-device-scale-factor=1",
      `--window-size=${WIDTH},${HEIGHT}`,
      `--screenshot=${png}`,
      pathToFileURL(file).href,
    ],
    `render ${png}`,
  );
  const size = probe(png);
  if (size.width !== WIDTH || size.height !== HEIGHT)
    fail(`${png} came out ${size.width}x${size.height}, not ${WIDTH}x${HEIGHT}`);
}

const ENCODE = ["-c:v", "libx264", "-preset", "medium", "-crf", "18", "-pix_fmt", "yuv420p", "-r", String(FPS)];
const NORMALISE = `fps=${FPS},format=yuv420p,setsar=1,settb=AVTB`;

function load(manifestPath) {
  const base = dirname(resolve(manifestPath));
  if (!existsSync(manifestPath)) fail(`${manifestPath} does not exist`);
  const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
  const slides = manifest.slides ?? [];
  if (slides.length === 0) fail("the manifest has no slides");
  if (slides.length > MAX_SLIDES) fail(`${slides.length} slides; keep it to ${WARN_SLIDES} or fewer`);
  if (slides.length > WARN_SLIDES) console.warn(`warning: ${slides.length} slides; drop the ones that change nothing`);
  slides.forEach((slide, index) => {
    const kinds = ["image", "clip", "text"].filter((kind) => slide[kind]);
    if (kinds.length !== 1) fail(`slide ${index + 1} needs exactly one of image, clip or text`);
    if (!slide.subtitle) fail(`slide ${index + 1} has no subtitle`);
    if (words(slide.subtitle).length > MAX_SUBTITLE_WORDS)
      fail(`slide ${index + 1}'s subtitle is over ${MAX_SUBTITLE_WORDS} words; say one thing`);
    if (slide.highlight && !slide.image) fail(`slide ${index + 1}: only an image slide takes highlights`);
    for (const key of ["image", "clip"]) if (slide[key]) slide[key] = resolve(base, slide[key]);
    for (const key of ["image", "clip"])
      if (slide[key] && !existsSync(slide[key])) fail(`${slide[key]} does not exist`);
  });
  return { slides, out: resolve(base, manifest.out ?? "evidence-out") };
}

/** Words the slide puts in front of the viewer that the previous slide did not: its subtitle, its
 * text, and any highlight label that is new. Words inside a screenshot do not count. */
function addedWords(slide, previous) {
  const before = new Set((previous?.highlight ?? []).map((h) => h.label).filter(Boolean));
  const labels = (slide.highlight ?? []).map((h) => h.label).filter((label) => label && !before.has(label));
  return [slide.subtitle, slide.text, ...labels].reduce((sum, text) => sum + words(text).length, 0);
}

function main() {
  const manifestPath = process.argv[2];
  if (!manifestPath) fail("usage: node evidence_video.mjs <manifest.json>");
  const { slides, out } = load(manifestPath);
  const work = join(out, "work");
  rmSync(work, { recursive: true, force: true });
  mkdirSync(work, { recursive: true });
  const browser = chrome();
  const last = slides.length - 1;

  // Plan each slide's segment; a segment overlaps its neighbours by one transition.
  const plan = slides.map((slide, index) => {
    const into = index > 0 ? TRANSITION : 0;
    const outOf = index < last ? TRANSITION : 0;
    const needed = addedWords(slide, slides[index - 1]) / WORDS_PER_SECOND;
    const name = `slide-${String(index + 1).padStart(2, "0")}`;
    if (slide.clip) {
      const clip = probe(slide.clip);
      const tail = Math.max(CLIP_TAIL, needed - clip.duration, (slide.hold ?? 0) - clip.duration);
      return { slide, name, into, outOf, needed, hold: clip.duration + tail, clip, tail, lead: into };
    }
    const hold = Math.max(MIN_HOLD, needed + HOLD_MARGIN, slide.hold ?? 0);
    const marked = Boolean(slide.highlight?.length);
    const lead = marked ? into + HIGHLIGHT_DELAY + HIGHLIGHT_FADE : into;
    return { slide, name, into, outOf, needed, hold, marked, lead };
  });

  for (const step of plan) {
    const { slide, name } = step;
    const segment = join(work, `${name}.mp4`);
    const full = join(work, `${name}.png`);
    if (slide.clip) {
      // The strip alone is the slide's still: the clip's own frames change under it.
      shoot(browser, page("", slide.subtitle), full);
      const duration = step.into + step.hold + step.outOf;
      const area =
        `[0:v]scale=${WIDTH - 2 * PADDING}:${AREA - 2 * PADDING}:force_original_aspect_ratio=decrease,` +
        `pad=${WIDTH}:${AREA}:(ow-iw)/2:(oh-ih)/2:color=${BACKGROUND},${NORMALISE},` +
        `tpad=start_mode=clone:start_duration=${step.into}:stop_mode=clone:stop_duration=${step.tail + step.outOf}[clip];` +
        `[1:v]crop=${WIDTH}:${STRIP}:0:${AREA},${NORMALISE}[strip];[clip][strip]vstack,trim=duration=${duration}[v]`;
      run(
        "ffmpeg",
        [
          "-y",
          "-v",
          "error",
          "-i",
          slide.clip,
          "-loop",
          "1",
          "-t",
          String(duration),
          "-i",
          full,
          "-filter_complex",
          area,
          "-map",
          "[v]",
          "-an",
          ...ENCODE,
          segment,
        ],
        `segment ${name}`,
      );
      step.duration = duration;
      continue;
    }
    let body;
    let plain;
    if (slide.image) {
      const size = probe(slide.image);
      const place = fit(size);
      const img = `<img src="${dataUrl(slide.image)}" style="left:${place.left}px;top:${place.top}px;width:${place.width}px;height:${place.height}px">`;
      plain = img;
      const unit = slide.viewport ? size.width / slide.viewport : 1;
      body = img + boxes(slide.highlight ?? [], { ...place, scale: place.scale * unit });
    } else {
      plain = body = `<div class="text">${escape(slide.text)}</div>`;
    }
    shoot(browser, page(body, slide.subtitle), full);
    const duration = step.lead + step.hold + step.outOf;
    if (step.marked) {
      // The highlight arrives after the slide does, so the eye goes where it lands.
      const bare = join(work, `${name}-bare.png`);
      shoot(browser, page(plain, slide.subtitle), bare);
      const before = step.into + HIGHLIGHT_DELAY + HIGHLIGHT_FADE;
      run(
        "ffmpeg",
        [
          "-y",
          "-v",
          "error",
          "-loop",
          "1",
          "-t",
          String(before),
          "-i",
          bare,
          "-loop",
          "1",
          "-t",
          String(duration - step.into - HIGHLIGHT_DELAY),
          "-i",
          full,
          "-filter_complex",
          `[0:v]${NORMALISE}[a];[1:v]${NORMALISE}[b];[a][b]xfade=transition=fade:duration=${HIGHLIGHT_FADE}:offset=${step.into + HIGHLIGHT_DELAY}[v]`,
          "-map",
          "[v]",
          ...ENCODE,
          segment,
        ],
        `segment ${name}`,
      );
    } else {
      run(
        "ffmpeg",
        ["-y", "-v", "error", "-loop", "1", "-t", String(duration), "-i", full, "-vf", NORMALISE, ...ENCODE, segment],
        `segment ${name}`,
      );
    }
    step.duration = duration;
  }

  // Chain the segments; segment i starts where the previous ones end, less one transition each.
  let start = 0;
  for (const [index, step] of plan.entries()) {
    step.start = start;
    step.from = start + step.lead;
    step.to = start + step.duration - step.outOf;
    start += step.duration - (index < last ? TRANSITION : 0);
  }
  const video = join(out, "evidence.mp4");
  const inputs = plan.flatMap((step) => ["-i", join(work, `${step.name}.mp4`)]);
  let graph = "";
  let label = "[0:v]";
  plan.slice(1).forEach((step, index) => {
    const next = `[x${index + 1}]`;
    graph += `${label}[${index + 1}:v]xfade=transition=fade:duration=${TRANSITION}:offset=${step.start.toFixed(3)}${next};`;
    label = next;
  });
  const mapping = plan.length > 1 ? ["-filter_complex", graph.slice(0, -1), "-map", label] : [];
  run("ffmpeg", ["-y", "-v", "error", ...inputs, ...mapping, ...ENCODE, "-movflags", "+faststart", video], "join");

  const gif = join(out, "evidence.gif");
  run(
    "ffmpeg",
    [
      "-y",
      "-v",
      "error",
      "-i",
      video,
      "-filter_complex",
      `fps=${GIF_FPS},scale=${GIF_WIDTH}:-1:flags=lanczos,split[f][c];[c]palettegen=stats_mode=diff[p];[f][p]paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle`,
      "-loop",
      "0",
      gif,
    ],
    "gif",
  );

  // Verify from the file: a frame per slide at the size a reviewer sees, and each slide's hold
  // measured as the run of frames that match its still.
  const rows = [];
  let short = 0;
  for (const [index, step] of plan.entries()) {
    const middle = (step.from + step.to) / 2;
    run(
      "ffmpeg",
      [
        "-y",
        "-v",
        "error",
        "-ss",
        middle.toFixed(3),
        "-i",
        video,
        "-frames:v",
        "1",
        "-vf",
        `scale=${CHECK_WIDTH}:-1`,
        join(out, `check-${String(index + 1).padStart(2, "0")}.png`),
      ],
      `check frame ${index + 1}`,
    );
    const measured = measure(video, join(work, `${step.name}.png`), step, Boolean(step.slide.clip));
    const ok = measured + 1 / FPS >= step.needed;
    if (!ok) short += 1;
    rows.push(
      `${String(index + 1).padStart(2)}  ${step.slide.clip ? "clip " : step.slide.text ? "text " : "image"}  ` +
        `words ${String(Math.round(step.needed * WORDS_PER_SECOND)).padStart(2)}  needs ${step.needed.toFixed(1)} s  ` +
        `holds ${measured.toFixed(1)} s  ${ok ? "ok" : "TOO SHORT"}  ${step.slide.subtitle}`,
    );
  }
  const report = rows.join("\n");
  writeFileSync(join(out, "holds.txt"), `${report}\n`);
  const length = probe(video).duration;
  const gifBytes = readFileSync(gif).length;
  console.log(report);
  console.log(`\n${video}  ${length.toFixed(1)} s\n${gif}  ${(gifBytes / 1024 / 1024).toFixed(1)} MB`);
  console.log(`check frames: ${join(out, "check-NN.png")}`);
  if (gifBytes > GIF_MAX_BYTES) console.warn("warning: the GIF is over 10 MB; GitHub will not show it inline");
  if (short > 0) fail(`${short} slide(s) hold for less than their words need`);
}

/** Seconds of the video, around the slide's planned window, whose frames match the slide's still.
 * A clip slide is matched on its subtitle strip only. */
function measure(video, still, step, stripOnly) {
  const stats = join(dirname(still), `${step.name}.psnr`);
  const margin = TRANSITION * 2;
  const from = Math.max(0, step.start - margin);
  const length = step.duration + 2 * margin;
  const crop = stripOnly ? `,crop=${WIDTH}:${STRIP}:0:${AREA}` : "";
  run(
    "ffmpeg",
    [
      "-v",
      "error",
      "-ss",
      from.toFixed(3),
      "-t",
      length.toFixed(3),
      "-i",
      video,
      "-loop",
      "1",
      "-i",
      still,
      "-filter_complex",
      `[0:v]format=yuv420p${crop}[a];[1:v]format=yuv420p${crop}[b];[a][b]psnr=stats_file='${stats}':shortest=1`,
      "-f",
      "null",
      "-",
    ],
    `measure ${step.name}`,
  );
  const scores = readFileSync(stats, "utf8")
    .trim()
    .split("\n")
    .map((line) => {
      const value = /psnr_avg:(\S+)/.exec(line)?.[1];
      return value === "inf" ? INFINITE_PSNR : Number(value);
    });
  const centre = Math.min(scores.length - 1, Math.round(((step.from + step.to) / 2 - from) * FPS));
  const floor = Math.max(...scores) - MATCH_DB;
  if (!(scores[centre] >= floor)) return 0;
  // The run of matching frames that holds the slide's middle frame.
  let first = centre;
  let end = centre;
  while (first > 0 && scores[first - 1] >= floor) first -= 1;
  while (end < scores.length - 1 && scores[end + 1] >= floor) end += 1;
  return (end - first + 1) / FPS;
}

main();
