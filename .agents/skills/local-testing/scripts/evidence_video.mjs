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
//       { "clip": "send.mp4", "speed": 0.75, "viewport": 1200,
//         "captions": [{ "from": 0, "to": 1.7, "text": "Open Login from the palette" },
//                      { "from": 1.7, "text": "Send it; the response fades in" }],
//         "marks": [{ "at": 1.7, "for": 1.2, "x": 1043, "y": 118, "w": 75, "h": 30, "label": "Send" }] },
//       { "text": "The dark theme's tab colour was not captured", "subtitle": "..." } ] }
// Highlight and mark boxes are in the image's or the clip's own pixels, or in CSS pixels when the
// slide gives "viewport": the page's width in CSS pixels (window.innerWidth) at capture, so a rect
// from getBoundingClientRect() or a recorder moment goes in as it is. A clip takes one "subtitle"
// or "captions" that change while it plays; caption and mark times are seconds of the clip as
// recorded, and "speed" below 1 replays it slower. An optional "hold" (seconds) raises a slide's
// hold; it never drops below what the slide's words need. A clip that changes fewer than 15 frames
// in its busiest second is a slideshow, not a recording, and fails.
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
const MARK_HOLD = 1.5;
const MARK_FADE = 0.25;
// Two frames of one recording differ when their PSNR falls under this: a still screen encodes at
// 70 dB or more, a fade or a moving pointer at 62 or less.
const CHANGE_DB = 66;
// A recording at its real frame rate changes on every frame while something moves, so a fade or a
// gliding pointer makes a long unbroken run. A loop of snapshots changes once per snapshot, a run of
// one or two frames however fast it is encoded.
const MIN_MOTION_SECONDS = 0.15;

const GIF_WIDTH = 960;
const GIF_FPS = 20;
const GIF_MAX_BYTES = 10 * 1024 * 1024;
const CHECK_WIDTH = 720;
// A slide's hold is the run of frames around its middle that match its still, walking outward until
// the score drops by this much from one frame to the next: x264 lifts or lowers a held frame by up to
// about 3 dB as the rest of the picture settles, while the first frame of a fade or a cut falls 6 dB
// or more.
const STEP_DB = 4.5;
// The middle frame matches at all when it scores within this many dB of the window's best frame.
const MATCH_DB = 10;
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
      "stream=width,height,r_frame_rate:format=duration",
      "-of",
      "json",
      path,
    ],
    `probe ${path}`,
  );
  const info = JSON.parse(stdout);
  const stream = info.streams?.[0];
  if (!stream) fail(`${path} has no video or image stream`);
  const [num, den] = String(stream.r_frame_rate ?? "0/1")
    .split("/")
    .map(Number);
  return {
    width: stream.width,
    height: stream.height,
    duration: Number(info.format?.duration ?? 0),
    fps: den ? num / den : 0,
  };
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

/** A slide as a page. A transparent page is an overlay: only its boxes and labels are drawn. */
function page(body, subtitle, transparent = false) {
  return `<!doctype html><html><head><meta charset="utf-8"><style>
html,body{margin:0;width:${WIDTH}px;height:${HEIGHT}px;overflow:hidden;background:${transparent ? "transparent" : BACKGROUND};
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
</style></head><body>${body ? `<div class="area">${body}</div>` : ""}${
    transparent ? "" : `<div class="strip">${escape(subtitle ?? "")}</div>`
  }</body></html>`;
}

