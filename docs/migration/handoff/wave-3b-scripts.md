# Handoff: wave 3b, `packages/core/src/scripts/` -> `rust/core-scripts-rs`

Branch `rust/wave-3b-scripts`. Nothing under `packages/` was changed and nothing is enabled: the
TypeScript still runs everywhere. The crate is a plain Rust library (ADR-028): a sandbox that owns
a JavaScript engine, timers and an event loop cannot cross napi as one unit, so there is no
`rust-anything` bridge, recording or gate. The Vitest suites about scripts are ported to cargo
tests that assert the TypeScript's outputs and error texts.

## State

| Check | Result |
| --- | --- |
| `cargo test` | 119 passed: 37 unit (live 16, chain 13, faker 3, send 2, modules 2, tests 1), `tests/sandbox.rs` 53, `tests/host.rs` 29 |
| `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` | clean |
| `bun rust/core-scripts-rs/js/build.ts --check` | generated `src/js/` is current |
| repo `typecheck`, `lint`, `format:check` | clean (no file under `packages/` changed; full Vitest not rerun) |
| `rust-anything gate` | not applicable: no bridged unit (see "What stays TypeScript") |

Ported suites: `test/sandbox.test.ts` (all 53 cases), `test/modules.test.ts` (all but the vite
externals checks, which test the TS build), `test/property-list.test.ts`,
`test/live-request.test.ts`, the `resolveScriptChain` half of `test/inherit.test.ts`.
`tests/host.rs` adds what the TS suites never covered: the ADR-010 fixes, timers,
`pm.sendRequest` against a fake `HttpPort`, the observer, inherited origins, globals not leaking.

## Numbers (release, Apple Silicon, `cargo run --release --example bench`)

| | Rust (rquickjs) | TypeScript today (node 22, under `rust/ts-source.mjs`) |
| --- | --- | --- |
| `Sandbox::new` (cold start) | 2.5-3.1 ms | module import 415 ms (transpiling loader, chai + faker eagerly) |
| new sandbox + first `pm.expect` script | 6.0 ms | 1-3 ms after import |
| warm script, trivial / with chai | 0.050 / 0.069 ms | 0.199 / 0.189 ms |
| `require` first load | ajv 6.3, cheerio 12.5, xml2js 9.4, lodash 5.4, crypto-js 4.2, chai 3.2, moment 3.1, others < 1.3 ms | ajv 182, cheerio 887, xml2js 157, crypto-js 135, moment 71, lodash 38 ms |
| faker first / warm value | 15.2 / 0.001 ms | loaded with the module |
| binary size added | +3.27 MB stripped (2.09 -> 5.35 MB for a binary that runs one script; 1.5 MB is the bundled JS) | |

The TS column ran under the transpiling loader, so its import numbers are high; it is there for
scale. QuickJS is an interpreter: CPU-heavy scripts (big crypto loops) will run slower than V8's
JIT. Nothing in the fixtures is CPU-bound.

## Crate layout

- `sandbox.rs`: `Sandbox` (one rquickjs `Runtime`, a module realm that keeps the libraries, and
  since ADR-036 a fresh script realm per run; `new()`, or
  `with_dynamic_source(Box<dyn DynamicSource>)`), `Sandbox::run(ScriptRun) -> Result<ScriptOutcome,
  PremanError>`. `ScriptRun` borrows `&mut VariableStore` and `&mut LiveRequest` and carries
  `code, request_name, event_name, origin, response: Option<&ScriptResponse>, timeout_ms
  (DEFAULT_TIMEOUT_MS 5000), request_timeout_ms, iteration, iteration_count, safe_eval, http:
  Rc<dyn HttpPort>, observer: Option<Rc<dyn ScriptObserver>>`. `ScriptOutcome { logs, tests,
  side_requests }`; `ConsoleLine`, `SideRequestRecord`, `ScriptResponse::{Grpc, Http}`,
  `ScriptObserver { on_log, on_test, on_side_request }`.
- `live.rs`: `PropertyList`, `Property`, `Url` (`parse`, setters, `Display` = `toString`),
  `LiveBody` (`to_wire`, `content_type`), `LiveRequest::{Http, Grpc}` with `freeze`. Plain Rust
  state so `http/`, `grpc/` and the runner can build and read requests without JavaScript; the
  script sees a JS facade in `js/pm.ts` that calls into it.
