# preman performance

The desktop app has a performance budget, and it is asserted rather than hoped. This file is the
contract: the numbers, what each one actually measures, and where it fails when it fails
([decision 016](decisions/016-the-performance-budget-is-asserted.md),
[record 079](decisions/079-the-budget-is-measured-on-the-rust-app.md)).

The CLI has no budget. It runs one selector and exits, and the thing a user waits for is the
network. Everything here is about the app (`apps/desktop`, with the page in `apps/web`), plus the
engine and page functions it leans on hardest.

## Running the gate

```sh
cargo test --release -p preman-api --test perf     # build_catalog and the warm switch
cargo test --release -p preman-web perf            # the console merge and the sidebar filter
cargo test --release -p preman-flow --test perf    # a 10000-item loop
cargo test --release -p preman-mock --test perf    # the mock's route table and matcher
cargo test --release -p preman-mock-js --test perf # a code mock's start, call and pm.state
cargo xtask e2e sample                             # the in-page rows, with the default suite
cargo xtask perf                                   # launch, the 5000-request open, memory, weight
```

The cargo suites skip their clock cases in a debug build, which measures the optimiser's
absence, and under `PREMAN_SKIP_PERF=1`. Each case takes the best of three runs after a discarded
first: the minimum is the least noisy estimate of the work, and the first attempt pays for a cold
page cache.

`tests/e2e/specs/perf.e2e.ts` and `editor-perf.e2e.ts` run with the default WebdriverIO suite,
against the sample catalog.

`cargo xtask perf` builds the e2e binary as a release build (a debug build's numbers say nothing
about the shipped one) and runs `tests/e2e/wdio.perf.conf.ts` with `PREMAN_TAURI_APP=1` and
`PREMAN_PERF=1`. It launches the app several times and writes five thousand request files, so it
is a minute rather than a second, and it is not part of `cargo xtask e2e`.

`ci.yml` sets `PREMAN_SKIP_PERF=1`: a two-core shared runner cannot hold a row whose headroom is a
quarter of its budget ([decision 030](decisions/030-ci-asserts-everything-but-the-clock.md)). The
gate is therefore yours to run. CI will not catch a regression in it.

## The budget

Measured on an M4, release builds.

