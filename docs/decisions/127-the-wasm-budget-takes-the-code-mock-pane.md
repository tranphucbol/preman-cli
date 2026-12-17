# 127: The page budgets take the code mock pane

Status: Accepted; amends 125 (the wasm and whole-page budgets)

## Decision

The embedded page's wasm is held to 5 MiB (5,242,880 B), in place of the 4.5 MiB that
[121](121-the-editors-suggest-what-the-engine-knows.md) set and
[125](125-the-page-budget-takes-the-mock-pane.md) kept, and the whole page to 5.75 MiB
(6,029,312 B), in place of 125's 5.5 MiB. Each is the first quarter MiB at least 4% over the page
with the code mock pane of [126](126-code-mocks-run-postmans-scripts-in-the-sandbox.md), the rule
[106](106-the-page-weighs-what-it-carries.md) set, weighed as `tests/e2e/perf/launch.e2e.ts` weighs
it on a release web build:

| Build                                | wasm                       | whole page                 |
| ------------------------------------ | -------------------------- | -------------------------- |
| `7ff6c612`, the example pane         | 4,568,237 B (1.73 MB gzip) | 5,514,263 B (2.03 MB gzip) |
| with the code mock pane              | 4,799,392 B (1.80 MB gzip) | 5,745,815 B (2.10 MB gzip) |
| on `41f530df`, after the Kafka merge | 4,822,183 B (1.80 MB gzip) | 5,768,606 B (2.11 MB gzip) |
| budget                               | 5,242,880 B (+8.7%)        | 6,029,312 B (+4.5%)        |

Every other budget of 079, 106, 121 and 125 stands as it was.

## Rationale

The code mock pane is the page's own code: the Mocks section of the sidebar, the pane with its
scenario bar and script editor, the Log, State and Endpoints views, the call's Log side and the
serde code for the code mock calls and pushes. No dependency was added for it. It adds 231,155 B
of wasm (+5.1%), 80,800 B past 125's wasm line, so that line moves: 4.75 MiB would sit 3.8% over
the wasm, under 106's 4%.

The whole page first held, 21,353 B under 5.5 MiB. Then the Kafka work (record 124) merged into
`main` while this branch waited, and the rebase onto it added 22,791 B of wasm, which put the whole
page 1,438 B over 5.5 MiB. 5.75 MiB is the first quarter MiB at least 4% over it.

The other way was a smaller pane: dropping the Log and Endpoints views and the State view's JSON
editor would have saved about 80 KB and kept both lines, and cutting a few KB would have kept the
whole page alone, with nothing left for the next feature. Those views are what makes a script mock
readable without a terminal, and Postman shows the same three. The user chose to ship the pane as
it is and move both lines, as 111, 121 and 125 did.

## Consequences

- The wasm has 420,697 B before it reopens this, and the whole page 260,706 B.
- The webview compiles 231 KB more wasm than with the example pane alone.
- `docs/performance.md` and the perf spec's constants follow; no CI workflow runs the weight row,
  so it stays a local check, as 106 found.
