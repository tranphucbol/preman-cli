# Decisions for the Rust migration

> Archived. These were the migration's decisions while the TypeScript and the Rust lived side by
> side. The ones that still govern the code are restated, condensed, as the repository's own records
> [064 to 082 in `docs/decisions/`](../decisions/README.md); each cites the ADR numbers here it came
> from. Paths are the names of their day ([README.md](README.md)).

The source of truth for the whole-app port. One ADR per decision, numbered in order, never
renumbered; a changed decision gets a new ADR that supersedes the old one. The repo-wide ADRs in
`docs/decisions/` still hold for the TypeScript app; ADR 062 there covers the single-function
ports shipped before this migration.

## ADR-001: Port the whole app, UI included

Status: accepted (2026-11-28)
Context: `rust-anything analyze --whole-app` finds 252 source files (36.8k lines) in 45 units: 30
ready, 11 caution, 4 keep. The keep units are the React renderer (`renderer/`, `panes/`,
`stores/`, `ui/`, about 13k lines), which the tool would leave in TypeScript.
Decision: everything becomes Rust: `packages/core`, `packages/cli` and `packages/desktop`,
including the renderer. The original stays in the repo as reference until the cutover.
Consequences: the renderer needs a Rust UI framework and an editor strategy (round 2). The keep
units are not ported unit by unit with `record`/`diff`: they are rebuilt, and proved by the
desktop app tests instead of recorded cases.

## ADR-002: Tauri 2 is the desktop shell

Status: accepted (2026-11-28)
Context: the Electron app is three processes (main, preload, one engine utility process per
workspace) plus the renderer, which reaches the engine only through
`packages/desktop/src/engine/protocol.ts`.
Decision: the desktop app is a Tauri 2 app. Electron main, preload and the engine process become
Rust inside it.
Consequences: the app ships on the system webview (WKWebView, WebView2, WebKitGTK), so CSS and
behavior must be checked per platform. The self-updater (`main/update/`, ADR 054) and the
Playwright harness (`test/app/`) need replacements; see `research/desktop-ui.md`.

## ADR-003: Same bytes, except error text from libraries

Status: accepted (2026-11-28)
Context: `yaml`, `zod`, `@grpc/grpc-js` and Node's TLS word their errors in ways no Rust crate
reproduces.
Decision: stdout, exit codes, JSON and JUnit reports and every file the app writes must match
the original byte for byte. Error and warning text may differ where it comes from a library
(YAML syntax, schema validation, TLS, gRPC status details). Each such difference is listed in
this file as it is found, and preman's own messages (`PremanError` text, `details[]`, hints) stay
identical.
Consequences: app cases normalize library error text only, never preman's own text.

## ADR-004: Keep every external contract

Status: accepted (2026-11-28)
Decision: the Rust app reads and writes the same workspace files (`.postman/`, `postman/`), takes
the same CLI flags and environment variables (`PREMAN_*`), keeps exit codes 0-4 and their
worst-outcome rule, the report formats, and the desktop's saved app data (workspaces, tabs,
drafts, window bounds), which it migrates in place on first launch.
Consequences: the desktop data directory and file format are recorded as cases too.

## ADR-005: npm with one package per platform

Status: accepted (2026-11-28)
Decision: `npm i -g preman` keeps working. `preman` becomes a small launcher package with one
optional dependency per platform holding the binary (the esbuild layout); the binaries are also
attached to the GitHub release.
Consequences: `release.yml` builds the binary per target and publishes the platform packages
before `preman`.

## ADR-006: Stop after each wave

Status: accepted (2026-11-28)
Decision: after each wave of `MAP.md` I stop and report gate and replay results, the fallback
rate and what is left, and wait for the go-ahead.
Amendment (2026-11-28, the user): "You do all remaining phase, only stop when all phase done". From
the cli-hand-lift merge on, the orchestrator runs every remaining round without stopping, settles
open questions itself (recommended, non-door-closing option, recorded here), and reports once when
Phase D is done. Steps only the user may take (publish, push, tag) still go to `cutover.sh`.

## ADR-007: Switch at once

Status: accepted (2026-11-28)
Decision: no side-by-side beta. After the lift passes, one release replaces the TypeScript CLI and
the Electron app.
Consequences: the lift's replay and the desktop tests are the only gate before users get it, so
both must be complete; `rust/cutover.sh` walks the release.

## ADR-008: Work on the `rust-migration` branch

Status: accepted (2026-11-28)
Decision: all migration work happens on the `rust-migration` branch, which starts from `main`
with the uncommitted `readRequestHeader` port (ADR 062).

## ADR-009: pm scripts run in rquickjs

Status: accepted (2026-11-28)
Context: user scripts are JavaScript and `require` 12 sandbox modules; a Rust app must embed an
engine. See `research/script-engine.md`.
Decision: rquickjs (QuickJS-ng). The `pm` shim stays JavaScript, transpiled from today's
TypeScript; the 12 modules are bundled as browser builds; Rust supplies the host hooks (variables,
cookies, console, tests, async `sendRequest`, timers, the event loop with a deadline and memory
cap, the missing web globals) and maps errors to `PremanError`.
Consequences: no `Intl`, so `toLocaleString` and locale `Date` output differ (ADR-036 adds an
en-US shim); engine error and
stack text differ (ADR-003 covers them). macOS arm64 and Windows must build and pass in CI before
the scripts unit is gated; if Windows MSVC fails, ship the Windows GNU build.

## ADR-010: Fix the two sandbox bugs

Status: accepted (2026-11-28)
Context: today's `node:vm` sandbox mixes Node's realm with the script's, so `[] instanceof Array`
is false inside scripts, and a loop after an `await` cannot be stopped and hangs the process.
Decision: the Rust sandbox has one realm, so `instanceof` works, and its deadline stops any
script, before or after an `await`. (ADR-036 later gave each script a fresh realm beside a module
realm; `instanceof` still works across them.)
Consequences: recorded cases that show the old behavior become `known-diffs.jsonl` entries, each
citing this ADR.

## ADR-011: gRPC with protox, prost-reflect, tonic and rustls; HTTP with hyper

