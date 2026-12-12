# 080: The README GIFs are recorded on the macOS host

Status: Accepted, amended by 119

Condenses ADR-021 and ADR-055 of the migration
([docs/migration/DECISIONS.md](../migration/DECISIONS.md)).

## Decision

`cargo xtask media` builds the e2e app and records the three README scenes (send, palette, import)
from WebDriver screenshots of the webview on the macOS host, into `apps/desktop/media/*.gif`
(`tests/e2e/wdio.media.conf.ts`, gated by `PREMAN_README_MEDIA=1`). The README shows
`docs/media/`; after a re-record, copy the three files over `docs/media/` in the same commit.

## Rationale

The Electron scenes were recorded on an Xvfb Linux box with Chromium's screencast. A WKWebView has
no screencast, and there is no Linux box with WebKitGTK and the embedded driver yet. Building one
only for three GIFs was not worth it.

## Consequences

Frame timing is as coarse as a screenshot round trip, typing is slower than in the Electron
recordings (import.gif 15.6 s against 10.3 s), and the page fonts are the macOS ones. The window
chrome around the webview is not in the frames.