- `send.rs`: `prepare_call` is `send-request.ts` (shape reading, the three interpolation labels,
  auth, default content type, every `badInput` text). `HttpPort` is the seam the `http/` port
  implements: `resolve_url`, `normalize_headers`, `apply_auth`, `invoke(HttpCall, Completion)`
  (the completion may be called from any thread), `cookie`, `cookies`. `NoHttp` errs.
- `chain.rs`: `resolve_script_chain`, `has_script_of`, `ScriptOrigin`, `Protocol`, the stage sets.
  `ScriptGroup` and `RequestScript` mirror only the `GroupDefinition` / `RequestScript` fields it
  reads; the `workspace/` port should convert into them (or replace them with its own types).
- `tests.rs`: `TestResult`, `TestStatus`, `count_tests`.
- `faker.rs`: `FakerSource: DynamicSource` (see Open). `modules.rs`: allow list, bundles,
  `require` error texts.
- `js/pm.ts` + `js/build.ts`: the JS half of the shim and the bundler (see README).

## Things the next agent must know

- **How it runs.** The script is wrapped as `(async () => {` + code + `\n})()` (no extra line, so
  stack line numbers match the file), evaluated non-strict with filename
  `<requestName>:<eventName>`. Rust then drives the job queue, a timer heap and an mpsc channel
  of side-request completions itself; there is no async runtime. The interrupt handler enforces
  the deadline everywhere, so a loop after `await`, in a timer or in a `.then` is stopped
  (ADR-010). Sync stretch over the limit: `script "x" failed: Error: Script execution timed out
  after Nms` (vm's text, as `String(cause)`; corrected in the CLI front-door round); after an await: `script "x" timed out after Nms`. A promise that can never
  settle (nothing pending) fails at once with the timeout message instead of waiting it out.
- **Realms** (ADR-010, ADR-036): `[] instanceof Array` is true. Wave 3b had one realm; ADR-036
  replaced it with a module realm (pm booted with the Rust host, every `require`d library
  evaluated and cached there) and a fresh `Context` per run. `pm.js` is an ES module compiled to
  bytecode once per process and loaded into each realm (~0.4 ms); the realm is dropped after the
  run. `instanceof` holds across the two because every intrinsic constructor of both realms
  carries one shared own `Symbol.hasInstance` that compares registered constructors and
  prototypes (subclasses fall back to the ordinary check). Error text rule kept: native error
  classes (TypeError, ReferenceError, ...) print as `TypeError: msg`, every other Error as its
  message, exactly as today's output reads, whichever realm threw.
- **Globals per run.** Each run's realm is new, so globals, `var`s and patches to built-in
  prototypes do not reach the next script. The module realm snapshots its globalThis once
  (`seal()`) and is restored after every run. Library modules are memoised per `Sandbox`, like
  today's per-process memo, so `chai.use`, `moment.locale` and `_.mixin` still persist within one
  `Sandbox`; a new `Sandbox` is a clean slate. Timers are fired in whichever realm made them.
- **Function / eval.** Hidden from scripts as today; library factories receive the real ones as
  parameters, and `instantiate` exposes them on globalThis only while a library initialises
  (lodash's `runInContext` reads `globalThis.Function`). ajv compile and `_.template` work.
- **Stack size.** QuickJS's own stack limit is 1 MiB. Run the sandbox on a thread with at least
  2 MiB (the main thread and Rust test threads are fine). `Cargo.toml` builds `rquickjs-sys` at
  opt-level 2 in dev: at opt-level 0 ajv's compile overflowed that limit.
- **Not `Send`.** `Sandbox` holds `Rc`s and a QuickJS runtime: one per thread. The desktop engine
  and the runner should own one per worker.
- **Bundles.** `require` returns the browser builds bun produces with host shims: `Buffer` (bun's
  polyfill), `events` = EventEmitter, `crypto` (getRandomValues/randomBytes/randomUUID/randomInt
  over `getrandom`), `setImmediate` over the host timers. `atob` is bundled from
  `atob/node-atob.js` (its browser entry calls `window.atob`). `cheerio` is its browser build:
  the Node-only helpers (`fromURL`, `loadBuffer`, `stringStream`, `decodeStream`) are absent.
  `URL` is backed by the `url` crate; `URLSearchParams`, `TextEncoder`/`TextDecoder` live in
  `pm.ts`.
- **PropertyList values are strings.** The facade coerces with `String(v)`, `?? ""` as the TS
  does at its edges; extra fields on an entry beyond key/value/disabled are dropped (the TS kept
  them on the object). `pm.request.url = <object>` parses `String(obj)`.
- **Engine-only globals** `queueMicrotask`, `performance`, `DOMException`, `navigator` are deleted
  (a Node vm context never had them).
- **Intl** (ADR-036): `js/intl.ts` is an en-US shim installed in every realm (and the faker
  runtime): `Intl.NumberFormat`, `DateTimeFormat`, `Collator`, `PluralRules`,
  `RelativeTimeFormat`, `ListFormat`, `getCanonicalLocales`, `supportedValuesOf`, and the
  `toLocale*String` / `localeCompare` methods routed through them. Its tables (`js/intl-data.ts`)
  are generated from Node's ICU by `node rust/core-scripts-rs/js/intl-data.mjs`: CLDR en patterns,
  currencies, units, all 418 IANA zones (names, aliases, offsets and DST rules for 2010-2040), and
  a root-collation table for Latin, Greek, Cyrillic and common symbols. The local zone comes from
  `TZ`, else the `/etc/localtime` link, else UTC. `tests/intl.rs` replays 11441 answers recorded
  from Node by `js/intl-cases.mjs` (plus a per-local-zone file) and expects every one; rerun the
  recorder with `TZ` unset and with `TZ=UTC` after changing it.
- `known-diffs.jsonl` lists the measured differences against today's TypeScript (same script
  run through both), each citing ADR-003, 009, 010 or 036. Since nothing is recorded, it is
  documentation, not a gate input; `today` holds the TS output.

## What stays TypeScript, and why

Everything, for now: nothing is enabled. The TS sandbox (`node:vm`) keeps running until the
runner (wave 4) calls Rust. `expect.ts` and `vars/dynamic/` are not rewritten: they are bundled
from their TS sources into the engine, so the chai assertions and the faker tables have one
source of truth. No unit was bridged: `chain.ts` and `tests.ts` are pure, but `analyze` treats
`scripts/` as one unit (readiness 0) and both take workspace-shaped objects; their Vitest cases
are ported as cargo tests instead.

## Open

1. **Faker (open question from the task).** `FakerSource` runs the bundled faker-js 9.9 (`en`)
   in its own lazily started QuickJS context, seeded from `PREMAN_FAKER_SEED` like
   `vars/dynamic/faker.ts`, and implements `core_vars_rs`'s `DynamicSource`. The seam is the
   trait: a different answer swaps only `FakerSource`. Two consequences to decide:
   (a) `core-vars-dynamic-rs` cannot depend on it (`core-scripts-rs` -> `core-vars-rs` ->
   `core-vars-dynamic-rs` would cycle); callers pass a `FakerSource` where they interpolate. If
   that is the answer, move `faker.rs` + `dynamic.js` into a small `core-faker-rs` crate.
   (b) Today one seeded faker serves the whole process; each `FakerSource` here has its own
   sequence, so with a seed the runner must share one instance to get today's values.
2. **Who owns the `Sandbox`** (runner/desktop engine): one per run, per worker, or per
   collection run. Per collection run keeps today's module sharing; cold start is ~3 ms either way.
3. **Bytecode precompile** of the bundles (QuickJS `compile` + `include_bytes!`) would cut the
   first `require` costs further; not done, numbers above say it is not needed yet.
4. **Windows / macOS x64 CI build** of `rquickjs-sys` (ADR-009 asks for it before gating): only
   macOS arm64 was built here.

## Proposed edits (not made)

- MAP: wave 3 row, `scripts/` -> `rust/core-scripts-rs` (plain crate, not enabled); note that
  `workspace/` should convert into `chain::ScriptGroup` and `http/` implements `send::HttpPort`.
- GLOSSARY: `Sandbox` -> `core_scripts_rs::Sandbox`; pm shim -> `rust/core-scripts-rs/js/pm.ts`
  + host functions in `sandbox.rs` (not `core::scripts::host`); Sandbox module -> bundles listed
  in `core_scripts_rs::modules::BUNDLES`; add `HttpPort` (the side-request seam) and
  `FakerSource`.
- DECISIONS: record that the live request (`PropertyList`, `Url`, `LiveBody`) is Rust state
  behind a JS facade rather than JS (research sec 5 kept it in JS), because `http/`, `grpc/` and
  the runner read it from Rust; and that `expect.ts`/`vars/dynamic/` are bundled from their TS
  sources rather than ported.
- RULES: "A sandbox script's `timed out` and `failed` texts stay byte for byte; engine error
  texts (V8 vs QuickJS) may differ (ADR-003)." (already implied by the first rule; optional.)