function shoot(browser, html, png, transparent = false) {
  const file = png.replace(/\.png$/, ".html");
  writeFileSync(file, html);
  run(
    browser,
    [
      "--headless=new",
      "--disable-gpu",
      "--hide-scrollbars",
      "--force-device-scale-factor=1",
      ...(transparent ? ["--default-background-color=00000000"] : []),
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
    const n = index + 1;
    if (kinds.length !== 1) fail(`slide ${n} needs exactly one of image, clip or text`);
    const captions = slide.captions ?? [];
    if (captions.length && !slide.clip) fail(`slide ${n}: only a clip slide takes captions`);
    if (captions.length && slide.subtitle)
      fail(`slide ${n}: a clip with captions takes no subtitle; caption its start`);
    if (!captions.length && !slide.subtitle) fail(`slide ${n} has no subtitle`);
    for (const text of [slide.subtitle, ...captions.map((caption) => caption.text)])
      if (words(text).length > MAX_SUBTITLE_WORDS)
        fail(`slide ${n}: "${text}" is over ${MAX_SUBTITLE_WORDS} words; say one thing`);
    captions.forEach((caption, at) => {
      if (typeof caption.from !== "number" || !caption.text) fail(`slide ${n}: a caption needs "from" and "text"`);
      if (caption.to !== undefined && !(caption.to > caption.from))
        fail(`slide ${n}: "${caption.text}" ends before it starts`);
      const previous = captions[at - 1];
      if (previous && (previous.to === undefined || caption.from < previous.to))
        fail(
          `slide ${n}: "${caption.text}" starts before "${previous.text}" ends; captions come one at a time, in order`,
        );
    });
    if (slide.highlight && !slide.image) fail(`slide ${n}: only an image slide takes highlights`);
    if (slide.marks && !slide.clip) fail(`slide ${n}: only a clip slide takes marks; an image takes highlights`);
    for (const mark of slide.marks ?? [])
      if (!["at", "x", "y", "w", "h"].every((key) => typeof mark[key] === "number"))
        fail(`slide ${n}: a mark needs numbers at, x, y, w and h`);
    if (slide.speed !== undefined && !(slide.speed > 0)) fail(`slide ${n}: speed must be above 0`);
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

const still = (path, seconds) => ["-loop", "1", "-framerate", String(FPS), "-t", String(seconds), "-i", path];
const STRIP_CROP = `crop=${WIDTH}:${STRIP}:0:${AREA}`;

/** A clip slide: the recording plays in the slide area, its marks fade in and out over it at their
 * moments, and the strip below shows the subtitle or whichever caption is due. */
function clipSegment(browser, step, work, full, segment) {
  const { slide, name, into, speed, captions, marks } = step;
  const duration = into + step.hold + step.outOf;
  // The strip alone is the slide's still: the clip's own frames change above it.
  shoot(browser, page("", slide.subtitle ?? ""), full);
  const inputs = ["-i", slide.clip];
  const graph = [
    `[0:v]${speed === 1 ? "" : `setpts=PTS/${speed},`}` +
      `scale=${WIDTH - 2 * PADDING}:${AREA - 2 * PADDING}:force_original_aspect_ratio=decrease,` +
      `pad=${WIDTH}:${AREA}:(ow-iw)/2:(oh-ih)/2:color=${BACKGROUND},${NORMALISE},` +
      `tpad=start_mode=clone:start_duration=${into}:stop_mode=clone:stop_duration=${step.tail + step.outOf}[c0]`,
  ];
  let area = "[c0]";
  const place = fit(step.clip);
  const unit = slide.viewport ? step.clip.width / slide.viewport : 1;
  marks.forEach((mark, index) => {
    const png = join(work, `${name}-mark-${index + 1}.png`);
    shoot(browser, page(boxes([mark], { ...place, scale: place.scale * unit }), "", true), png, true);
    inputs.push(...still(png, duration));
    const start = into + mark.from;
    const end = into + mark.to;
    graph.push(
      `[${index + 1}:v]crop=${WIDTH}:${AREA}:0:0,format=rgba,` +
        `fade=t=in:st=${start}:d=${MARK_FADE}:alpha=1,fade=t=out:st=${end - MARK_FADE}:d=${MARK_FADE}:alpha=1[m${index}]`,
      `${area}[m${index}]overlay=shortest=1[c${index + 1}]`,
    );
    area = `[c${index + 1}]`;
  });
  let input = marks.length + 1;
  inputs.push(...still(full, duration));
  graph.push(`[${input}:v]${STRIP_CROP},${NORMALISE}[s0]`);
  let strip = "[s0]";
  captions.forEach((caption, index) => {
    caption.png = join(work, `${name}-caption-${index + 1}.png`);
    shoot(browser, page("", caption.text), caption.png);
    input += 1;
    inputs.push(...still(caption.png, duration));
    // A caption that runs to the end of the slide stays on through the fade out.
    const end = caption.to >= step.hold ? duration : into + caption.to;
    graph.push(
      `[${input}:v]${STRIP_CROP},${NORMALISE}[k${index}]`,
      `${strip}[k${index}]overlay=enable='between(t,${into + caption.from},${end})'[s${index + 1}]`,
    );
    strip = `[s${index + 1}]`;
  });
  graph.push(`${area}${NORMALISE}[a]`, `[a]${strip}vstack,trim=duration=${duration}[v]`);
  run(
    "ffmpeg",
    ["-y", "-v", "error", ...inputs, "-filter_complex", graph.join(";"), "-map", "[v]", "-an", ...ENCODE, segment],
    `segment ${name}`,
  );
  step.duration = duration;
}

/** Seconds of the clip's longest unbroken run of frames that each differ from the one before. */
function motion(path, fps) {
  const stats = `${path}.motion.psnr`;
  run(
    "ffmpeg",
    [
      "-v",
      "error",
      "-i",
      path,
      "-i",
      path,
      "-filter_complex",
      `[0:v]trim=start_frame=1,setpts=PTS-STARTPTS[a];[1:v]setpts=PTS-STARTPTS[b];[a][b]psnr=stats_file='${stats}':shortest=1`,
      "-f",
      "null",
      "-",
    ],
    `motion of ${path}`,
  );
  const frames = scores(stats);
  rmSync(stats, { force: true });
  let streak = 0;
  let longest = 0;
  for (const score of frames) {
    streak = score < CHANGE_DB ? streak + 1 : 0;
    longest = Math.max(longest, streak);
  }
  return longest / (fps || FPS);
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
      const moving = motion(slide.clip, clip.fps);
      if (moving < MIN_MOTION_SECONDS)
        fail(
          `slide ${index + 1}: ${slide.clip} never moves for more than ${moving.toFixed(2)} s in a row, a slideshow ` +
            `of snapshots and not a recording; record the flow with \`cargo xtask evidence\``,
        );
      const speed = slide.speed ?? 1;
      const length = clip.duration / speed;
      const captions = (slide.captions ?? []).map((caption) => ({
        text: caption.text,
        from: caption.from / speed,
        to: caption.to === undefined ? undefined : caption.to / speed,
        needed: words(caption.text).length / WORDS_PER_SECOND,
      }));
      // The last frame holds until the last caption has been on long enough to read.
      const reach = Math.max(
        0,
        ...captions.map((caption) => caption.to ?? caption.from + caption.needed + HOLD_MARGIN),
      );
      const tail = Math.max(CLIP_TAIL, needed - length, reach - length, (slide.hold ?? 0) - length);
      const hold = length + tail;
      for (const caption of captions) {
        caption.to = Math.min(caption.to ?? hold, hold);
        if (caption.to - caption.from + 1e-6 < caption.needed)
          fail(
            `slide ${index + 1}: "${caption.text}" shows ${(caption.to - caption.from).toFixed(1)} s but its words need ` +
              `${caption.needed.toFixed(1)} s; give it a later "to", fewer words, or a lower "speed"`,
          );
      }
      const marks = (slide.marks ?? []).map((mark) => ({
        ...mark,
        from: mark.at / speed,
        to: Math.min(hold, mark.at / speed + (mark.for ?? MARK_HOLD)),
      }));
      return { slide, name, into, outOf, needed, hold, clip, tail, lead: into, speed, captions, marks, moving };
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
      clipSegment(browser, step, work, full, segment);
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
    const kind = step.slide.clip ? `clip ${step.moving.toFixed(1)} s` : step.slide.text ? "text" : "image";
    const row = (needed, measured, text) => {
      const ok = measured + 1 / FPS >= needed;
      if (!ok) short += 1;
      rows.push(
        `${String(index + 1).padStart(2)}  ${kind.padEnd(11)}  ` +
          `words ${String(Math.round(needed * WORDS_PER_SECOND)).padStart(2)}  needs ${needed.toFixed(1)} s  ` +
          `holds ${measured.toFixed(1)} s  ${ok ? "ok" : "TOO SHORT"}  ${text}`,
      );
    };
    const stripOnly = Boolean(step.slide.clip);
    if (step.captions?.length) {
      // Each caption is read on its own: its hold is the run of frames whose strip shows it.
      for (const caption of step.captions) {
        const from = step.start + step.into + caption.from;
        const to = step.start + step.into + caption.to;
        row(
          caption.needed,
          measure(video, caption.png, `${step.name}-${from.toFixed(2)}`, from, to, stripOnly),
          caption.text,
        );
      }
    } else {
      row(
        step.needed,
        measure(video, join(work, `${step.name}.png`), step.name, step.from, step.to, stripOnly),
        step.slide.subtitle,
      );
    }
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

function scores(stats) {
  return readFileSync(stats, "utf8")
    .trim()
    .split("\n")
    .map((line) => {
      const value = /psnr_avg:(\S+)/.exec(line)?.[1];
      return value === "inf" ? INFINITE_PSNR : Number(value);
    });
}

/** Seconds of the video, around the window planned for a still (`start` to `end`), whose frames
 * match it. A clip slide is matched on its subtitle strip only. */
function measure(video, still, name, start, end, stripOnly) {
  const stats = join(dirname(still), `${name}.psnr`);
  const margin = TRANSITION * 2;
  const from = Math.max(0, start - margin);
  const length = end - start + 2 * margin;
  const crop = stripOnly ? `,${STRIP_CROP}` : "";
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
    `measure ${name}`,
  );
  const frames = scores(stats);
  const centre = Math.min(frames.length - 1, Math.round(((start + end) / 2 - from) * FPS));
  if (!(frames[centre] >= Math.max(...frames) - MATCH_DB)) return 0;
  let first = centre;
  let last = centre;
  while (first > 0 && Math.abs(frames[first - 1] - frames[first]) < STEP_DB) first -= 1;
  while (last < frames.length - 1 && Math.abs(frames[last + 1] - frames[last]) < STEP_DB) last += 1;
  return (last - first + 1) / FPS;
}

main();