| Row                                        | Budget          | Measured                     | Asserted in                           |
| ------------------------------------------ | --------------- | ---------------------------- | ------------------------------------- |
| spawn to first row, committed fixture      | ≤ 1200ms\*      | best 867-879ms, worst 1250ms | `tests/e2e/perf/launch.e2e.ts`        |
| the page's share of that                   | ≤ 800ms         | 629-696ms                    | `tests/e2e/perf/launch.e2e.ts`        |
| spawn to first row, 5000 requests          | ≤ 4000ms        | 1480-1810ms                  | `tests/e2e/perf/launch.e2e.ts`        |
| 5600-node catalog arriving to first row    | ≤ 4000ms        | 24ms                         | `tests/e2e/specs/perf.e2e.ts`         |
| `build_catalog`, 43 requests               | ≤ 50ms          | 2.7ms                        | `crates/preman-api/tests/perf.rs`     |
| a For over 10000 items through Evaluate    | < 5s            | 1.36-1.59s                   | `crates/preman-flow/tests/perf.rs`    |
| `build_catalog`, 1000 requests             | ≤ 400ms         | 84ms                         | `crates/preman-api/tests/perf.rs`     |
| workspace switch, engine already warm      | ≤ 100ms         | 0.3ms                        | `crates/preman-api/tests/perf.rs`     |
| proto health, cold, 1000 requests          | ≤ 400ms         | 84ms                         | `crates/preman-api/tests/perf.rs`     |
| proto health, cache already warm           | ≤ 50ms          | 1.2ms                        | `crates/preman-api/tests/perf.rs`     |
| a message editor's field list, Echo        | ≤ 50ms          | 0.16ms                       | `crates/preman-api/tests/perf.rs`     |
| an editor's check, 256KiB json body        | ≤ 50ms          | 2.1ms                        | `crates/preman-api/tests/perf.rs`     |
| an editor's check, 64KiB script            | ≤ 50ms          | 4.5ms                        | `crates/preman-api/tests/perf.rs`     |
| mock routes built, 1000 saved examples     | ≤ 100ms         | 79-88ms                      | `crates/preman-mock/tests/perf.rs`    |
| a call matched against 1000 routes, p50    | ≤ 50µs          | 4.5µs                        | `crates/preman-mock/tests/perf.rs`    |
| console merge, 5000 rows in each of three  | ≤ 10ms          | 2.5ms                        | `apps/web/src/model/perf.rs`          |
| a code mock started, 64KiB script          | ≤ 50ms          | 6.2ms                        | `crates/preman-mock-js/tests/perf.rs` |
| a code mock's trivial call, p50            | ≤ 1ms           | 0.12ms                       | `crates/preman-mock-js/tests/perf.rs` |
| a code mock's `pm.state` operation, p50    | ≤ 50µs          | 1.1µs                        | `crates/preman-mock-js/tests/perf.rs` |
| 5000 code mock log lines merged            | ≤ 10ms          | 0.6ms                        | `apps/web/src/model/perf.rs`          |
| 5000 mock calls merged into the pane       | ≤ 10ms          | 3.3ms                        | `apps/web/src/model/perf.rs`          |
| sidebar name filter, 1000 requests         | ≤ 4ms           | 0.2ms                        | `apps/web/src/model/perf.rs`          |
| a field's suggestions, 1000 names ranked   | ≤ 4ms           | 0.05ms                       | `apps/web/src/model/perf.rs`          |
| a 20000-event flow run opened and replayed | ≤ 100ms         | 12ms                         | `apps/web/src/model/perf.rs`          |
| a 200000-event flow run opened             | ≤ 250ms         | 59ms                         | `apps/web/src/model/perf.rs`          |
| a 200000-event flow run scrubbed halfway   | ≤ 25ms          | 3ms                          | `apps/web/src/model/perf.rs`          |
| a 200-node flow laid out, one drag step    | ≤ 8ms           | 3ms                          | `apps/web/src/model/perf.rs`          |
| sidebar filter in the page, 5600 nodes     | < 64ms, best    | within                       | `tests/e2e/specs/perf.e2e.ts`         |
| sidebar scroll, 5600 nodes                 | no frame > 32ms | median 17, worst 26ms        | `tests/e2e/specs/perf.e2e.ts`         |
| tab switch, p50                            | ≤ 16ms          | within                       | `tests/e2e/specs/editor-perf.e2e.ts`  |
| keystroke in the message editor, p50       | ≤ 8ms           | within                       | `tests/e2e/specs/editor-perf.e2e.ts`  |
| keystroke with the variable list open, p50 | ≤ 8ms           | within                       | `tests/e2e/specs/editor-perf.e2e.ts`  |
| longest task in any of those               | ≤ 50ms          | within                       | `tests/e2e/specs/editor-perf.e2e.ts`  |
| a 5MiB response, click to its first window | < 1000ms        | within                       | `tests/e2e/specs/editor-perf.e2e.ts`  |
| total idle RSS, every process of the app   | ≤ 350MB\*\*     | 188-267MB in five processes  | `tests/e2e/perf/launch.e2e.ts`        |
| the embedded page's wasm                   | ≤ 5MiB†         | 5,113,260B (1.91MB gzip)     | `tests/e2e/perf/launch.e2e.ts`        |
| the whole embedded page                    | ≤ 6.25MiB†      | 6,060,490B (2.22MB gzip)     | `tests/e2e/perf/launch.e2e.ts`        |
| theme switch                               | ≤ 16ms          | not asserted\*\*\*           |                                       |
| density switch                             | ≤ 50ms          | not asserted\*\*\*           |                                       |
| resource sampling, Resources tab shut      | zero reads      | not asserted\*\*\*           |                                       |
| send to first response paint, above net    | ≤ 30ms          | not asserted\*\*\*           |                                       |
| a 200-node flow panned, frames             | 60 fps          | not asserted\*\*\*           |                                       |

\* The app runs no code of its own before its page, so the clock starts at spawn and also pays for
the process, the webview and the engine coming up: about 270ms before the page's `timeOrigin`. The
TypeScript app's budget was 800ms from its main process's `timeOrigin`; from spawn that row is not
met. The gate sits over the measured value, so it catches a regression without claiming the row,
and the page's own share is held to the 800.

\*\* Resident pages per process: the shell, the engine it spawns, and on macOS the WKWebView helpers
launchd starts for it (WebContent 55-79, GPU 22-30, Networking 9-14MB), told from other apps' by
being new since the spawn. Linux's WebKitGTK helpers are the shell's children. Windows is not
measured: WebView2's processes are not visible to `ps`. The row is read with the mock server
stopped: no listener and no thread exist until one starts, and a running mock adds one thread and
keeps its workspace's engine from being reaped ([record 122](decisions/122-one-local-listener-mocks-and-captures.md)).

