# 132: The box records evidence video off the display

Status: Accepted

Amends [098](098-the-e2e-suites-also-run-in-a-headless-linux-box.md): the README media still record on the macOS
host, and a pull request's evidence video now records in the box.

## Decision

`cargo xtask evidence [--out DIR] [--scale 1|2] [wdio args]` runs a media scene (`cargo xtask
media`) inside the headless box with `ffmpeg` added to its image. The recorder finds the app's
window with `xdotool` and grabs its area off the virtual display with `ffmpeg -f x11grab` at 30 fps
for the whole scene, instead of taking WebDriver snapshots in a loop. The default is 2x
(`GDK_SCALE=2` on a 3840x2400 screen) so text stays sharp.

- The recording, its GIF, any screenshot the spec takes and a `<scene>.moments.json` go to `--out`
  (a new temp directory by default), never to `apps/desktop/media` or `docs/media`.
  `PREMAN_MEDIA_GIF_DIR` sends the GIF elsewhere and turns off the README's 2 MB cap.
- `moment(label, selector?)` in a scene stamps a second of the recording and the element's box.
  ffmpeg is started with `-copyts`, so frames carry the wall clock and a moment is placed against
  the first frame's own timestamp, not against when Node saw ffmpeg start.
- `evidence_video.mjs` in the local-testing skill turns the clip into the reviewer's video:
  captions that change while it plays, timed highlight marks, an optional slower replay. It refuses
  a clip whose longest run of changing frames is under 0.15 s, which is what a snapshot recording
  looks like.
- Off Linux, or without a display or the app's pid, the recorder keeps the snapshot loop, so
  `cargo xtask media` on macOS is unchanged.

## Rationale

The first evidence video (on PR #81) was recorded by the README recorder on macOS. WebDriver
snapshots of WKWebView come at one or two a second, so a 6 s flow was eight pictures: the palette,
the send and the response fading in were jumps, and the video read as slides put together. A
reviewer looking for a UI/UX change needs the motion itself.

On the host the only full-rate way to record the window is macOS screen capture, which needs a
Screen Recording permission granted by hand, records whatever covers the window, and takes over the
user's screen for the run. In the box the app already draws on its own X display that nothing
covers, ffmpeg can read that display directly, and the run leaves the user's machine free, as 098
set out to do.

## Consequences

Evidence shows WebKitGTK with Liberation fonts, not WKWebView with San Francisco: right for a flow,
not for a pixel-level state on macOS, which still takes stills on the host. The README GIFs stay on
the host recorder, because they show what a Mac draws (080). A 2x grab of a 2400x1600 window keeps
up at 30 fps on an M-series Mac with software rendering; `--scale 1` is the fallback. The image is
larger by ffmpeg, and Docker Desktop can keep a stale mount of an `--out` directory deleted and
recreated under one name, so each run wants a fresh directory.
