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

A clip is a throwaway scene spec beside the README's (`tests/e2e/media/`), recorded by the same
recorder, with its output sent outside the repo:

```ts
// tests/e2e/media/evidence.e2e.ts - delete it once the video is built
import { ROW_SELECTOR } from "../support.js";
import { clickVisibly, pause, scene } from "./record.js";
import { ready, waitForOk, waitForTab } from "./steps.js";

describe("evidence", () => {
  it("rename", async () => {
    await scene("rename", {
      setup: ready,
      async run() {
        await clickVisibly(`${ROW_SELECTOR}[data-node-id$="/Login.request.yaml"]`);
        await waitForTab("Login");
        await pause();
        // ...the actions the change is about, through clickVisibly, typeSlowly, pressVisibly
      },
    });
  });
});
```

```sh
T=$(mktemp -d)
PREMAN_MEDIA_VIDEO_DIR="$T" PREMAN_MEDIA_GIF_DIR="$T" PREMAN_SCREENSHOT_DIR="$T" \
  cargo xtask media --spec ./media/evidence.e2e.ts
```

`$T/rename.mp4` is the clip. `PREMAN_MEDIA_GIF_DIR` keeps its GIF out of `apps/desktop/media`, so
`git status` stays clean of README media. The recorder shows clicks and key presses on screen, and
its scene must stay under 25 s. The scene runs on the media workspace (`admin-api`, a copy of
`tests/fixtures/http-ws` with a local server) in `catppuccin-dark`. A still the same spec takes with
`browser.saveScreenshot(join(process.env.PREMAN_SCREENSHOT_DIR!, "after.png"))` matches the clip's
scene.

To point at an element, read its box in the spec rather than guessing pixels:
`await $("#response-tab-tests").getLocation()` and `getSize()`, or `getBoundingClientRect()` through
`browser.execute`, plus `window.innerWidth` for the slide's `viewport`.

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
    { "clip": "rename.mp4", "subtitle": "Renaming a request updates its tab at once" },
    { "text": "The light theme was not captured", "subtitle": "Light theme tabs use the same rule, unchecked" }
  ]
}
```

```sh
node .agents/skills/local-testing/scripts/evidence_video.mjs "$T/evidence.json"
```

It needs `ffmpeg` and Chrome (`CHROME=/path/to/chrome` when it is not in the usual place). Highlight
boxes are in the image's own pixels, or in CSS pixels when the slide gives `viewport`. A
highlighted slide appears bare and then the highlight fades in, so the reviewer sees the change
arrive; slides fade into one another, and a clip plays in the slide area with its subtitle below.

Each slide holds at least one second for every three words it adds (its subtitle, and any text or
label the previous slide did not have; words inside a screenshot do not count), and never less than
two seconds. `"hold"` lengthens a slide; nothing shortens one below what its words need.

`out/` gets `evidence.mp4`, `evidence.gif`, `check-NN.png` (one frame per slide) and `holds.txt`.

## 6. Verify

- The script measures each slide's hold from the encoded file, by matching its frames against the
  slide, not by trusting the plan or a still-frame detector (which counts the end of a fade as
  still). It exits 1 and marks the slide `TOO SHORT` when a hold falls under what its words need.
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