\*\*\* Rows of the budget with no test behind them yet, said so as decision 016 requires. The
theme and density switches write every token in one frame (`apps/web/src/style.rs`). The resource
sampler in `apps/desktop/src/resources.rs` holds a thread only between `watch(true)` and
`watch(false)` ([decision 040](decisions/040-the-app-measures-itself-only-while-watched.md)), but
no test counts its reads. Send to first paint was never asserted. A flow pans by rewriting one
transform on the layer that holds every node and the one SVG of edges
(`apps/web/src/flow_canvas.rs`), so a pan re-lays nothing out; a drag lays the flow out again only
when a card lands on a new grid step, and that layout is the cargo row above. The frames themselves
are still not timed in a window.

† Raised with the flow canvas, 2026-12-06
([decision 106](decisions/106-the-page-weighs-what-it-carries.md)). Before it, at `64e7452`, the
page weighed 3,169,154B of wasm (1.20MB gzip) and 4,052,352B in all (1.48MB gzip), already over
the 2.5MiB and 3.5MiB this table held; the canvas adds 588,651B of wasm (+18.6%). Raised again
with the flow's logic and loop blocks, 2026-12-07
([decision 111](decisions/111-the-page-budget-takes-the-logic-blocks.md)), from 3.75MiB and
4.75MiB: the flows work before them weighed 3,926,398B of wasm, and they add 84,909B (+2.2%).
Raised a third time with the editors' suggestions, 2026-12-12
([decision 121](decisions/121-the-editors-suggest-what-the-engine-knows.md)), from 4MiB and 5MiB:
the page before them, at `871f8ed`, weighed 4,215,342B of wasm, already over 4MiB, and 5,133,807B
in all, and they add 92,957B of wasm (+2.2%) and 113,729B in all. The wasm line moves half a MiB,
because 4.25MiB would sit less than 4% over the page. The whole page raised a fourth time with
the mock server's pane, 2026-12-14
([decision 125](decisions/125-the-page-budget-takes-the-mock-pane.md)), from 5.25MiB: the page
before it, at `5085764`, weighed 4,342,722B of wasm and 5,288,561B in all, and the pane adds
225,515B of wasm (+5.2%) and 225,702B in all, 9,239B over 5.25MiB. The wasm line holds, with
150,355B left, and stays. The wasm line raised a fifth time with the code mock pane, 2026-12-17
([decision 127](decisions/127-the-wasm-budget-takes-the-code-mock-pane.md)), from 4.5MiB: the
page before it, at `7ff6c612`, weighed 4,568,237B of wasm, and the pane adds 231,155B of wasm
(+5.1%), 80,800B over 4.5MiB. The wasm line moves half a MiB, because 4.75MiB would sit less than
4% over the page. The whole page held, with 21,353B left, until the Kafka merge (`41f530df`) added
22,791B of wasm and put it 1,438B over 5.5MiB; it raised a fifth time in the same decision, to
5.75MiB, the first quarter MiB at least 4% over 5,768,606B. Kafka's producer and consumer panes
then added 166,822B of wasm and 167,635B in all, 2026-12-17, and both lines held: 253,875B left
under the wasm line and 93,071B under the whole page. The whole page raised a sixth time with gRPC
streams in the window, 2026-12-19
([decision 130](decisions/130-the-page-budget-takes-grpc-streams.md)), from 5.75MiB: `main` at
`445656aa` already weighed 5,101,200B of wasm and 6,048,429B in all, 19,117B over the line, and the
streams add 12,060B of wasm (+0.24%) and 12,061B in all. The line moves half a MiB, because 6MiB
would sit less than 4% over the page. The wasm line holds, with 129,620B left, and stays.

The mock's route table has no row for a workspace with no examples, which is the common case: a
request without a `.resources` folder of examples costs one `stat`. The 1000-example row reads a
folder and a file per request, on up to eight threads as the catalog does.

The method picker's scan for protos a workspace has not declared has no row on purpose: it runs
only when the workspace declares none, once per proto cache (a write to the specs drops it), and
`find_proto_files` in `crates/preman-api/src/specs.rs` stops at 20 files, eight levels or 5000
directory entries, whichever comes first. Its cost is bounded by those constants, not by the size
of the checkout.

## How each number is read

