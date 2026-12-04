# 078: WebdriverIO drives the desktop app, and motion specs hold the animation

Status: Accepted

Condenses ADR-019, ADR-057 and ADR-064 of the migration, and the end-to-end rules learned during it
([docs/migration/DECISIONS.md](../migration/DECISIONS.md), [RULES.md](../migration/RULES.md)).

## Decision

The built desktop app is driven by WebdriverIO through an embedded WebDriver plugin compiled only
into `--features e2e` builds. The suites are their own npm package in `tests/e2e` (its
webdriverio 9 pin stays out of the root), gated by `PREMAN_TAURI_APP=1`, and run with
`cargo xtask e2e` (`sample`: the shell answering from fixture data, `specs/`; `live`: a real engine
on a copy of `tests/fixtures/ws`, `live/`; both by default).

- Each spec file gets its own app and throwaway profile (`tests/e2e/launch.ts`); a spec never relies
  on what another left. The harness brings the app window to the front at each spec file.
- Motion specs never sample the clock. `tests/e2e/held.ts` wraps `Element.prototype.animate`,
  pauses each app animation as it is made, sets `currentTime`, asserts geometry and opacity, then
  finishes it. A hidden window is therefore a warning, not a failure; `PREMAN_E2E_HIDDEN_OK=0` makes
  it fail.
- Reduced-motion specs replace `window.matchMedia` in the page, because WebKit's WebDriver cannot set
  the OS setting; `motion::reduced_motion` asks on every call and never caches.
- WebKit's driver cannot pick an option in a native `<select>`; the app draws its own (072).
- A read of a `data-*` measurement waits until the page has written it. A click that moves the body
  viewer retries while a body window is still loading. A command that ends the app is sent without
  awaiting its reply.

## Rationale

Playwright drove Electron's Chromium; it cannot drive WKWebView or WebKitGTK, and WebDriver is what
all three webviews expose. Animations sampled on the clock failed under load and on a covered or
locked screen, where no animation frame runs; holding each animation makes the frame a value the
spec chooses.

## Consequences

An animation made by a CSS transition instead of `Element.animate` escapes the hold; every app motion
uses Web Animations (072), so none does today. A reduced-motion check that cached its answer would
make those specs pass while testing nothing. Specs prove what the page asked for, not native window
behaviour such as an OS drag. The suites run on macOS, and on WebKitGTK in a headless Linux box
(098); a WebView2 run comes with a CI box for it.
