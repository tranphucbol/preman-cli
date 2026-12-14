# 124: The page budget takes the mock server's pane

Status: Accepted; amends 121 (the whole-page budget only)

## Decision

The embedded page is held to 5.5 MiB in all, wasm, JavaScript, CSS and HTML (5,767,168 B), in
place of the 5.25 MiB that [121](121-the-editors-suggest-what-the-engine-knows.md) set. It is the
first quarter MiB at least 4% over the page with the mock server's pane (4.6%), the rule
[106](106-the-page-weighs-what-it-carries.md) set, weighed as `tests/e2e/perf/launch.e2e.ts`
weighs it on a release web build. The wasm stays held to 121's 4.5 MiB (4,718,592 B):

| Build                      | wasm                       | whole page                 |
| -------------------------- | -------------------------- | -------------------------- |
| `5085764`, before the pane | 4,342,722 B (1.64 MB gzip) | 5,288,561 B                |
| with the pane              | 4,568,237 B (1.73 MB gzip) | 5,514,263 B (2.03 MB gzip) |
| budget                     | 4,718,592 B (+3.3%), kept  | 5,767,168 B (+4.6%)        |

Every other budget of 079, 106 and 121 stands as it was.

## Rationale

[122](122-one-local-listener-mocks-and-captures.md) measured its pane at 226,152 B and fitted
under 121's line with 31,336 B to spare, on a main that ended at `60c52c06`. The lint work merged
before it ([123](123-lint-checks-what-the-runner-parses-and-the-editor-asks.md)) added 41,025 B to
the page, 34,423 B of it wasm, and the pane on top of that put the whole page 9,239 B over the line.

The pane is the page's own code: the calls list, the call's detail, the routes table, the Save as
example form and the serde code for the captured call. No dependency was added for it. Getting
back under would mean dropping a view the record chose, so the line moves, as it did in 111 and 121.

Only the broken line moves. The wasm sits 150,355 B (3.3%) under its line. 106's 4% asks for a
margin over what ships when a line is drawn again, and it does not redraw a line that still holds:
moving it would have the next jump of wasm gated by nothing for a quarter MiB more.

## Consequences

- The whole page has 252,905 B before it reopens this; the wasm has 150,355 B, so the next page
  feature of any weight meets the wasm line first.
- The webview compiles 226 KB more wasm than at `5085764`.
- `docs/performance.md` and the perf spec's constant follow; no CI workflow runs the weight row,
  so it stays a local check, as 106 found.