Status: accepted (2026-11-28)
Context: see `research/grpc-and-http.md`.
Decision: protox compiles `.proto` at run time with a custom resolver (built-ins last, ADR 045),
prost-reflect holds descriptors and encodes, tonic calls through a hand-written codec over
`Grpc::streaming`, TLS is rustls on `webpki-roots` with a custom verifier for `-k`. HTTP is hyper,
with redirects, cookies, decompression, charset, header merging, multipart and SSE ported from
today's code. The protobuf JSON conversion in both directions is a hand port of protobufjs's
converter with proto-loader's options.
Consequences: a lot of hand-written code; the libraries' own JSON mapping is never used.
Amendment (2026-11-28, wave 3c): HTTP is a hand-written HTTP/1.1 client on tokio, tokio-rustls and
httparse, not hyper's client: hyper cannot send the header casing and order the user wrote, Node's
own added `Host`/`Connection`/`Content-Length: 0`, keep the raw reason phrase and latin1 header
bytes, or report a cut-off body as `aborted`. A wire test replays the bytes Node 22 sent. No
connection reuse yet: the runner (wave 5) will own a keep-alive pool. TLS config is built in
`core-tls-rustls-rs` (`client_config`), shared with gRPC in wave 4.
Amendment (2026-11-28, wave 4): gRPC calls go over hyper's HTTP/2 client directly
(`core-grpc-client-rs`), not a tonic `Channel`: tonic adds its own user-agent, merges trailers into
one map and has its own error text, so matching grpc-js needs the raw frames. tonic stays for the
in-process test server only. prost-reflect only reads descriptors; encoding, decoding and both
JSON directions are a hand port of protobufjs 7.6.5 / proto-loader in `core-protobuf-rs`, so the
bytes match. grpc-js quirks are kept (ADR-004): `trailers: {}` on success, a second response
message waits for the deadline, a refused stream retried once, `grpc-message` through `decodeURI`.
The runner (wave 5) uses `SharedChannels` (one connection per target per run), as with the HTTP
keep-alive pool; `GrpcEngine::default()` dials per call like `invoke.ts`. Google protos load from
protox's embedded copies, so loading reads nothing from disk.
Amendment (2026-11-28, wave 5a): implemented. `ConnectionPool` lives in the `core-http-rs` transport
and comes in through `HttpInvokeOptions.pool` (`None` dials per request, as before). A pool belongs
to the tokio runtime that opened its sockets, so `core-runner-rs` owns one per run thread;
`pm.sendRequest` runs on its own thread and does not pool. gRPC uses one `SharedChannels` per run.
Amendment (2026-11-28, wave 5b): the Postman Desktop proxy (`core-postman-rs`) reuses connections
through the same `ConnectionPool`, one per migration. `core-api-rs` scenarios are recorded with
`node --experimental-transform-types` because `api/protos.ts` uses a constructor parameter
property that strip-only mode rejects.

## ADR-012: Keep the wire details we control

Status: accepted (2026-11-28)
Decision: send the same gRPC user-agent (`grpc-node-js/1.14.4`) and keep `grpc_proxy` support.
Accepted differences: connection, deadline and TLS error text, and protox rejecting some malformed
`.proto` files that load today.

## ADR-013: YAML edits change only the edited value

Status: accepted (2026-11-28)
Context: today every edit re-prints the whole file (2-space indent, CRLF to LF, blank lines
collapsed, folding at 80 columns). See `research/yaml-and-schemas.md`.
Decision: edits splice only the edited value and leave the rest of the file as written. This is
an exception to ADR-004. `stringify` (import, convert) still matches the original byte for byte
with a hand-written emitter. zod is replaced by a hand-written checker that keeps its messages.
Consequences: edit cases compare the parsed result, not the bytes; a line goes into `RULES.md`.
Note (2026-11-28, wave 3a): `core-yaml-rs` is the one home of the YAML and zod behaviour (parse
strict and lenient, emit, splice edits, the checker). Stringify is byte-identical at lineWidth 0
only, the one width preman uses. A replaced value loses an explicit tag (`!!int`), and a folded
string is saved as a literal block; both parse to the same value.

## ADR-014: The UI is Dioxus 0.7 in Tauri's webview

Status: accepted (2026-11-28)
Context: see `research/desktop-ui.md`.
Decision: Dioxus 0.7 compiled to wasm in the Tauri 2 webview. Tailwind v4, `app.css` and the 43
generated themes carry over; `apply.ts` becomes Rust. Virtual list, resizable panels and
drag-to-reorder are written against the density tokens. Requests are Tauri commands; runs,
streams and pushes go over Tauri channels; bodies travel as bytes.
Consequences: Dioxus is a git dependency until its components ship on crates.io. The `dx` CLI
must match the `dioxus` crate exactly (0.7.10 at the foundation; 0.7.11 refused to build), the UI
needs the `mounted` feature, and CI installs that `dx` plus Node before any app check, since the
app crate's tests and clippy read the web build (`rust/desktop/scripts/build.sh` orders them).

## ADR-015: CodeMirror 6 stays as a JavaScript island

Status: accepted (2026-11-28)
Decision: the code editor stays CodeMirror 6 (about 1.6k lines of TypeScript, bundled), behind a
small interface the Rust UI calls. The one exception to ADR-001.
Contract (foundation, 2026-11-28): a global script built by Vite exposes
`create(parent, init, emit)` returning `post`/`destroy`; commands set doc, variant, read-only,
unresolved names and focus; events are ready, commit and token click. It lives in
`rust/desktop/web/` and reuses `editorTheme`, `highlight`, `editorKeymap` and `template`.

## ADR-016: One engine process per workspace

Status: accepted (2026-11-28)
Decision: the app starts its own binary as an engine process for each open workspace, as the
Electron utility process does today, so a crash in one workspace leaves the others running.

## ADR-017: Our own updater, in Rust

Status: accepted (2026-11-28)
Decision: port `main/update/` (signed manifest, the four eligibility guards, the detached swap)
to Rust under the rules of repo ADR 054. The Tauri updater plugin is not used.

## ADR-018: Desktop on macOS, Windows and Linux

