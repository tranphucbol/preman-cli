# Evidence of a UI change

A reviewer who never runs the app should still see what a page change did. The evidence is one
short, silent, subtitled video: an MP4, and a GIF of it that a pull request shows inline. It is
built from pictures the app produced, never from prose about them.

Do this after [ui-verification.md](ui-verification.md), not instead of it: you look first, then you
show what you saw.

## 1. Plan before you capture

Write down two things before you take a picture:

- the one sentence the reviewer should leave with ("Long request names keep their extension in the
  tab strip");
- one line per slide, each the point that slide makes.

Drop every slide that does not change what the reviewer knows. Aim for six slides or fewer; the
script warns past six and refuses past ten. The plan is your notes; it does not go in the PR.

## 2. Capture: stills for a state, a clip for a chain of actions

Pick by what the change is, not by what is easier to shoot.

- **A state** (a label, a colour, a truncation, a layout): two stills of the same scene, one on the
  base commit and one on your change, with the same density, theme and window size. How is in
  [ui-verification.md](ui-verification.md#before-and-after).
- **A chain of actions** (click then type then send, a dialog that opens, a list that updates while
  it polls, a drag): a recorded clip. Never a row of screenshots standing in for motion; the
  reviewer cannot see what happened between them. When the change fixes a flow, record the base too.

A clip is one continuous recording of the flow, made in the headless Linux box (record 098) by
`cargo xtask evidence`: ffmpeg grabs the app's window off the virtual display at 30 fps, at 2x
scale, so transitions, fades and the response arriving are all in it (record 132). Do not record
evidence with `cargo xtask media` on macOS: that recorder takes WebDriver snapshots at one or two a
second, and the script rejects the result as a slideshow.

Write the flow as a throwaway scene spec beside the README's (`tests/e2e/media/`), and mark each
moment a caption or a highlight should line up with:

```ts
// tests/e2e/media/evidence.e2e.ts - delete it once the video is built
import { clickVisibly, moment, pause, pressVisibly, scene } from "./record.js";
import { openFromPalette, ready, waitForOk, waitForTab } from "./steps.js";

describe("evidence", () => {
  it("palette-send", async () => {
    await scene("palette-send", {
      setup: ready,
      async run() {
        await moment("palette");
        await openFromPalette("login");
        await waitForTab("Login");
        await moment("opened", "#request-send");
        await pause();
        await pressVisibly("Mod+Enter");
        await waitForOk();
        await pause();
        await clickVisibly("#response-tab-tests");
        await moment("tests", "#response-tab-tests");
        await pause(1200);
      },
    });
  });
});
```

```sh
T=$(mktemp -d)
cargo xtask evidence --out "$T/rec" --spec ./media/evidence.e2e.ts
```

`$T/rec/palette-send.mp4` is the clip, and `palette-send.moments.json` holds each `moment()`: its
second in the clip and, when given a selector, the element's box in CSS pixels with the window's
`viewport`. Those become the manifest's caption times and marks, so nothing is guessed from
pixels. `--scale 1` records at 1x when 2x is too heavy for the machine.

- The box runs the app on WebKitGTK with Liberation fonts, so text renders a little differently
  from macOS. That is fine for a flow; for a pixel-level state on macOS, take stills there.
- Give `--out` a directory that did not exist before. Docker Desktop can keep a stale mount of a
  directory deleted and recreated under the same name, and the run then fails on `/evidence`.
- The recorder draws clicks and key presses on screen (`clickVisibly`, `pressVisibly`,
  `typeSlowly`). The scene runs on the media workspace (`admin-api`, a copy of
  `tests/fixtures/http-ws` with a local server) in `catppuccin-dark`.
- A still from the same spec, `browser.saveScreenshot(join(process.env.PREMAN_SCREENSHOT_DIR!,
"after.png"))`, lands in the same `--out` directory.
- Nothing is written to `apps/desktop/media` or `docs/media`; `git status` shows only the spec.

## 3. Slides

Each slide is a screenshot, a clip, or (only for what you could not capture) a line of text, with a
subtitle strip below it.

- One point per slide.
- Build on one picture. Before then after of the same scene, with the change highlighted, beats a
  cut to an unrelated screen. A highlight is the one accent colour and means "this changed" on
  every slide.
- Point at the change with a highlight box, not a description of where it is.
- A label sits on the thing it names, in plain words: "full name", not "Tabs: fixed".
- Never a bullet list, a status table or a row of unconnected boxes.
- Never caption what the picture already shows, and never give one fact twice.

Be honest about what the video covers:

- Show the outcome of each thing the change set out to do: done, failed, or not checked. Nothing
  waiting on someone else is shown as done.
- A bug you found and fixed on the way gets a slide when it is visible.
- A visible change you did not capture (another theme, Windows, a state you could not reach) gets a
  text slide that says so and names what changed.
- Never draw a screen you did not capture: no mockup, no HTML imitation of the app, no edited
  screenshot. Never invent a number.

## 4. Subtitles

One line per slide, about ten words (the script refuses more than fourteen), saying the slide's
point in meaning, not labels: "Long names now keep their extension visible", not "After: tab
strip". Write it from what the slide shows. It sits in a fixed strip below the slide and never
covers it.

A clip gets one caption per step of the flow instead of one subtitle: each caption changes when the
clip reaches the step it names, timed from `moments.json`.

## 5. Render

The manifest lists the slides in order; paths are relative to it, and it belongs in the temp
directory with the pictures:

```json
{
  "out": "out",
  "slides": [
    { "image": "before.png", "subtitle": "The tab strip cut long names at eight characters" },
    {
      "image": "after.png",
      "viewport": 1100,
      "highlight": [{ "x": 120, "y": 40, "w": 260, "h": 44, "label": "full name" }],
      "subtitle": "Long names now keep their extension visible"
    },
    { "text": "The light theme was not captured", "subtitle": "Light theme tabs use the same rule, unchecked" }
  ]
}
```

A chain of actions is usually one clip slide on its own:

```json
{
  "out": "out",
  "slides": [
    {
      "clip": "rec/palette-send.mp4",
      "speed": 0.75,
      "viewport": 1200,
      "captions": [
        { "from": 0, "to": 3.4, "text": "Open Login from the command palette" },
        { "from": 3.4, "to": 5.4, "text": "Ctrl+Enter sends it and the response arrives" },
        { "from": 5.4, "text": "The Tests tab lists the checks that passed" }
      ],
      "marks": [{ "at": 5.71, "for": 1.6, "x": 452, "y": 441, "w": 59, "h": 32, "label": "Tests" }]
    }
  ]
}
```

Caption and mark times are seconds of the clip as recorded, read from `moments.json`; `speed`
below 1 replays the whole clip slower and the script scales the times with it. A mark is a
highlight box that fades in at `at` and out after `for` seconds; its box is the moment's, in CSS
pixels of `viewport`. Put a mark only where the element is already on screen at that second.

```sh
node .agents/skills/local-testing/scripts/evidence_video.mjs "$T/evidence.json"
```

It needs `ffmpeg` and Chrome (`CHROME=/path/to/chrome` when it is not in the usual place). Highlight
boxes are in the image's own pixels, or in CSS pixels when the slide gives `viewport`. A
highlighted slide appears bare and then the highlight fades in, so the reviewer sees the change
arrive; slides fade into one another, and a clip plays in the slide area with its subtitle below.

Each slide holds at least one second for every three words it adds (its subtitle, and any text or
label the previous slide did not have; words inside a screenshot do not count), and never less than
two seconds. `"hold"` lengthens a slide; nothing shortens one below what its words need. On a
clip, each caption's window at the replay speed must give its words that time; the script says
which caption is short and suggests a later `to`, fewer words or a lower `speed`.

`out/` gets `evidence.mp4`, `evidence.gif`, `check-NN.png` (one frame per slide) and `holds.txt`.

## 6. Verify

- The script measures each slide's hold from the encoded file, by matching its frames against the
  slide, not by trusting the plan or a still-frame detector (which counts the end of a fade as
  still). It exits 1 and marks the slide `TOO SHORT` when a hold falls under what its words need.
  A clip gets one row per caption.
- It checks that each clip moves: the longest unbroken run of changed frames must last at least
  0.15 s. A fade or a pane sliding in does; a snapshot recording, where the picture jumps once a
  second, does not, and the script refuses it and names `cargo xtask evidence`.
- Open every `check-NN.png`. They are 720 px wide, about the size the PR shows: the subtitle reads,
  covers nothing, and each highlight is on the thing it names.
- Fix the manifest and render again until both hold. If the render cannot be made to work, say so in
  one line in the PR and attach the stills instead.

## 7. Attach

The GIF shows inline in a pull request; a raw MP4 link does not play there, so it goes below as the
full-quality link. Both go on the `pr-evidence` branch through the create-pr skill:

```sh
python3 .agents/skills/create-pr/scripts/upload_evidence.py --file "$T/out/evidence.gif"
python3 .agents/skills/create-pr/scripts/upload_evidence.py --file "$T/out/evidence.mp4"
```

Then delete the throwaway spec. Nothing from this lands in the change: not the spec, the manifest,
the pictures or the video.
