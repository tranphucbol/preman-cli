# 130: The page budget takes gRPC streams

Status: Proposed; amends 127 (the whole-page budget)

## Decision

The whole embedded page is held to 6.25 MiB (6,553,600 B), in place of the 5.75 MiB that
[127](127-the-wasm-budget-takes-the-code-mock-pane.md) set. It is the first quarter MiB at least 4%
over the page with gRPC streams in the window, the rule
[106](106-the-page-weighs-what-it-carries.md) set, weighed as `tests/e2e/perf/launch.e2e.ts` weighs
it on a release web build:

| Build                                | wasm                       | whole page                 |
| ------------------------------------ | -------------------------- | -------------------------- |
| `445656aa`, `main` before the branch | 5,101,200 B (1.91 MB gzip) | 6,048,429 B (2.22 MB gzip) |
| with streams in the window           | 5,113,260 B (1.91 MB gzip) | 6,060,490 B (2.22 MB gzip) |
| budget                               | 5,242,880 B (+2.5%)        | 6,553,600 B (+8.1%)        |

The wasm line holds at 5 MiB and stays. Every other budget of 079, 106, 121, 125 and 127 stands as
it was.

## Rationale

The page crossed 127's line before this work touched it. The commits that merged into `main` after
the Kafka panes were last weighed (`781d7f14`), the request-kind submenu among them, put `main` at
6,048,429 B, 19,117 B over 5.75 MiB. The branch's first phases change no page code, so they
weigh the same.

The window's part of gRPC streaming adds 12,060 B of wasm (+0.24%) and 12,061 B in all: the method
picker's stream kinds, the stream viewer's sent and received rows, the Message toolbar's Send
message and End streaming, and the serde code for the two new engine calls. No dependency was
added for it, and the stream viewer is the one record 052 already put on the page.

6 MiB would sit 3.8% over the page, under 106's 4%, so the line moves half a MiB, as 121 and 127
moved theirs. The other way was to win back the 31 KB elsewhere before shipping streams. Nothing in
this work is that large, and finding it in someone else's pane is its own piece of work, not a
condition of this one.

## Consequences

- The whole page has 493,110 B before it reopens this, and the wasm 129,620 B.
- The wasm line is now the nearer one: 2.5% over the page, under 106's 4%. The next feature that
  adds wasm is likely to reopen it.
- `docs/performance.md` and the perf spec's constants follow; no CI workflow runs the weight row,
  so it stays a local check, as 106 found.