Status: accepted (2026-11-28)
Decision: the desktop app ships for macOS 14.5+ (today's arm64 DMG), Windows (WebView2) and
Linux (WebKitGTK 2.44+, Ubuntu 24.04+). Details in round 3.
Consequences: CSS and behavior are tested on three webviews; the updater, packaging and signing
need answers per platform.

## ADR-019: WebdriverIO drives the desktop app

Status: accepted (2026-11-28)
Decision: the WebdriverIO Tauri service replaces the Playwright harness in `test/app/`, on all
three platforms.
Notes (foundation, 2026-11-28): the suite is its own npm package in `rust/desktop/e2e/` (its
webdriverio 9 pin would clash at the root, and root configs cover `test/**`), gated by
`PREMAN_TAURI_APP=1`, run with `bun run tauri:test`. The in-page plugin is compiled only into
`e2e` builds. The driver cannot pick an option in WebKit's native select, so tests set the value
and fire `change`. Its TypeScript and the editor island get their own lint and format pass when
CI is wired (root lint ignores `rust/**`).

## ADR-020: New performance budgets for the Tauri app

Status: accepted (2026-11-28)
Decision: the in-page timing budgets stay; memory and startup are measured on the Tauri app and
the new numbers go into `docs/performance.md`.

## ADR-021: README GIFs by screen capture

Status: accepted (2026-11-28)
Decision: `readme:media` records with ffmpeg on the Xvfb Linux box instead of Chromium's capture.

## ADR-022: A repo ADR supersedes ADR 001

Status: accepted (2026-11-28)
Decision: `docs/decisions/` gets a new ADR for the Rust and Tauri app, and `001-electron-not-tauri`
is marked superseded by it. Its argument (the sandbox libraries are the product) is answered by
ADR-009 here.
Consequences: written at the cutover (Phase D), so the repo's docs describe the shipped app.

## ADR-023: Desktop builds for macOS arm64 and x64, Windows x64, Linux x64

Status: accepted (2026-11-28)
Decision: four desktop builds: macOS arm64 and x64 DMGs, a Windows x64 installer, Linux x64.
Windows and Linux arm64 can be added later.

## ADR-024: Linux ships as AppImage and .deb

Status: accepted (2026-11-28)

## ADR-025: The updater runs on macOS, Windows and AppImage

Status: accepted (2026-11-28)
Decision: the Rust updater (ADR-017) uses the same signed manifest on macOS, Windows and AppImage.
A `.deb` install never replaces itself: the app only says a new version exists and links the
release.

## ADR-026: The Windows build is unsigned

Status: accepted (2026-11-28)
Decision: no Windows code-signing certificate, as macOS is ad-hoc signed today. SmartScreen warns on
first install; updates stay protected by our own manifest signature (repo ADR 054).

## ADR-027: Five CLI targets on npm

Status: accepted (2026-11-28)
Decision: the CLI binary ships for macOS arm64 and x64, Linux x64 and arm64 (static musl) and
Windows x64, one npm platform package each (ADR-005).

## ADR-028: Port the test suites with their units

Status: accepted (2026-11-28)
Decision: the Vitest suites keep running against the TypeScript until the lift. Each unit brings
its tests over as cargo tests, and `test/e2e.test.ts` becomes a Rust integration test with an
in-process tonic server that asserts the bytes on the wire. Recorded cases are on top of these
tests, not instead of them.

## ADR-029: Traffic lights move live, through isolated unsafe

Status: accepted (2026-11-28)
Decision: on macOS the window buttons move as soon as the density changes, as in Electron. Tauri
has no setter for their position, so the app crate (`rust/desktop/app`) gets one small module of
`objc2` calls (~60 lines), each `unsafe` block with a `// SAFETY:` comment. Every other crate keeps
`#![forbid(unsafe_code)]`.
Cost: the one place in the app where a wrong Objective-C call can crash the process instead of
returning an error; it must be re-checked on each Tauri and macOS upgrade.
Amendment (2026-11-28, desktop round 2): done in `app/src/traffic_lights.rs` (two `unsafe` blocks).
The window is built without tao's own button position, because tao re-applies it on every redraw
and would undo the move. The buttons are centred in the bar as Electron does (the foundation had
them 9pt high). `forbid` cannot be lifted for one module, so the app crate copies the workspace lint
table with `unsafe_code = "deny"` and `main.rs` lifts it for that module with `#[expect]`.

## ADR-030: Engine work leaves the page as typed intents

Status: accepted (2026-11-28)
Decision: until the engine round, every action that needs the engine (run, save, rename, delete,
move, import, search...) leaves the Dioxus page as a typed `preman_protocol::Intent` through one
Tauri `intent` command, which logs it and keeps it for e2e. The engine round replaces the stub
behind the same command; the page does not change.
Cost: the UI is testable without an engine, but an intent's reply shape (errors, progress) is
not exercised until then.
Amendment (2026-11-28, desktop round 3): lookups that answer (read a request, list methods, message
skeleton, body windows) go through a second command, `engine(EngineRequest) -> EngineResponse`, the
same request/answer envelope as `engine/protocol.ts`. Runs come back as `engine-push` events.
Intents stay one-way. The stub answers from sample data and recorded runs; the engine round
replaces it behind both commands.
Amendment (2026-11-28, desktop engine round): an intent may answer. `intent` returns
`Option<EngineResponse>`: `None` when the page needs nothing back (the sample shell), otherwise the
result or the `EngineError` (a save answers the re-read document; a list of mutations answers the
last result and stops at the first failure). Intents are still actions the page sends, not queries,
and the e2e intent log is unchanged.

Amendment (2026-11-28, desktop engine round 2): queries (`catalog`, `git_status`, `engine`) run
concurrently on Tauri's thread pool; intents are serialized in the page (`ui/src/bridge.rs` queue),
since an async Tauri command loses arrival order. The host reads files and git outside its lock and
pushes under it, dropping a git status that is no longer current.

## ADR-031: The Tauri app keeps two extras and its own selected-row shade

Status: accepted (2026-11-28)
Decision: the request tree keeps arrow-key navigation (ArrowDown from the filter box into the tree)
and the tab strip keeps reordering (drag, Alt+Left/Right, Ctrl+Tab), though Electron has neither.
The selected tree row paints RGB 27,39,65 in WebKit against 30,39,63 in Chromium from the same
`color-mix()` token; that is accepted, not a parity bug.
Cost: two behaviours with no Electron reference to replay against, so their e2e specs are the
only proof; colour checks between the apps need a tolerance for mixed tokens.

## ADR-032: The live request is Rust state behind a JavaScript wrapper

Status: accepted (2026-11-28)
Decision: `PropertyList`, `Url`, `LiveBody` and `LiveRequest` live in Rust
(`core_scripts_rs::live`); scripts reach them through a thin JS wrapper. research/script-engine.md
section 5 had kept them in JS, but `http/`, `grpc/` and the runner read them from Rust.
Cost: every property access from a script crosses into Rust; values are stored as strings, extra
fields on a list entry are dropped, and `pm.request.url = <object>` parses `String(obj)`.

## ADR-033: Assertions and faker run as JS bundled from their TS sources

Status: accepted (2026-11-28)
Decision: `scripts/expect.ts` (chai + gRPC assertions) and `vars/dynamic/` (faker) are bundled with
bun into `core-scripts-rs/src/js/` and run inside rquickjs, not rewritten in Rust: one source of
truth, and chai/faker have no Rust equivalent with the same output. `--check` keeps them current.
Cost: those TS files stay in the repo after the lift, as script-engine assets, and bun is needed
to regenerate them.

## ADR-034: The Rust catalog reads request files in parallel, errors in tree order

Status: accepted (2026-11-28)
Decision: `core_api_rs` `build_catalog` lists the tree first, then reads request headers on up to
eight threads, and raises the first error in the order the TypeScript walk would throw it (results
kept in traversal order, raised while emitting; a test pins it). Opening files is ~150 µs each and
dominates; YAML parsing is 17 ms of 5000 requests.
Cost: a listing pass and a vector of headers; a second error that the TS would never reach is still
read. Gain: 5000 requests 760-1180 ms single-threaded -> 230-280 ms (TS 1276 ms).

## ADR-035: Dynamic variables come from faker-js inside rquickjs

Status: accepted (2026-11-28, the user)
Decision: `{{$random…}}` values and `seededFaker` come from faker-js 9.9 (en) bundled into
`core-scripts-rs` and run in rquickjs (`core_scripts_rs::FakerSource`, an implementation of
`core_vars_rs::DynamicSource`). Values and `PREMAN_FAKER_SEED` sequences stay as today's; the runner
shares one `FakerSource` per process so a seeded sequence continues across requests, as today.
Rejected: hand-porting faker (thousands of lines to keep byte-identical) and the `fake` crate
(different values and sequences, an ADR-003 change).
Cost: about 1 MB of bundled JS, each value crosses into JS, and `core-vars-dynamic-rs` cannot depend
on it (cycle), so callers pass the source in.

## ADR-036: The script sandbox gets an en-US Intl shim and fresh built-ins per script

Status: accepted (2026-11-28, the user)
Decision: QuickJS has no `Intl`; the sandbox installs a small en-US shim (`Intl.DateTimeFormat`,
`NumberFormat`, `Collator`, `PluralRules`, `toLocaleString` and friends for the common options);
other locales format as en-US. Each script runs against fresh built-ins, so a patched
`Array.prototype` does not reach the next script, as today with one Node realm per script; loaded
modules stay cached per `Sandbox`.
Rejected: the full formatjs polyfill (+1-2 MB, slow first use) and no `Intl` (breaks working
scripts); sharing built-ins within a run (leaks patches).
Cost: ~30 KB of shim, non-en-US output differs from Node (a known diff citing this ADR), and about
1-3 ms per script for the fresh realm.
Implemented (2026-11-28, `rust/sandbox-adr-036`): measured costs were higher in size and lower in
time. The shim is ~63 KB of source plus ~100 KB of tables generated from Node's ICU (all IANA zones
with 2010-2040 rules, CLDR en patterns, currencies, units, a Latin/Greek/Cyrillic collation table);
11441 recorded Node answers replay exactly. A warm script costs ~0.95 ms instead of 0.05 ms, and
`Sandbox::new` fell from ~4 ms to ~1.2 ms because `pm.js` now loads from bytecode compiled once per
process. Libraries live in one module realm per `Sandbox`; `instanceof` between it and the script
realm holds through a shared own `Symbol.hasInstance` on the intrinsic constructors, which a script
can see. Also known diffs: `-u-` extension values the shim cannot honour (`nu-arab`) are dropped,
named zones before 2010 use the 2010 rules, and a library-made array's `constructor` is the module
realm's `Array`.

