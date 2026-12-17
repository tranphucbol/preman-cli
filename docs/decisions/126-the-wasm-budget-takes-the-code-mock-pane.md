# 126: The wasm budget takes the code mock pane

Status: Accepted; amends 124 (the wasm budget only)

## Decision

The embedded page's wasm is held to 5 MiB (5,242,880 B), in place of the 4.5 MiB that
[121](121-the-editors-suggest-what-the-engine-knows.md) set and
[124](124-the-page-budget-takes-the-mock-pane.md) kept. It is the first quarter MiB at least 4% over
the wasm with the code mock pane of [125](125-code-mocks-run-postmans-scripts-in-the-sandbox.md)
(9.2%; 4.75 MiB would be 3.8%), the rule [106](106-the-page-weighs-what-it-carries.md) set, weighed
as `tests/e2e/perf/launch.e2e.ts` weighs it on a release web build. The whole page stays held to
124's 5.5 MiB (5,767,168 B):

| Build                        | wasm                       | whole page                 |
| ---------------------------- | -------------------------- | -------------------------- |
| `7ff6c612`, the example pane | 4,568,237 B (1.73 MB gzip) | 5,514,263 B (2.03 MB gzip) |
| with the code mock pane      | 4,799,392 B (1.80 MB gzip) | 5,745,815 B (2.10 MB gzip) |
| budget                       | 5,242,880 B (+9.2%)        | 5,767,168 B (+0.4%), kept  |

Every other budget of 079, 106, 121 and 124 stands as it was.

## Rationale

The code mock pane is the page's own code: the Mocks section of the sidebar, the pane with its
scenario bar and script editor, the Log, State and Endpoints views, the call's Log side and the
serde code for the code mock calls and pushes. No dependency was added for it. It adds 231,155 B
of wasm (+5.1%), 80,800 B past 124's line.

The other way was a smaller pane: dropping the Log and Endpoints views and the State view's JSON
editor would have saved about 80 KB and kept the line. Those views are what makes a script mock
readable without a terminal, and Postman shows the same three, so the line moves instead, as it
did in 111, 121 and 124.

Only the broken line moves. The whole page holds, 21,353 B under 5.5 MiB, and 106 does not redraw a
line that still holds.

## Consequences

- The wasm has 443,488 B before it reopens this; the whole page has 21,353 B, so the next page
  feature of any weight meets the whole-page line first, and it will be a record of its own.
- The webview compiles 231 KB more wasm than with the example pane alone.
- `docs/performance.md` and the perf spec's constant follow; no CI workflow runs the weight row,
  so it stays a local check, as 106 found.