**Launch.** `launch.e2e.ts` starts the release binary itself, discards the first launch and times
three more, from spawn to the first sidebar row the page reports painting. The page's share is the
same moment read against the page's own `timeOrigin`. Where the page's 630ms goes (compiling 3.8MB
of wasm, the engine's first catalog) has not been taken apart.

**The 5000-request open.** `tests/support/big-workspace.ts` writes the workspace, and the app is
launched against it. This row cannot discard its first launch: a second would find the engine warm
and measure the switch row instead. The catalog reads request headers on up to eight threads and
raises the first error in the order a sequential walk would; that took 5000 requests from
760-1180ms to 230-280ms, since opening a file costs about 150µs and dominates the build.

**The function rows.** `crates/preman-api/tests/perf.rs` builds the same workspace file for file
(its `big` module mirrors `big-workspace.ts`), and times `build_catalog` and a switch to an engine
that already holds a catalog. It also declares the one proto its gRPC half reads and asks the
Protos pane's health of it: cold compiles the proto and reads every gRPC request for its schema
location, warm is the pane opened again with nothing changed, which re-stats the files and reads
none. The two check rows time `check_text` on what an editor asks about at each idle commit: a
256KiB `json` body of fields carrying `{{tokens}}`, the editor's masking limit, so the template mask,
the comment mask and the parse each walk every byte; and a 64KiB script parsed as QuickJS parses
it, wrapped as the sandbox wraps it. `apps/web/src/model/perf.rs` merges the three console streams at
`CONSOLE_MAX_LINES` each and filters a 1000-request tree by one character, so nearly every name
matches and every node pays for its chain. The page runs these as wasm, which is slower than the
host: these gate the algorithm, and the e2e rows gate the page.

**The sidebar.** `perf.e2e.ts` opens the sample engine's 5600-node catalog (5000 requests, 500
folders, 100 collections, from `crates/preman-protocol/src/sample.rs`), scrolls it for 180 frames
and fails on any gap between animation frames over 32ms, after discarding the first five. It also
asserts that no more than 200 rows are mounted at once, which is what keeps the scroll cheap.

**Tab switch and keystroke.** `editor-perf.e2e.ts` measures blocking time attributed to the
interaction that caused it, over ten switches and one keystroke per character of a sentence. The
budget holds at the median and the longest single task is held to 50ms, as
[decision 017](decisions/017-interaction-budgets-measure-blocking-at-the-median.md) reads them.
The sentence has no `{{`, so that row keeps measuring the plain path. A second keystroke row types
`{{` and then a prefix of the sample engine's names (`sample::variables`, 200 keys over three
layers), so every key filters an open list drawing its cap of rows; it is held to the same median
and the same 50ms. [Record 025](decisions/025-variable-resolution-stays-in-the-engine.md) found a linter
installed in every editor cost 78.5ms, which is why the list is installed only once an editor has
something to offer ([record 121](decisions/121-the-editors-suggest-what-the-engine-knows.md)).

**Weight.** The wasm and the whole page are weighed in `target/dx/preman-web/release/web/public`,
the build the shell embeds. `cargo xtask web` builds it without debug symbols, so dx runs
`wasm-opt` over it with the binaryen it downloads; a plain `dx build --release` keeps the symbols,
skips `wasm-opt` and weighs about 4.5MB of wasm.

## What it weighs

macOS arm64, `cargo xtask desktop package` (the shipped build, fat LTO, stripped; not gated, since
the gate builds no bundle):

| Artifact                   | Size                  |
| -------------------------- | --------------------- |
| `preman.app`               | 18.13MiB              |
| DMG                        | 10,446,748B (9.96MiB) |
| shell binary               | 17,523,696B           |
| bundled google protos (61) | 452KB, in Resources   |

The CLI (`apps/cli`) is built the same way: fat LTO, one codegen unit, stripped, which takes the
binary from 17.9 to 12.0MB for 33s more of a clean release build (thin LTO stops at 13.0MB).
`preman list` takes about 8ms either way.

## Where the fixtures come from

`tests/support/big-workspace.ts` — `writeBigWorkspace(n)` writes an n-request workspace into a temp
directory and returns `{root, requests, nodes, cleanup}`. Ten requests per folder, five folders per
collection, alternating gRPC and HTTP, each request carrying a realistic message, metadata and two
scripts. `crates/preman-api/tests/perf.rs` and `crates/preman-protocol/src/sample.rs` repeat its
shape constant for constant, so every suite times the same workspace.

It reads every file back before it returns. That looks like waste and is not: the first read of a
just-written tree costs seconds where the second costs a fraction of one, and a generator that
leaves that bill unpaid hands it to whichever case reads first.

Generated rather than committed: a thousand YAML files in `tests/fixtures/` would make every
`git status` in this repository slower for one test.

## The TypeScript app's numbers

The Electron app was held to the same table, with an 800ms cold start, a 450MB idle-memory gate
and its own instruments (decisions 027 and 029, superseded by record 079). How it met them — the
engine forked at launch, the send path loaded on demand, faker's barrel import replaced — is in
this file's history before the port and in [the migration archive](migration/README.md).