## ADR-037: Broken YAML in an environment file loads with no values, as today

Status: accepted (2026-11-28, the user)
Decision: an environment file whose YAML does not parse loads as an environment with no values,
silently, exactly like the TypeScript. `core-workspace-rs` drops its "fail naming the file" behavior
and its 3 known diffs.
Cost: the user still gets no hint that the file is broken; a clearer error stays possible later as
a deliberate change to both implementations.
Note (2026-11-28, wave 3c): `parseDocument` keeps whatever the yaml library recovered before the
break; the Rust port drops the whole document. On the usual break (`values: [` left open) both give
no values; a file broken after some complete entries keeps them in the TS only.

## ADR-038: A refused Postman Desktop upgrade stays a crash in the TypeScript

Status: accepted (2026-11-28, the user)
Decision: when Postman Desktop answers the WebSocket upgrade with anything but 101,
`postman/session.ts` keeps recursing until Node throws `RangeError: Maximum call stack size
exceeded`; the TypeScript is not fixed. `core-postman-rs` returns a transport error ("could not
attach to Postman Desktop at …") instead. The case cannot be recorded (it needs a live Desktop),
so it lives in `tests/session.rs`; any recorded case of it is a known diff citing this ADR.
Cost: until cutover the TS CLI and app still crash on that answer, and the two implementations
differ there.

## ADR-039: One run thread owns the sandbox, the pools and the events

Status: accepted (2026-11-28, orchestrator, wave 5a)
Decision: `core_runner_rs::run_selection` resolves the selection on the caller's thread and runs
the requests on one dedicated `preman-run` thread (8 MiB stack) that owns one `Sandbox` (modules
shared within the run, a fresh realm per script per ADR-036), one tokio runtime with its HTTP
keep-alive pool, and one `SharedChannels`. `FakerSource` is process-wide behind `SharedFaker`
(ADR-035). Run events are `preman_protocol::run::RunEvent` itself: `core-runner-rs` depends on
`rust/desktop/protocol`, so the engine and the window share one type and there is no conversion.
The CLI runs once per process, so per run is per process, as in Node. The desktop engine keeps
one long-lived run thread per workspace with a warm `Sandbox`, runtime and pool, matching Node's
process-wide module cache and agent; each script still gets a fresh realm. `BodyStore` has one
home, `core_runner_rs::BodyStore`; the app crate's copy goes.
Cost: a cold run is slower than Node in the bench (one request 12.9 ms vs 6.3 ms, a group of 9
60 ms vs 21.5 ms): ~3 ms to build the sandbox, ~3 ms to load chai, ~4 ms per required library, and
1-3 ms per script for its fresh realm (ADR-036). The warm desktop thread pays the first three once.
A preman-protocol change now rebuilds the runner.
Amendment (2026-11-28, orchestrator, desktop runs): `run_selection` splits into `prepare` (caller's
thread) and `execute`. The desktop holds one `core_runner_rs::RunThread` per workspace: one warm
`preman-run` thread with its runtime, `Sandbox` and keep-alive pool, the pool reused only while
the `TlsCertOptions` match. A run that overlaps a busy one (an open stream plus another send) gets
a cold thread that exits afterwards, so runs stay concurrent as in Electron rather than queueing
behind a stream. The cookie jar, the gRPC channels and the abort signal belong to each run.
Measured warm: one request 5.6 ms, a group of 9 31.4 ms (TS 4.6 / 19.5; cold 10.9 / 61.3). Run
results are not kept for report export (Electron's `remember(runId, result)`) until a Rust export
exists.
Amendment (2026-11-28, orchestrator, desktop protos round): run results are kept again, the
newest 20 per workspace, and written as reports with `core-report-rs` (`app/src/reports.rs`).

## ADR-040: Replay normalizes library error text in the cases

Status: accepted (2026-11-28, the user)
Decision: the 11 `app replay` cases that differ only by library error text (ADR-003: the YAML
parser, V8 vs QuickJS, OpenSSL/grpc-js vs rustls) are re-recorded with named `--normalize`
patterns that mask that text and nothing around it; preman's own words stay compared byte for
byte. `env-set-crlf-file` (TS rewrites CRLF as LF and folds two blank lines, the Rust splice keeps
both) is accepted under ADR-013, and its case gets an input that does not depend on the fold, with
the difference listed here. Normalizing happens in the cases, never in the port.
Cost: replay no longer proves those error texts; a regression in preman's wording right next to a
masked span could hide inside a pattern that is too wide, so each pattern stays anchored on the
fixed text before and after it.

## ADR-041: The CLI's interactive picker is drawn by `inquire`

Status: accepted (2026-11-28, the user)
Decision: the TTY request picker in `cli-rs` uses the `inquire` crate: same prompt text, filter
and keys as `@inquirer/prompts`, a slightly different drawing. No replay case reaches it (replay
has no TTY).
Cost: the picker looks different after the cutover; its behaviour is proven only by cli-rs unit
tests.

## ADR-042: Desktop native dialogs through `tauri-plugin-dialog`, behind one command

Status: accepted (2026-11-28, the user)
Decision: the page asks for open, save and confirm dialogs through one `dialog` command taking
`preman_protocol::dialog::DialogAsk` and returning the picked paths (empty = cancelled). Only Rust
calls `tauri-plugin-dialog`; e2e builds queue answers through `e2e_answer_dialog`.
Cost: custom button labels are lost: "Search here" and "Link to this" read "Open"; the window text
says what the pick does. Adds the plugin's rfd and tauri-plugin-fs crates.

## ADR-043: The CLI is lifted by hand; the 741 replay cases are its proof

Status: accepted (2026-11-28, the user)
Decision: `rust-anything app lift` refuses because the CLI unit (`cli-rs`) was written by hand and
never bridged, so `gate` cannot run on it. The lift follows the tool's steps by hand instead: the
fallback, kill switch and clap router leave `rust/app`, `main` calls `cli_rs::run`, and the pure
binary must replay 741/741. CI runs `app replay` (it starts the fixture servers and copies the
fixture folders, which a trycmd test cannot) as the CLI's gate; `cli-rs` keeps fmt, clippy and its
unit tests. Bridging `main.ts` only to satisfy `gate` was rejected: it records exit codes only and
the lift would strip the bindings again.
Cost: the CLI has no `rust-anything gate` stamp; its proof is the replay job, so that job must stay
in CI and its cases may only change per ADR-040.

## ADR-044: npm platform packages under `@preman`; the Rust build does not block releases before the cutover

Status: accepted (2026-11-28, the user)
Decision: the Rust CLI ships as `preman` (the launcher, `rust/npm/launcher.cjs`) plus five optional
`@preman/cli-<os>-<cpu>` packages laid out by `rust/npm/pack.mjs`; the user owns the `@preman` org.
`release.yml` picks the published CLI with `PREMAN_CLI: typescript|rust`. While it is `typescript`,
the `cli` job (five Rust targets) runs on every tag but its failure does not stop the TypeScript
release; at the cutover it becomes required.
Cost: a broken Rust target can sit unnoticed in release runs until the cutover; the CI replay job
is what catches it earlier.

## ADR-045: Engine hosts are processes of the app's own binary

Status: accepted (2026-11-28, orchestrator, implements ADR-016)
Decision: each open workspace runs `preman --engine-host <root>` (the desktop app's own binary),
speaking JSON lines on stdin/stdout to the shell (`app/src/{hosts,engine_host}.rs`). As `hosts.ts`:
respawn up to 3 times, reap 5 minutes after release, then the failure banner with Electron's text.
Threads were rejected: a thread can catch a panic but not an abort, a stack overflow (QuickJS, gRPC
decoding), out-of-memory or a stuck native call, and ADR-016 asks that one workspace's crash leave
the others running.
Cost: ~12 MiB and a pipe hop per workspace; the catalog still reaches the page 8-10 ms after it
asks; a very large response body crosses the pipe as JSON (one extra copy).

## ADR-046: Electron's `state.json` in place; one app per app data directory

Status: accepted (2026-11-28, orchestrator, implements ADR-004)
Decision: the Tauri app reads and writes Electron's own `userData/state.json` where Electron keeps
it (`PREMAN_PROFILE_DIR` overrides), in Electron's format, with no migration step, so either app
can open the same profile. Top-level keys it does not know are kept (Electron drops them), so a
newer field survives the older app. The app is single-instance per app data directory on every OS
(`<profile>/instance`); a second launch hands its arguments to the first. Electron enforces that
on macOS only; one writer per `state.json` is the reason to extend it.
Cost: on Windows and Linux a second window of the same profile is no longer possible; two profiles
still can run side by side.

## ADR-047: The CLI's cases are replayed on macOS only

Status: accepted (2026-11-28, orchestrator under the ADR-006 amendment)
Decision: the `cli-replay` job in `ci.yml` runs on `macos-latest`, where the 741 cases were
recorded. Seven cases depend on the platform, not on the port (case-insensitive APFS collision in
`import-several-collections-no-into`, Postman's config directory in three `migrate-*` cases, the
macOS-only desktop app in three `open-*` cases); the TypeScript takes the same branches. Linux and
Windows binaries are proven by the release `cli` job's build and `--version` only.
`rust/app/tests/app_cases.rs` replays the 175 cases that need no server or fixture folder with
trycmd (amends ADR-043's "which a trycmd test cannot"); `app replay` stays the gate.
Rejected for now: per-platform recordings (a second recorder run per OS, two sets to keep).
Cost: a platform-only bug (path case, config directories) ships unseen until someone replays there.

## ADR-048: One signed manifest per target; the swap is the installer's own file

Status: accepted (2026-11-28, desktop-update, implements ADR-017, ADR-025, ADR-026)
Decision: `rust/desktop/update` (`preman-update`) is `main/update/` in Rust: the same Ed25519 key,
schema 1, the same eligibility order, the same staging beside the install and a detached swap
script that outlives the app. darwin-arm64 reads Electron's `update-manifest.json` unchanged, so an
Electron install upgrades to the Tauri app once the cutover release signs the Tauri zip under that
name. Every other target reads `update-manifest-<platform>-<arch>.json` (Node's names), the same
document plus a `platform` field the app checks against its own (absent means darwin; Electron
ignores it). Payloads are what each installer put down: the `.app` zipped with
`ditto --keepParent`, the AppImage file, the NSIS-installed `preman.exe`
(`rust/desktop/scripts/update-payload.sh`). macOS and AppImage swap with `/bin/sh`, Windows with a
PowerShell script; a `.deb` (a binary under `/usr/`) never swaps and shows `released` with a link
to the release page. HTTP is `ureq` over the rustls and webpki roots the engine already links.
The e2e build reads a manifest URL, a public key and a fake install path from its environment;
`e2e/specs/update.e2e.ts` publishes a release from a local server and watches the swap start the
new copy. Rejected: Tauri's updater plugin (ADR-017: its own key format and manifest, and no
upgrade path from Electron); a Windows installer as payload (a UAC prompt and a second install
location).
Cost: on Windows the swap replaces only `preman.exe`, so Apps & features keeps the version the
installer wrote until the next installer run. The macOS swap script differs from Electron's in one
comment. The darwin-arm64 Tauri payload is built but unsigned until Electron stops publishing
`update-manifest.json`.

## ADR-049: No Node diagnostics in the Rust app; panics are logged at `fatal`

Status: accepted, 2026-11-28 (desktop-finish).
Context: Electron writes Node diagnostic reports and opens an inspector when `PREMAN_INSPECT` is
set (repo ADR 035/036). The Rust shell and its engine hosts run no Node.
Decision: a panic in the shell, an engine host or the page is written to `preman.log` at `fatal`
with its location and backtrace; to debug a host, attach `lldb` (or the platform debugger) to the
pid Settings > Resources shows. `PREMAN_INSPECT` is read by nothing and is documented as such.
Rejected: a JS inspector bridge into the embedded QuickJS (no debugger protocol to speak).
Cost: no heap snapshot or report file to attach to a bug report; the log line is all there is.

## ADR-050: Resources counts WebKit's helper processes by start time

Status: accepted, 2026-11-28 (desktop-finish).
Context: Electron reads Chromium's own process list (repo ADR 040). On macOS WebKit's content and
network processes are XPC services with no public link to the app that started them.
Decision: Resources shows resident memory per process (the shell, each engine host, the WebView)
and counts WebKit helper processes started after the app; the tab says so. Peak is the highest
value seen while the tab was open.
Rejected: dropping the helpers (understates memory by about half); private WebKit SPI.
Cost: another WebKit app launched later is counted too.

## ADR-051: The layout lives in `state.json`

Status: accepted, 2026-11-28 (desktop-finish).
Context: Electron keeps the sidebar/console/exchange split in the page's localStorage. A Tauri
WebView's storage is per bundle id and lost with a reinstall, and ADR-046 already reads
`state.json` in place.
Decision: the layout is a `layout` key in `state.json`, written by the `save_layout` command.
Electron ignores the key (ADR-046 keeps unknown keys), so going back loses only the layout.
Cost: a layout set in Electron is not carried over; the first Tauri launch starts at defaults.

## ADR-052: Postman migration runs in the shell; import planning in the engine host

Status: accepted, 2026-11-28 (desktop-finish).
Context: Electron runs migration in the main process (it talks to Postman Desktop and writes a
new workspace that has no engine yet) and import planning in the workspace's engine.
Decision: the same split. `app/src/migration.rs` runs `core_api_rs::migrate` on its own tokio
runtime in the shell; `plan-import` and the import phases go to the engine host like any request.
Cost: the shell links `core-postman-rs` and a tokio runtime it otherwise would not.

## ADR-006 amendment, 2026-11-28: desktop-finish questions settled

- Resources keeps counting WebKit processes it cannot tie to the app (ADR-050).
- Force Reload stays and acts as Reload, for the shortcut; WebKit has no cache-bypassing reload.
- Theme picker: ported as Electron's 43 swatch cards, with the density px sub-label and the font
  hint wording, in the polish round (ADR-001 ports the whole UI; a select was the appearance
  round's stopgap). The overlay crossfade and console expand animation are ported there too.
- Settings > Updates sits above Diagnostics as in Electron. Check for Updates… opens Settings on
  that tab (Electron opens Appearance, hiding the check it just started): a deliberate deviation.

## ADR-053: Script motion runs on the Web Animations API

Status: accepted, 2026-11-28 (desktop-polish).
Context: Electron's Motion surfaces (overlay crossfade, console call detail) are framer-motion with
`reducedMotion="user"`; `app.css`'s reduced-motion block reaches only CSS.
Decision: `ui/src/motion.rs` drives them with `element.animate`, restating the reduced-motion rule
(height dropped, opacity kept). CSS classes toggled per frame were rejected: the reduced-motion
block would flatten them differently from Electron.
Cost: waits are timers, not `finished`, because a hidden page advances no animation.

## ADR-054: The missing-font check measures a probe

Status: accepted, 2026-11-28 (desktop-polish).
Context: `document.fonts.check` answers true in WebKit for families that were never declared, so
the Settings font hint never showed.
Decision: the Tauri app measures a probe string on a canvas against the fallback families. Electron
keeps `check`.
Cost: one canvas context and six text measurements per check.

## ADR-055: The Tauri README GIFs are recorded on the macOS host

Status: accepted, 2026-11-28 (desktop-polish; amends ADR-021 for the Tauri app).
Context: ADR-021 records on Xvfb in a Linux box; there is no Linux Tauri e2e box (webkitgtk and the
embedded driver) yet, and Chromium's screencast does not exist in a WKWebView.
Decision: `bun run tauri:media` records the three scenes from WebDriver screenshots on the host
into `rust/desktop/media/`, the webview only. `rust/cutover.sh switch` copies them over
`docs/media/` when the release switches to Tauri, so the README shows the app it ships.
Rejected for now: building the Linux Tauri box only for the GIFs.
Cost: frame timing is as coarse as a screenshot round trip, typing is slower than in Electron's
recordings (import.gif 15.6 s vs 10.3 s), and the page fonts are the macOS ones.

## ADR-006 amendment, 2026-11-28: desktop-polish questions settled

- The three motions desktop-polish found unlisted (banner enter/leave, tab underline slide,
  sidebar width slide) are ported in a last desktop-motion round, on ADR-053 (ADR-001 ports the
  whole UI).
- The macOS-host GIFs are accepted (ADR-055).
- The README keeps `docs/media/`; `rust/cutover.sh switch` replaces those files with
  `rust/desktop/media/` in the same commit that switches the release.

## ADR-056: Banners leave through one presence wrapper

Status: accepted, 2026-11-28 (desktop-motion).
Context: Electron wraps each of 11 banner sites in `AnimatePresence`; Dioxus has no exit phase.
Decision: one wrapper in `ui/src/motion.rs` keeps the last content mounted while it animates out
and resumes from where it got to when shown again. Per-site exit state was rejected.
Cost: a dismissed banner stays in the page 180 ms (specs wait for it).

## ADR-057: Reduced-motion specs override `matchMedia`

Status: accepted, 2026-11-28 (desktop-motion).
Context: WebKit's WebDriver cannot set the OS reduced-motion setting.
Decision: the specs replace `window.matchMedia` in the page; `motion::reduced_motion` must keep
asking on every call, never cache.
Cost: caching it would make those specs pass while testing nothing.

## ADR-058: The sidebar slides by script and unmounts once shut

Status: accepted, 2026-11-28 (desktop-motion).
Context: Electron keeps the panel mounted at zero width and slides it with a CSS transition.
Decision: the Tauri app slides the sidebar and editor widths with `element.animate`, 180 ms on
`--ease-drawer`, then unmounts the shut sidebar, keeping the specs' "no `#sidebar` means shut".
Cost: the sidebar's own state (scroll, filter box focus) rebuilds on open; a deliberate deviation.

## ADR-006 amendment, 2026-11-28: desktop-motion questions settled (final)

- Shut sidebar unmounts (ADR-058); fast tab clicks restart the underline from the tab left, not
  mid-flight; the title-bar update chip appears without motion. All three are cosmetic, under
  200 ms, reversible, and recorded as deliberate deviations rather than opening another round.
- A possible first-frame full-width flash of an opening sidebar was never seen; if it shows, the
  fix is to set the start width before mount.

## ADR-059: The title bar drags through the page, not Tauri's drag region

Status: accepted, 2026-11-29 (desktop-bugs-chrome; user bug "I cannot drag the window").
Context: `data-tauri-drag-region` calls the window plugin, which the app's capabilities do not
allow, and its double click always maximizes, ignoring macOS's `AppleActionOnDoubleClick`.
Decision: the title bar handles pointer-down and double click itself and asks the shell through
`control_window` (start dragging; zoom, minimize or nothing per the macOS setting). Only the title
bar drags, as in Electron; controls inside it stay `.no-drag`.
Cost: one IPC hop before a drag starts; specs prove the request, not the native move (WebDriver
events never reach the OS drag).

## ADR-060: `Select` draws its own list, like Radix

Status: accepted, 2026-11-29 (desktop-bugs-chrome; user bug "the list dropdown of env is not
same").
Context: a native `<select>` shows the OS menu; Electron uses a Radix select (tick, separators,
icons, open motion, typeahead).
Decision: `ui/src/select.rs` replaces every native `<select>` with a page-drawn list placed and
driven like Radix (4 px gap, 10 px collision padding, flip, min trigger width, arrows without
wrap, Home/End, typeahead, Enter/Space, Escape).
Cost: ~470 lines of keyboard, typeahead and placement code to keep in step with Radix.

## ADR-061: One popover module places every menu

Status: accepted, 2026-11-29 (desktop-bugs-chrome; user bug "bug with copy here").
Context: Dioxus has no portal; the duplicate menu measured a `display: contents` wrapper (no
box) and landed at 0,0.
Decision: `ui/src/popover.rs` positions every menu, select list and token popup like Radix
(side/align, flip, shift, corrected inside transformed dialogs, re-placed on resize). New menus
use it; none measures its own anchor.
Cost: one shared module every popup depends on.

## ADR-062: The editor keeps its per-request remount; underline and response tab carry over

Status: accepted, 2026-11-29 (desktop-bugs-chrome; user bug "you miss the motion when change
tab").
Context: Electron reuses one editor across request tabs, so the section underline slides from the
old request's section and the response sub-tab carries over; the Tauri editor remounts per
request (Dioxus key remount, RULES).
Decision: keep the remount; the underline remembers its last box for 250 ms across it and slides
(150 ms, same easing, snaps under reduced motion); a shared memory keeps the chosen response
sub-tab. Removing the remount was rejected for now: it moves ownership of every editor field's
state and reopens settled specs.
Cost: two small memories that exist only because of the remount.

## ADR-006 amendment, 2026-11-29: desktop-bugs-chrome questions settled

- Motion specs do not skip on a hidden page: a covered test window (another app in front) is the
  harness's problem. e2e builds bring the app window to the front when a spec starts, and a motion
  spec that finds `document.hidden` fails saying the window is covered, not with a timing error.
- The editor keeps its remount (ADR-062).
- The gRPC method picker follows Electron (centred command palette) if the desktop-bugs-panes
  round has not already made it so.
- The select list's remaining Radix differences are ported: it closes on window blur and resize,
  refocuses the trigger only after keyboard dismissal, and re-places itself when an ancestor
  scrolls.

## ADR-063: The method picker is the command palette's dialog

Status: accepted, 2026-11-29 (desktop-bugs-panes; user bug "the search method of proto not
same").
Context: Electron's method caret opens `CommandPalette.tsx`'s dialog ("Pick a gRPC method",
"Filter methods"), ranked by `rankPalette`, keyboard driven. The Tauri caret opened a plain
dropdown with no filter.
Decision: one `PaletteDialog` (`ui/src/palette.rs`) serves ⌘K and the method caret, with
`PaletteKind::Method` ranked by the ported `rankPalette`; a method choice is found again by
Electron's id `spec#methodPath`. "Manage protos" has no search in Electron, so none is added.
Rejected: a filter input on the old dropdown, a second ranking and keyboard model.
Cost: the palette takes ids and callbacks instead of reading `session.palette` itself; it mounts
every ranked row (at most 200) where Electron virtualizes.

## ADR-064: Motion specs hold the animation and set its time

Status: accepted, 2026-11-29 (desktop-followups).
Context: motion specs that sampled animations on the clock failed under load and on a covered or
locked window, where no animation frame runs.
Decision: `e2e/held.ts` wraps `Element.prototype.animate`, pauses each app animation as it is
made (animations made in one task move together), sets `currentTime`, asserts geometry and
opacity, then finishes it. No sleeps. Because held frames read the same on a hidden page, a hidden
window is a warning, not a failure; `PREMAN_E2E_HIDDEN_OK=0` makes it fail. The harness still
brings the app window to the front at each spec file (macOS, System Events).
Cost: an animation made by a CSS transition instead of `Element.animate` escapes the hold; every
app motion uses Web Animations (ADR-053), so none does today.

## ADR-065: Select dismissal follows Radix, focus included

Status: accepted, 2026-11-29 (desktop-followups). Amends the ADR-006 amendment of 2026-11-29,
which said "refocus the trigger after keyboard dismissal only".
Context: measured in Electron, Radix's FocusScope refocuses the trigger after every close: pick,
Escape, click outside, window blur and resize.
Decision: the Tauri select closes on window blur and resize, re-places itself when an ancestor
scrolls or the trigger resizes (`popover::follow_trigger`), and refocuses the trigger after every
dismissal, as Electron does.
Accepted deviations: Radix's `RemoveScroll` (a wheel over the backdrop can still scroll the pane;
the list follows it), closing when a press on the trigger is released more than 10px away, and
menus and the token box following a scrolling ancestor (they are placed from a rectangle, not an
element; a pane rarely scrolls under an open menu).
Cost: three small Radix behaviours left out, listed above.

## ADR-006 amendment, 2026-11-29: desktop-followups questions settled

- A hidden test window no longer fails motion specs (ADR-064).
- Select refocuses its trigger after every dismissal, as Electron (ADR-065).
- The lifecycle spec writes the recorded Electron profile with window bounds that fit a
  1512x982 panel (1080x700 at 153,110); the cargo fixture keeps the recorded 1447x900.
- `RemoveScroll`, the 10px release close and menu/token-box scroll-following are accepted
  deviations (ADR-065).


## ADR-066: The Rust tree becomes the repository

Status: accepted, 2026-11-29 (user, layout page). Supersedes the "TypeScript kept as reference until
cutover" part of ADR-001 and ADR-007; cutover becomes merge and tag.
Context: the crates still have the shape rust-anything generated: one crate per TypeScript folder,
named `core-<dir>-rs`, 24 separate Cargo workspaces with their own lockfiles and `target/` (69 GB),
napi bridges behind a default feature, recording scripts that run the TypeScript, and a run crate
depending on a desktop crate. The user wants the TypeScript and Electron gone entirely.
Decision (all the recommended options; ChatGPT research via Edith agreed, sources matklad "Large
Rust Workspaces", cargo-xtask, uv, ruff, rust-analyzer, Zed, Helix, Spacedrive manifests):
- One virtual workspace at the repo root, resolver 3, one `Cargo.lock`, `[workspace.dependencies]`,
  `[workspace.lints]`, shared profiles; `default-members` exclude the wasm page.
- `crates/preman-*` for libraries, `apps/cli` (package and binary `preman`), `apps/desktop`
  (`preman-desktop`, Tauri), `apps/web` (`preman-web`, Dioxus wasm + the CodeMirror `island/`).
  No `core-` prefix, no `-rs` suffix; directory name = package name for libraries.
- Merge the pairs: tls + tls-rustls, vars + vars-dynamic, grpc + grpc-client, cli-rs + app,
  cli-postman into postman, desktop update into desktop. Delete the core-rs facade and
  read-request-header-rs. Keep errors, data, report, protocol, appearance as crates.
- The engine never depends on a front end: run event types leave `preman-protocol` for
  `preman-runner` (protocol re-exports them).
- Delete the napi era: `build.rs` napi-build, `index.cjs`, `js.rs`, `wire.rs`, `utf16.rs` where
  only interop, `port.rs` bridge surface (real code from `src/port/` promoted), cdylib, `*.node`,
  `rust-anything.json`, `.rust-anything/`, `record/` scripts, ADR 062 native loading.
- The recorded `cases.jsonl` stay as cargo golden tests: a test-only harness per crate calls the Rust
  functions and compares the recorded TypeScript results. Never re-recorded from Rust. The 741 CLI
  cases move to `tests/cases/` and stay the CLI gate.
- `cargo xtask` is the one build tool (check, test, cases, web, desktop, e2e, dist, npm, codegen);
  root `package.json` keeps only what the JS parts (island, e2e, script bundles) need.
- Migration paperwork moves to `docs/migration/` as history; live decisions become numbered
  records in `docs/decisions/`; AGENTS.md and README describe the Rust repository.
- Done on `rust-migration` before cutover; `PREMAN_CLI` / `PREMAN_DESKTOP` switches go away.
Cost: one more large phase of moves before shipping; history of moved files is followed with
`git log --follow` (moves committed apart from edits); the golden harness is new test code to
maintain.

## ADR-067: Rust tests run per crate until the napi era is gone

Status: ended by E2, 2026-11-29: the napi features are gone and `cargo test --workspace` (or
`cargo xtask test`) is the one command.
Context: in the one root workspace, `preman-data`'s default `napi` feature turns on
`serde_json/arbitrary_precision` for every crate in a `cargo test --workspace` build, and five test
targets then fail; each passes alone.
Decision: CI, `rust/cutover.sh` and handoffs test crates by name (`-p ...`) until E2 deletes the
napi features; then `cargo test --workspace` becomes the one command.
Rejected: turning napi off by hand for workspace runs (a second way to build every crate).
Cost: a longer test command for one phase.

## ADR-068: The desktop binary is `preman-desktop` in `target/`

Status: accepted 2026-11-29 (Phase E1).
Context: one `target/` cannot hold two binaries named `preman` (the CLI and the Tauri app).
Decision: the Tauri crate and binary are `preman-desktop`; `tauri.conf.json` keeps
`mainBinaryName = "preman"`, so bundles, the updater swap and users see no change.
Rejected: one shared name with a second `target/` (undoes ADR-066's one build folder).
Cost: after a local `tauri:package`, the packaged binary is named `preman` while `target/release`
holds both; scripts must name `preman-desktop` when they mean the app.

Paths after Phase E1: names in ADR-001 to ADR-066 are those of their day; the old-to-new table is
in `handoff/layout-move.md` (for example `rust/core-tls-rs` is `crates/preman-tls`,
`rust/desktop/ui` is `apps/web`, `rust/app-cases` is `tests/cases`).

## ADR-069: `preman-golden` replaces `rust-anything gate`

Status: accepted 2026-11-29 (Phase E2).
Context: with the napi bridges gone, `rust-anything diff`/`gate` can no longer call a crate, but the
~10k recorded TypeScript results are still the proof of every library port.
Decision: the dev-only crate `crates/preman-golden` reads the recorded JSONL, decodes the wire
markers and compares as `diff` did: a thrown error matches any thrown error (error text is proven by
the `errors.jsonl` replays), a Rust panic always fails, `ok` values compare as canonical JSON, and a
`known-diffs.jsonl` case passes only with its recorded actual. Each crate has a `tests/golden.rs`
dispatch table from recorded function name to Rust call; the old `port.rs` adapters live in that
test code (`tests/bridge/`). Wire rule: a top-level `None` is `undefined`, except
`find_workspace`, which gives `null` as the TypeScript did. The counts equal the last gates
(json 498, vars 981 + dynamic 2231, tls 710, data 912, workspace 1538 + request-header 1316,
http 969, grpc 282, auth 1154, import 756, postman 118 + app-data 1).
Rejected: keeping napi only for testing (a second build of every crate); dropping the corpora
(they are the only proof the port equals the TypeScript).
Cost: dispatch tables to maintain by hand; a new Rust function reachable from a recorded name needs
a line in `tests/golden.rs`.

## ADR-070: Recordings name locations with tokens

Status: accepted 2026-11-29 (Phase E2).
Decision: absolute paths in recordings become `$ROOT`, `$USER_HOME`, `$ROOT_ANCESTORS`,
`$SHA8{path}` and `$RELATIVE{from}{to}`, resolved by `preman-golden` at replay time, so a recording
passes from any checkout. Rewriting a path into a token is a mechanical edit (its own commit, counts
in the handoff); a recorded value is never changed.
Cost: a reader sees tokens rather than real paths; `repoRootFor` cases need the checkout to be a
git repository (CI checkouts are).

## ADR-071: Run events live in `preman_runner::wire`

Status: accepted 2026-11-29 (Phase E2).
Decision: the run event types move from `preman-protocol` to `preman_runner::wire`; protocol
re-exports them, so `protocol::run::X` paths keep working. The runner's engine code sits behind its
default `engine` feature; `preman-protocol` depends on it with `default-features = false`, so the
wasm page still builds.
Rejected (for now): a separate `preman-events` crate. The feature split works; splitting the module
into its own crate later changes no caller.
Cost: one feature to keep honest; a protocol build without `default-features = false` would pull
the engine into the page.

## ADR-072: A test fences the layers

Status: accepted 2026-11-29 (Phase E2).
Decision: `crates/preman-golden/tests/layering.rs` fails when a package under `crates/` depends on
`preman-protocol` or on anything under `apps/`. The engine never depends on a front end.
Cost: none beyond the test.

## ADR-073: The Node-API builds are gone; the updater is a desktop module

Status: accepted 2026-11-29 (Phase E2). Repo ADR 062 is superseded by 063.
Decision: the native loader, `bun run native`, the vite plugin, `asarUnpack`, the CI/release native
steps and `test/native.test.ts` are deleted; the TypeScript CLI and Electron app run their own
TypeScript until E4 deletes them. `preman-update` becomes `apps/desktop/src/update/`.
`preman-core` (facade) and `preman-read-request-header` are deleted; the request-header corpus is
replayed by `preman-workspace`.
Cost: the TypeScript front ends lose the ~2x catalog speedup for the last days they exist.

## ADR-074: `preman-data` reads out-of-range JSON numbers as Infinity

Status: accepted 2026-11-29 (Phase E2).
Context: the `1e400` golden passed only because the napi feature turned on
`serde_json/arbitrary_precision` for everything.
Decision: `rows.rs` falls back to its own small number reader and gives ±Infinity, as `JSON.parse`
does; the runner no longer errors on such data rows.
Cost: one small parser kept beside serde_json.

Settled E2 open questions (orchestrator, ADR-006 amendment):
- Record scripts and bench scripts that run the TypeScript are deleted with it in E4; git history
  and the goldens' handoffs are their provenance. Rust-only benches (`examples/bench.rs`) stay.
- The Postman app-data corpus stays macOS-only (recording needs Postman Desktop on each OS); other
  platforms are covered by its unit tests.
- Run events stay a module behind the `engine` feature (ADR-071) rather than their own crate.
- `tests/fixtures/ssl` (and `generate.sh`) stays in `tests/fixtures`: it is the Rust tests'
  fixture tree after E4, like `ws/` and `http-ws/`.
- ADR-066's E2 items are done: napi era deleted, pairs merged, run events in the runner, goldens.

## ADR-075: TS packages read moved inputs through workspace packages until E4

Status: accepted 2026-11-29 (Phase E3). Temporary: E4 deletes the TS packages.
Context: the Rust build read the island sources, `app.css`, `expect.ts`, the faker vars and other
inputs out of `packages/`, which E4 deletes.
Decision: those inputs move under the Rust tree; the island and the sandbox's JS become the bun
workspaces `@preman/island` (`apps/web/island`) and `@preman/scripts-js`
(`crates/preman-scripts/js`). Until E4 the TS packages keep one-line re-exports at the old paths.
Rejected: copies (two truths); relative imports from `packages/` into `apps/` (break the island's
self-containment and the import fences).
Cost: two more workspaces in `bun.lock`, 20 re-export files to delete in E4, and the moved TS is
no longer linted by ESLint/Prettier (tsc still checks it) until E4 gives the island its own lint.

## ADR-076: Parity tests against TS become frozen goldens

Status: accepted 2026-11-29 (Phase E3).
Decision: a Rust test may not read TS source. A TS result it compared against is recorded once
into a committed file next to the test (`crates/preman-appearance/tests/golden/themes.json`,
`CORE_SCHEMES` in `apps/web/src/model/auth.rs`).
Cost: a TS-side change no longer fails the Rust test; once TS is frozen, that is the point.

## ADR-077: `cargo xtask` is std-only and calls the existing tools

Status: accepted 2026-11-29 (Phase E3).
Decision: `xtask/` depends only on the standard library and shells out to cargo, node, npx, dx and
bun as `build.sh` and the `tauri:*` scripts did; `.cargo/config.toml` holds the alias. Commands:
check, test, cases, web, desktop, e2e, perf, media, dist, npm, codegen.
Rejected: clap/xshell (slower cold builds for a dozen subcommands).
Cost: hand-written argument parsing.

Settled E3 open questions (orchestrator, ADR-006 amendment):
- `tests/cases/rust-anything.json` `fresh` still names `test/fixtures`: replay is unaffected
  (741/741 after the merge). Re-recording from TS stops at E4, so E4 rewrites `fresh` to
  `tests/fixtures` mechanically if anything still reads it; until then re-record with a temporary
  `test/fixtures` symlink.
- The four island types imported from `@preman/desktop` (`Variant`, `SyntaxToken`, `Scope`,
  `VariableView`) move into `@preman/island` in E4.
- E4 gives `apps/web/island`, `crates/preman-scripts/js` and `tests/e2e` their own
  ESLint/Prettier coverage.
- `crates/preman-protocol/scripts/run-events.ts` and other TS recording scripts that read
  `packages/` are deleted in E2/E4; their recordings stay as goldens.
- The `preman-workspace` replay that hashes the checkout's directory is fixed by E2's `$ROOT`
  golden harness.
- `desktop package` off macOS and `dist` on Windows are first proven by CI after cutover.
