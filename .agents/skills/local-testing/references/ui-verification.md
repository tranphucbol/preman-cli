# Verifying the window by eye

No suite asserts what a pane looks like, so a change to the page (`apps/web/`, the island, a token
in `apps/web/island/app.css` or `crates/preman-appearance`) is finished by looking at it. Two ways,
by whether you are at the screen.

## Two traps, first

- **The page is embedded at compile time.** `target/debug/preman-desktop` shows the page it was
  built with. After a page change, `cargo xtask desktop build` (or `cargo xtask desktop`) before
  you look; launching an old binary shows the old page and proves nothing.
- **A window launched from a terminal opens behind it, and a hidden page runs no transitions.** A
  menu or dialog that fades in stays at opacity 0 while the window is covered or the screen is
  locked. Bring the window forward before judging a missing popover; the WebdriverIO suite does
  this for you (`tests/e2e/front.ts`, and `prepare` in `tests/e2e/wdio.conf.ts`).

## Look, by hand

```sh
cargo xtask desktop build
T=$(mktemp -d)
cp -R tests/fixtures/ws "$T/ws"
PREMAN_PROFILE_DIR="$T/profile" target/debug/preman-desktop "$T/ws"
```

A throwaway profile keeps your own tabs and preferences out of it, and a copy of the fixture keeps
the app's writes out of the repo. In a debug build View → Toggle Developer Tools (Alt+Cmd+I) opens
the webview inspector, where computed styles show which token a value came from.

## Screenshot, unattended

The WebdriverIO suite can drive the app and save pictures; three specs already do, off unless
`PREMAN_SCREENSHOT_DIR` is set:

```sh
T=$(mktemp -d)
PREMAN_SCREENSHOT_DIR="$T" cargo xtask e2e sample --spec ./specs/screenshots.e2e.ts
PREMAN_SCREENSHOT_DIR="$T" cargo xtask e2e sample --spec ./specs/visual.e2e.ts
PREMAN_SCREENSHOT_DIR="$T" cargo xtask e2e live --spec ./live/screenshots.e2e.ts
```

For a pane none of them reaches, write a throwaway spec beside them that opens it with the helpers
in `tests/e2e/support.ts` (`loadSample`, `waitForTree`, `open`, `row`, `closeSettings`) and calls
`browser.saveScreenshot(join(process.env.PREMAN_SCREENSHOT_DIR!, "name.png"))`, run it the same
way, then delete it. Do not commit a spec that only takes pictures.

Each spec file gets its own app and profile, so a picture never shows another spec's state.

## Before and after

Shoot the same scene on the base commit and on your change, with the same density, theme and
window size, and compare the pair rather than one picture against memory. `git stash`, rebuild,
shoot, `git stash pop`, rebuild, shoot.

The pair is also the start of the reviewer's evidence; for a chain of actions record a clip instead
of shooting a pair. Both are in [ui-evidence.md](ui-evidence.md).

## Where the pictures go

A temp directory, never the repo. Evidence for a pull request is the video
[ui-evidence.md](ui-evidence.md) builds, on the `pr-evidence` branch (`CONTRIBUTING.md`), not in
the change.
