# 106: The page's size budget is raised to what it carries

Status: Accepted; amends 079 (the size of the embedded page only); its two budgets are raised by
[111](111-the-page-budget-takes-the-logic-blocks.md) and again by
[117](117-the-editors-suggest-what-the-engine-knows.md)

## Decision

The embedded page is held to 3.75 MiB of wasm (3,932,160 B) and 4.75 MiB in all, wasm, JavaScript,
CSS and HTML (4,980,736 B), in place of the 2.5 MiB and 3.5 MiB that
[079](079-the-budget-is-measured-on-the-rust-app.md) set. Each is the first quarter MiB at least 4% over
the page with the flow canvas (4.6% for the wasm, 7.2% for the whole page), weighed as
`tests/e2e/perf/launch.e2e.ts` weighs it, on a release web build through `wasm-opt` with no debug
symbols, which is what `cargo xtask web` builds:

| Build                        | wasm                       | whole page                 |
| ---------------------------- | -------------------------- | -------------------------- |
| `64e7452`, before the canvas | 3,169,154 B (1.20 MB gzip) | 4,052,352 B (1.48 MB gzip) |
| with the canvas              | 3,757,805 B (1.43 MB gzip) | 4,646,335 B (1.71 MB gzip) |
| budget                       | 3,932,160 B (+4.6%)        | 4,980,736 B (+7.2%)        |

Every other budget of 079 stands as it was.

## Rationale

The page was over both budgets before the flow canvas existed: 3.17 MB of wasm against 2.5 MiB.
No CI workflow runs the perf spec (030 keeps the clock rows out of CI, and the weight row went with
them), and `cargo xtask web` built with debug symbols and skipped `wasm-opt`, so nobody weighed the
shipped page between 079's measurement (2,358,340 B) and this one.

The flow canvas (034's phase 3: the canvas, its cards, inspector, run drawer and the run model)
adds 588,651 B of wasm, 18.6%. What was tried: the release profile already has LTO and one codegen
unit, the wasm profile `opt-level = "z"` and `panic = "abort"`; `wasm-opt -Oz --converge` saves 3
KB. Getting back under 2.5 MiB would mean cutting about 1.14 MB, more than the whole canvas weighs,
so the choice was between dropping the feature and moving the line. A budget the page has broken
for weeks gates nothing; one set over what it ships catches the next jump.

## Consequences

The webview compiles about 0.6 MB more wasm than before the canvas and 1.4 MB more than 079's
measurement. Measured with `launch.e2e.ts` on an M4, release builds, best of three after a
discarded first launch: spawn to first row 377 ms before the canvas and 376 ms with it, 159 and
154 ms of it the page; the 5000-request open 704 and 714 ms; idle memory 292 and 295 MB. WebKit
caches compiled wasm, so the timed launches do not pay for the compile; the discarded first
launches were 387 and 399 ms. No launch budget moved.

The weight row is still gated only where someone runs `cargo xtask perf`. `cargo xtask web` now
builds without debug symbols, so dx runs `wasm-opt` (fetching binaryen when it has none) and every
build weighs what ships; it used to keep them and weigh about 4.5 MB. A wasm panic's stack trace
loses its function names; its message stays. This is reopened by a size pass on the page (the flow wire types' deserialisers alone are
about 220 KB before `wasm-opt`) or by splitting the page so the canvas loads only when a flow tab
opens, either of which should bring the budget back down.
