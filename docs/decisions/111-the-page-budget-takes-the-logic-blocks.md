# 111: The page's size budget takes the logic blocks

Status: Accepted; amends 106 (the two size budgets only); its two budgets are raised by
[117](117-the-editors-suggest-what-the-engine-knows.md)

## Decision

The embedded page is held to 4 MiB of wasm (4,194,304 B) and 5 MiB in all, wasm, JavaScript, CSS
and HTML (5,242,880 B), in place of 106's 3.75 and 4.75 MiB. 106's rule sets them: each is the
first quarter MiB at least 4% over the page with the logic and loop blocks (4.6% for the wasm, 6.4%
for the whole page), weighed as `tests/e2e/perf/launch.e2e.ts` weighs it on a release web build:

| Build                                    | wasm                       | whole page                 |
| ---------------------------------------- | -------------------------- | -------------------------- |
| 106's measurement, the canvas alone      | 3,757,805 B (1.43 MB gzip) | 4,646,335 B (1.71 MB gzip) |
| `aa43c09`, flows before the logic blocks | 3,926,398 B (1.49 MB gzip) | 4,816,278 B (1.78 MB gzip) |
| with the logic and loop blocks           | 4,011,307 B (1.53 MB gzip) | 4,928,317 B (1.82 MB gzip) |
| budget                                   | 4,194,304 B (+4.6%)        | 5,242,880 B (+6.4%)        |

Every other budget of 079 and 106 stands as it was.

## Rationale

106 left 174,355 B of wasm headroom. The rest of the flows work used 168,593 B of it before any
logic block existed, so `aa43c09` sat 5,762 B under the line. The logic and loop blocks add 84,909 B
of wasm (2.2%) and 112,039 B in all: the code box, the language picker, the condition cases, the
schema field, the pass picker, the folded log passes and the loop lanes, and the serde code for the
new descriptor and event fields. The page's dependencies are the same crates at `aa43c09` and after;
the growth is the page's own code. The TypeScript and FQL engines run in the engine process, not
the page, and the FQL grammar lives in the CodeMirror island's JavaScript.

The page is 79 KB over. No size pass was tried with the blocks: 106 found the build settings
already at their smallest, the shipped wasm carries no names to find the heavy functions by, and
106 named the way back down, a lazily loaded canvas, which is work of its own rather than a side
task of the blocks. A line broken by 2% gates nothing; one
reset over what ships catches the next jump.

## Consequences

The webview compiles 85 KB more wasm than at `aa43c09` and 254 KB more than 106 measured. On an M4,
release builds, `cargo xtask perf`: spawn to first row best 390 ms (106: 376 ms), 174 ms of it the
page (106: 154 ms); the 5000-request open best 737 ms (106: 714 ms); idle memory 299 MB (106: 295
MB). No launch budget moved, and those numbers come from a single run on a loaded machine.

The weight row is still gated only where someone runs `cargo xtask perf`. A lazily loaded canvas,
or a size pass on the flow wire types' deserialisers, reopens this and should bring both budgets
down.
