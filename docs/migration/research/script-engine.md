# Script engine for a pure-Rust preman

Research note, 2026-11-28. Question: preman runs user-written Postman pre-request/test scripts
(JavaScript) through `node:vm`. A pure-Rust preman still has to run that JavaScript. Which
embeddable engine should it use, what breaks, and what has to be written by hand?

Sources: every engine claim links to a primary source (crate README, docs.rs, the engine's own
repository or release page, crates.io metadata). Claims about preman link to the file. Numbers
marked _measured_ come from this checkout (`bun build`, `node`) on 2026-11-28.

---

## 1. What the sandbox exposes today

Source: `packages/core/src/scripts/sandbox.ts` (651 lines), `modules.ts`, `module-names.ts`,
`expect.ts`, `live-request.ts`, `property-list.ts`, `send-request.ts`. The whole directory is
1,939 lines.

### 1.1 Execution model

- `runInContext(wrapAsync(code), createContext(sandbox), { timeout, lineOffset: -1, filename: "<requestName>:<eventName>" })`
  (`sandbox.ts:607-613`). The user's code is wrapped in `(async () => {\n…\n})()`, so `await` works at
  the top level and every line number is shifted by one (`ASYNC_WRAPPER_LINE_OFFSET`).
- The `vm` `timeout` (default 5000 ms) only bounds the synchronous stretch up to the first `await`.
  The rest is a `Promise.race` against a host `setTimeout` deadline (`sandbox.ts:620-637`). That race
  rejects the run, but it cannot stop JavaScript that is still spinning: a `while(true){}` after an
  `await` runs as a microtask outside the `vm` timeout and blocks the process. Node documents this
  escape: https://nodejs.org/api/vm.html#timeout-interactions-with-asynchronous-tasks-and-promises
- `microtaskMode` is not set, so the context shares the host's microtask queue
  (https://nodejs.org/api/vm.html#vmcreatecontextcontextobject-options). Script promises and host
  promises (`pm.sendRequest`) interleave on one queue.
- After the body settles, the runner drains the `pm.sendRequest` calls that are still in flight
  (fire-and-forget callbacks). A failure nobody observed fails the script (`sandbox.ts:402-446`).
- Pending `setTimeout`s are cancelled when the script ends (`cancelPending`).
- `node:vm` is "not a security mechanism" (https://nodejs.org/api/vm.html). The code comment says
  the same: the timeout catches accidents, not hostile code (`sandbox.ts:267-273`).

### 1.2 Globals (the `sandbox` object, `sandbox.ts:531-603`)

| Global | Notes |
|---|---|
| `pm` | see 1.3 |
| `postman` | legacy `setEnvironmentVariable`, `getEnvironmentVariable`, `setGlobalVariable` |
| `console` | `log/info/warn/error/debug`. Each argument goes through `formatArg`: a string as is, an `Error` as `stack ?? message`, anything else `JSON.stringify(v) ?? String(v)`. **No `util.inspect`.** Lines go to the run result and the observer |
| `require` | `requireSandboxModule`, allow-list in 1.4 |
| `_`, `CryptoJS` | lazy getters that call `require("lodash")` / `require("crypto-js")` (`modules.ts:53-67`) |
| `setTimeout`, `clearTimeout` | host timers, tracked; a throw inside a callback becomes an `error` console line. **No** `setInterval`, `setImmediate`, `queueMicrotask` |
| Host-realm builtins | `Date Math JSON String Number Boolean Array Object parseInt parseFloat isNaN Error Promise Symbol Map Set WeakMap WeakSet RegExp` |
| Node/Web from the host | `Buffer atob btoa TextEncoder TextDecoder URL URLSearchParams` |
| `Function` | `undefined` |
| `eval` | `undefined` unless `safeEval` (then the context's own `eval` stays) |

Everything else (`Reflect`, `Proxy`, `Intl`, `BigInt`, `encodeURIComponent`, `escape`, typed arrays,
the error subclasses…) comes from the fresh V8 context's own intrinsics. _Measured_ in a context
built the same way: `typeof Intl === "object"`, `typeof escape === "function"`,
`typeof queueMicrotask === "undefined"`, `typeof structuredClone === "undefined"`.

**Two realms are mixed.** The names in the table resolve to the host's constructors, while
literals and engine-thrown errors use the context's intrinsics. _Measured_ with `node` 22:

```
[] instanceof Array            -> false
({}).constructor === Object    -> false
(ReferenceError) instanceof Error -> false
typeof (function(){}).constructor -> "function"   // Function is reachable anyway
```

A single-realm engine makes all of these `true`, which changes behaviour. It also explains why
`messageOf()` reports `throw new Error("nope")` as `nope` but an engine `ReferenceError` as
`ReferenceError: x is not defined`: the second one fails the host's `instanceof Error` and goes
through `String(cause)`.

### 1.3 The `pm` surface (`sandbox.ts:489-529`)

- `pm.environment`, `pm.globals`, `pm.collectionVariables`: `get has toObject set unset clear`, backed
  by the `VariableStore` scope.
- `pm.iterationData`: `get has toObject` (the `data` scope, read only).
- `pm.variables`: `get has` across scopes by precedence, `set` into `local`, `replaceIn` (runs the
  engine's `{{token}}` interpolation), `toObject` (merged scopes).
- `pm.info`: `requestName eventName iteration iterationCount`.
- `pm.request`: a `LiveHttpRequest` or `LiveGrpcRequest` (`live-request.ts`). These are classes with
  `#private` fields, getters and setters, a `Url` with Postman parsing and re-serialisation rules,
  `Proxy`-wrapped `host` and `path` arrays, `LiveBody` (`mode raw urlencoded`, `toWire`), and
  `PropertyList` (`add upsert remove get has count idx all each map filter toObject toJSON enabled`).
  After the send, `freeze()` makes every setter throw `pm.request is read-only after the request has
  been sent`.
- `pm.cookies`: `get has toObject` over the run's `CookieJar`.
- `pm.sendRequest(input, callback?)`: does real HTTP through `invokeHttp` with the shared jar, store,
  TLS material and abort signal. It returns a thenable (not a `Promise`) that records whether the
  script looked at the result. It is limited to 10 calls per script.
- `pm.require`: same as global `require`.
- `pm.expect`: chai 5's `expect`, with `truncateThreshold = 400`, `includeStack = false`, and a
  plugin that adds `status`, `header`, `metadata` and `trailer`, and overrides chainable `include`
  for message lists (`expect.ts:174-250`).
- `pm.test(name, fn)`, `pm.test.skip`, `pm.test.todo`: synchronous only. A `fn` that takes an
  argument, or returns a thenable, is recorded as failed with `ASYNC_TEST_MESSAGE`.
- `pm.response` (post-response only). HTTP: `code status message responseTime responseSize headers
  text() json()`. gRPC adds `metadata trailers messages` (a `MessageList`). Both have a
  non-enumerable `to` getter that returns `expect(response).to`. gRPC also gets `pm.message`.

Host services the shim calls: `VariableStore` (get, getIn, set, unset, snapshot, has),
`interpolate`, `CookieJar`, `sendScriptRequest` → `invokeHttp`, `Buffer.byteLength`, and the
observer callbacks.

### 1.4 `require()` (`module-names.ts`, `modules.ts`)

Allow-list: `ajv atob btoa chai cheerio crypto-js csv-parse/lib/sync lodash moment tv4 uuid
xml2js`. (`ajv` and `csv-parse` also count, not only the nine in the brief.)
`csv-parse/lib/sync` is aliased to `csv-parse/sync`. `chai` returns the already-configured instance.
Modules are loaded with `createRequire` **in the host realm, under full Node**, and memoised in a
**module-level** `Map`. So one lodash/moment/chai instance is shared by every script in the process.
`moment.locale("fr")` or `_.mixin()` in one script is visible to the next.

Versions in the lockfile: ajv 8.20.0, atob 2.1.2, btoa 1.2.1, chai 5.3.3, cheerio 1.0.0,
crypto-js 4.2.0, csv-parse 6.2.1, lodash 4.18.1, moment 2.30.1, tv4 1.3.0, uuid 9.0.1, xml2js 0.6.2
(`node_modules/.bun/`).

Node built-ins the libraries reach today because they run under Node (_measured_ with grep over
`node_modules/.bun/*`):

| Library | Node dependency | Without Node |
|---|---|---|
| lodash | `require('util')` only behind a feature probe | pure JS. `_.template` uses `Function(...)` |
| moment | none. Uses `.substr` 14× (Annex B) | pure JS |
| crypto-js | `require('crypto')` inside `try`, only when `globalThis.crypto` is missing (`core.js:50-55`) | needs `crypto.getRandomValues` for `random`/`WordArray.random` |
| tv4 | none | pure JS |
| uuid 9 | node build uses `crypto.randomUUID` / `randomFillSync` | browser build (`exports.browser`) needs `crypto.getRandomValues` |
| atob / btoa | `Buffer.from(…, 'base64')` (`node-atob.js:4`, `btoa/index.js:7-10`) | alias to native `atob`/`btoa`, or a `Buffer` polyfill |
| chai 5 | none (ESM only) | pure JS; must be bundled from ESM |
| xml2js | `events` (Parser extends EventEmitter), `timers.setImmediate` (async mode), `sax` → `stream` in `try` | needs `events` + `buffer` + `stream` polyfills and `setImmediate` |
| cheerio 1.0.0 | main entry pulls `undici`, `node:stream`, `fs` | the browser build / `cheerio/slim` avoids them |
| ajv 8 | none, but compiles validators with `new Function(...)` (`dist/compile/index.js:89`) | needs `Function`/eval in its realm |
| csv-parse/sync | `Buffer` throughout, `events`/`stream` for the streaming API | needs a `Buffer` polyfill |

_Measured_ browser bundles (`bun build --target=browser --minify`, one file per module, Node
built-ins replaced with bun's browser polyfills):

| module | bytes | | module | bytes |
|---|---:|---|---|---:|
| lodash | 73,835 | | xml2js (+events/stream/buffer polyfills) | 231,784 |
| moment | 63,077 | | cheerio (browser) | 286,795 |
| crypto-js | 71,891 | | cheerio/slim | 120,582 |
| chai | 73,668 | | ajv | 116,852 |
| tv4 | 29,422 | | csv-parse/sync (+buffer) | 28,293 |
| uuid | 11,595 | | atob + btoa | 1,188 |

That is about 0.99 MB of minified JavaScript for all of them (0.82 MB with `cheerio/slim`). Every
module bundled without an error, so **none of them needs a real Node runtime once bundled for the
browser.** What remains is `Buffer`, `EventEmitter`, `stream` (polyfilled in JS), plus
`crypto.getRandomValues`, `setImmediate`/`setTimeout`, and `Function`/eval, which the engine or host
must provide.

---

## 2. Engines

### 2.1 V8 through `deno_core` / `v8` (rusty_v8)

- **What it is.** `v8` is the Rust binding to V8's C++ API. Its major version follows Chrome's, with
  a new major every 4 weeks (https://github.com/denoland/rusty_v8/blob/main/README.md#versioning).
  The latest release is v152.2.0, 2026-08-20 (https://github.com/denoland/rusty_v8/releases/tag/v152.2.0,
  https://crates.io/crates/v8). `deno_core` (0.413.0, 2026-10-21, https://crates.io/crates/deno_core)
  adds `JsRuntime`, an event loop "it is user's responsibility to drive … in the context of Rust's
  future executor", and `op2` Rust↔JS ops (https://github.com/denoland/deno/blob/main/libs/core/README.md).
  The old `denoland/deno_core` repo has been merged into `denoland/deno`
  (https://github.com/denoland/deno_core).
- **ES compliance.** Same engine as Node and Chrome, so the closest match to today's behaviour.
- **Async.** `Isolate::perform_microtask_checkpoint`, `set_microtasks_policy`, `enqueue_microtask`
  (https://docs.rs/v8/latest/v8/struct.Isolate.html). `deno_core` maps async Rust ops onto promises
  and pumps them in `run_event_loop` (README above).
- **Node built-ins.** None at this layer: "TypeScript support and lots of other functionality are not
  available at this layer" (deno core README). `URL`, `TextEncoder`, `atob`, timers and `console`
  live in other Deno extension crates or must be written by hand.
- **Intl/ICU.** ICU data ships separately as `deno_core_icudata`, "Raw ICU data for use with
  deno_core", a 4.6 MB compressed crate (https://crates.io/crates/deno_core_icudata).
- **Build.** The default build downloads a prebuilt static lib from GitHub releases. Building from
  source (`V8_FROM_SOURCE=1`) needs Python 3, curl, libclang 21.1+, glib dev files on Linux, Xcode on
  macOS, and Chromium's pinned libclang on Windows. Offline builds use `RUSTY_V8_MIRROR`,
  `RUSTY_V8_ARCHIVE` and `RUSTY_V8_ARCHIVE_SHA256`
  (https://github.com/denoland/rusty_v8/blob/main/README.md#binary-build). The README notes V8 "often
  takes 30 minutes to compile".
- **Targets and size.** Prebuilt archives for v152.2.0, gzipped static libs
  (https://github.com/denoland/rusty_v8/releases/tag/v152.2.0): aarch64-apple-darwin 38.8 MiB,
  x86_64-apple-darwin 38.6 MiB, x86_64-unknown-linux-gnu 37.9 MiB, aarch64-unknown-linux-gnu
  36.7 MiB, x86_64-pc-windows-msvc 38.1 MiB, aarch64-pc-windows-msvc 37.1 MiB (also musl, riscv64,
  iOS). That covers all five requested targets. Cross-compiling means downloading the
  target's archive; source cross-builds need `RUSTY_V8_BINDGEN_RESOURCE_DIR` / `RUSTY_V8_GLIBC_PREFIX`
  (README). The linked size was not measured here. It will be tens of MB, against a few hundred KB
  for QuickJS (2.2).
- **Sandboxing.** Heap limits through `CreateParams::heap_limits` / `set_max_old_generation_size_in_bytes`
  (https://docs.rs/v8/latest/v8/struct.CreateParams.html). Runaway code is stopped from another
  thread with `Isolate::terminate_execution`, and `add_near_heap_limit_callback` /
  `set_oom_error_handler` handle memory exhaustion. `set_modify_code_generation_from_strings_callback`
  can veto `eval`/`Function` (https://docs.rs/v8/latest/v8/struct.Isolate.html).
- **Performance.** JIT. Startup can use snapshots (`startup_snapshot`,
  https://docs.rs/deno_core/latest/deno_core/struct.RuntimeOptions.html), which suits preloading
  ~1 MB of library code.
- **Maintenance.** Very active, but the API churns with a major version every 4 weeks (README).

### 2.2 QuickJS-ng through `rquickjs`

- **What it is.** rquickjs 0.14.0 (2026-09-18, https://crates.io/crates/rquickjs) is a high-level
  binding to QuickJS-NG (https://github.com/DelSkayn/rquickjs/blob/master/README.md). QuickJS-ng is
  a maintained fork of Bellard's QuickJS. Its latest release is v0.18.0, 2026-11-01
  (https://github.com/quickjs-ng/quickjs/releases/tag/v0.18.0), and it averages a release every
  2 months, with test262 run on every change and each PR tested in 50+ configurations
  (https://github.com/quickjs-ng/quickjs/blob/master/docs/docs/diff.md).
- **ES compliance.** "Aims to support the latest available ECMAScript features", with progress
  tracked on test262.fyi
  (https://github.com/quickjs-ng/quickjs/blob/master/docs/docs/es_features.md). NG adds resizable
  ArrayBuffer, Float16Array, WeakRef, FinalizationRegistry, iterator helpers, `Promise.try`,
  `Error.isError`, set operations, and V8's `Error.captureStackTrace` / `prepareStackTrace` /
  `stackTraceLimit` (diff.md). The rquickjs README still says "ES2020" in text inherited from the
  original QuickJS, so treat that as stale. **No Intl:** "Due to size constraints it is unlikely
  QuickJS will ever support the Intl APIs" (es_features.md).
- **Async.** The `futures` feature turns "ES6 Promises … [into] Rust futures and vice versa" and
  works with "almost any async runtime" (README). `Runtime::execute_pending_job` / `is_job_pending`
  drive the job queue by hand, and `AsyncRuntime::idle` drives it to completion
  (https://docs.rs/rquickjs/latest/rquickjs/struct.Runtime.html,
  https://docs.rs/rquickjs/latest/rquickjs/struct.AsyncRuntime.html). Features are listed in
  https://github.com/DelSkayn/rquickjs/blob/master/Cargo.toml (`full-async = ["full", "futures"]`).
- **Node built-ins.** "This crate doesn't aim to provide system and web APIs". For those, the README
  points to AWS LLRT Modules and rquickjs-extra (README). LLRT Modules provides partial Node and
  WinterTC modules as separate crates (`llrt_buffer`, `llrt_crypto`, `llrt_console`, `abort`,
  `assert`…), each marked ⚠️ partial
  (https://github.com/awslabs/llrt/blob/main/llrt_modules/README.md). The README says to use it as a
  path dependency, though `llrt_modules` 0.8.1-beta is on crates.io (https://crates.io/crates/llrt_modules).
  LLRT itself says "All dependencies should be bundled for a `browser` platform" and calls itself
  experimental (https://github.com/awslabs/llrt/blob/main/README.md). That is the bundling approach
  measured in 1.4.
- **Bundling JS.** The `embed` macro bundles JS modules as bytecode, and custom module
  resolvers/loaders are supported (README). Intrinsics can be chosen one by one (`Eval`, `Date`,
  `RegExp`, `Promise`, `Proxy`…), so a context can be built without `Eval`
  (https://docs.rs/rquickjs/latest/rquickjs/context/intrinsic/index.html).
- **Build.** Compiles QuickJS's C sources, so it needs a C compiler. It ships pregenerated bindings
  for a list of targets, and anything else needs the `bindgen` feature (README "Supported
  platforms"). From that table: x86_64/aarch64 linux-gnu and musl are shipped and tested;
  x86_64-apple-darwin is shipped and tested; aarch64-apple-darwin is shipped but **not tested** in
  rquickjs CI; x86_64-pc-windows-msvc is shipped and tested but listed as "❌ experimental" in
  QuickJS's own column; x86_64-pc-windows-gnu is shipped, tested and supported. QuickJS-ng itself
  lists Windows ≥7 with VS ≥2022 or Clang, and macOS ≥11
  (https://github.com/quickjs-ng/quickjs/blob/master/docs/docs/supported_platforms.md).
  Cross-compiling needs a C cross toolchain for the target (the `cc` crate's usual
  requirement), not a downloaded blob.
- **Size.** "210 KiB of x86 code for a simple hello world program" (rquickjs README, quoting
  QuickJS). Add the ~1 MB library prelude, stored as bytecode or source.
- **Sandboxing.** `set_memory_limit` (a no-op with the `rust-alloc` feature or a custom allocator),
  `set_max_stack_size`, `set_gc_threshold`, and `set_interrupt_handler`: "If the provided closure
  returns true the interpreter will raise an uncatchable exception"
  (https://docs.rs/rquickjs/latest/rquickjs/struct.Runtime.html). That handler fires inside
  microtasks too, so it closes the post-`await` infinite-loop hole from 1.1.
- **Performance.** Interpreter only: "being an interpreter limits the performance in comparison with
  other engines which use a JIT", partly offset by opcode fusion and inline caches (diff.md). Very
  low startup: a whole runtime lifecycle takes "less than 300 microseconds" (rquickjs README).
  Scripts here are short and dominated by I/O, so startup matters more than peak speed.
- **Maintenance.** Bindings are "feature complete, mostly stable", and the error-handling API may
  still change. `parallel` is experimental (README).

### 2.3 Boa (`boa_engine`)

- **What it is.** A JavaScript engine written in Rust. Its README calls it an "experimental
  JavaScript lexer, parser and interpreter" (https://github.com/boa-dev/boa/blob/main/README.md).
  v0.22 shipped 2026-08-28 (https://github.com/boa-dev/boa/releases/tag/v0.22,
  https://crates.io/crates/boa_engine).
- **ES compliance.** 95.60% of test262 as of v0.22 (release notes). The same release added
  `Error.prototype.stack` and turned Temporal on by default (release notes), so `stack` is brand new.
  **Annex B is a non-default feature** (`annex-b = ["boa_ast/annex-b", "boa_parser/annex-b"]`; the
  defaults are `float16 xsum temporal`, https://github.com/boa-dev/boa/blob/main/core/engine/Cargo.toml).
  `String.prototype.substr` is behind `#[cfg(feature = "annex-b")]`
  (https://github.com/boa-dev/boa/blob/main/core/engine/src/builtins/string/mod.rs), and so are
  `escape`/`unescape` (https://github.com/boa-dev/boa/blob/main/core/engine/src/builtins/mod.rs).
  moment calls `.substr` 14 times (1.4), so preman must enable `annex-b`.
- **Intl.** Optional, through `intl` or `intl_bundled` (ICU4X with a bundled data provider)
  (Cargo.toml above).
- **Async.** A `JobExecutor` trait for custom event loops, with `PromiseJob`, `TimeoutJob` and
  `NativeAsyncJob` (Futures) job types. `SimpleJobExecutor` "will block on any async job queued"
  (https://docs.rs/boa_engine/latest/boa_engine/job/index.html).
- **Web APIs.** `boa_runtime` re-exports `console`, `base64` (atob/btoa), timers, microtask and
  structured clone from `boa_wintertc`, and has `text` (TextEncoder/Decoder), `url`, `fetch` and
  `abort` modules (https://github.com/boa-dev/boa/blob/main/core/runtime/src/lib.rs). v0.22 notes list
  AbortController, atob/btoa and console additions. There is no `Buffer`, `events` or `stream`.
- **Build and targets.** Pure Rust, so no C or C++ toolchain and no download. It cross-compiles
  wherever rustc does, including wasm (README "Web Assembly"). An optional `jsvalue-enum` feature
  exists for platforms where NaN-boxing pointer assumptions fail (Cargo.toml).
- **Sandboxing.** `RuntimeLimits`: `loop_iteration_limit`, `recursion_limit`, `stack_size_limit`
  (https://docs.rs/boa_engine/latest/boa_engine/vm/struct.RuntimeLimits.html). These are counters,
  not a wall clock and not a memory cap. A wall-clock deadline would have to come from the job
  executor plus the loop counter.
- **Performance.** Interpreter, with nightly comparisons against other engines at
  https://boajs.dev/benchmarks. Not measured here. Expect the slowest of the three.
- **Size.** Not published. Must be measured, and it grows with `intl_bundled`.

### 2.4 Other options considered

- **SpiderMonkey (`mozjs` 0.28.0, 2026-11-25)**: battle-tested in Servo, tracks ESR 153, supports
  prebuilt archives through `MOZJS_ARCHIVE` (https://github.com/servo/mozjs/blob/main/README.md,
  https://crates.io/crates/mozjs). It has V8's weight (C++, large lib) without V8's embedding
  ecosystem for this use. Not recommended.
- **Nova (`nova_vm` 1.0.0, 2026-03-15)**: a Rust engine that is "lightweight, modular, and easy to
  embed", where "interpreter performance is … not yet a high priority"
  (https://github.com/trynova/nova/blob/main/README.md, https://crates.io/crates/nova_vm). Too young
  to carry chai, ajv and cheerio for real users.
- **Keep Node** (sidecar or Electron utility process): no port at all, but it contradicts "pure
  Rust". Note that the desktop app stays Electron under ADR 001
  (`docs/decisions/001-electron-not-tauri.md`), so the desktop could keep `node:vm` even if the CLI
  goes native.

### 2.5 Side by side

| | V8 (`deno_core`/`v8`) | QuickJS-ng (`rquickjs`) | Boa |
|---|---|---|---|
| Spec | current V8 = Node parity | latest ES, no Intl | 95.6% test262, Annex B opt-in |
| Promise/job queue | microtask checkpoint, `run_event_loop` | `execute_pending_job`, futures interop | `JobExecutor`, async jobs |
| Libraries bundled as browser JS | yes | yes (LLRT's model) | yes, with `annex-b` |
| Built-in Web/Node APIs | none in core | none; LLRT modules (partial) | console, atob/btoa, timers, URL, TextEncoder |
| Binary cost | ~37-39 MiB gz static lib per target | ~210 KiB engine | pure Rust, unmeasured |
| Build | prebuilt download (or 30-min source build) | C compiler | rustc only |
| 5 targets | all prebuilt | all shipped; mac-arm64 untested, MSVC "experimental" | wherever rustc runs |
| Kill runaway code | `terminate_execution` | interrupt handler | loop/recursion counters |
| Memory cap | heap limits | `set_memory_limit` | none |
| Speed | JIT | fast-start interpreter | slow interpreter |

---

## 3. Recommendation

**Use rquickjs (QuickJS-ng), with the libraries and the `pm` shim bundled as browser JavaScript.**

Why:
1. The workload is short scripts, a few assertions and a token fetch. Startup cost and binary size
   matter more than JIT speed, and QuickJS starts a runtime in under 300 µs
   (https://github.com/DelSkayn/rquickjs/blob/master/README.md).
2. It is the only option that has an uncatchable interrupt *and* a memory limit
   (https://docs.rs/rquickjs/latest/rquickjs/struct.Runtime.html) at a few hundred KB. That fixes the
   post-`await` infinite loop that `node:vm` cannot stop (1.1).
3. A C compiler is a much smaller build dependency than a 38 MiB downloaded blob per target, and it
   fits ADR 062's model of optional native builds (`docs/decisions/062-rust-ports-are-optional-native-builds.md`).
4. Promise↔future interop matches the async `pm.sendRequest` design.
5. Every sandbox library bundles for the browser and LLRT already runs this way in production-like
   settings (https://github.com/awslabs/llrt/blob/main/README.md).

Gates before committing to it: run the existing `test/sandbox.test.ts` and `test/modules.test.ts`
cases through the Rust engine. Build and test aarch64-apple-darwin in CI, because rquickjs marks it
untested. Prove x86_64-pc-windows-msvc, or ship windows-gnu, because QuickJS marks MSVC experimental
(README platform table).

**Choose V8 instead** if byte-for-byte parity with today's error messages, `Intl`, `Date.toString`
and RegExp behaviour is a hard requirement. V8 is the engine `node:vm` already uses, but the
footprint (https://github.com/denoland/rusty_v8/releases/tag/v152.2.0) and the 4-weekly major bumps
are the price. **Do not choose Boa** for now: it is self-described as experimental, it fails ~4.4%
of test262, `Error.stack` landed only in v0.22, and it has no wall-clock or memory cap
(https://github.com/boa-dev/boa/releases/tag/v0.22,
https://docs.rs/boa_engine/latest/boa_engine/vm/struct.RuntimeLimits.html). It is the fallback if
"no C toolchain" ever becomes a hard rule.

---

## 4. Semantic traps (what will differ from `node:vm`)

1. **Realms.** Today `[] instanceof Array` and `engineError instanceof Error` are `false`
   (_measured_, 1.2). One realm makes them `true`. Also, `messageOf` drops the `TypeError:` prefix
   for engine errors once they become `instanceof Error`. That changes the text of
   `script "x" failed: …` and of failed-test errors.
2. **Engine error messages.** `undefined.foo` gives `Cannot read properties of undefined (reading
   'foo')` in V8 (_measured_). QuickJS and Boa word it differently. These strings reach `pm.test`
   failures, `PremanError` messages, JUnit and the desktop console. Messages generated by chai and
   the libraries are identical, because they are library JavaScript.
3. **Stacks.** `console.log(err)` prints `err.stack` (`formatArg`). V8 prints
   `Error: boom\n    at Req:test:9:13` (_measured_). QuickJS-ng has its own frame format (with V8's
   `prepareStackTrace` API available, diff.md), and Boa only has `stack` since v0.22. The `-1` line
   offset for the async wrapper and the `<requestName>:<eventName>` filename have to be reproduced by
   hand (QuickJS has no `lineOffset`: subtract one, or wrap without a leading newline).
4. **Intl and locale.** QuickJS-ng has no `Intl` (es_features.md). `(1234.5).toLocaleString()` is
   `1,234.5` today (_measured_), and `toLocaleString`, `localeCompare` and `Intl.NumberFormat/DateTimeFormat`
   either change or disappear. moment does not use `Intl` (0 references, 1.4). tv4 uses
   `toLocale*` once.
5. **Date.** `String(new Date(0))` is `Thu Jan 01 1970 08:00:00 GMT+0800 (Indochina Time)` today
   (_measured_): the zone name comes from V8's ICU. QuickJS formats it without ICU and takes the zone
   from the C library. Under wasm it is always UTC
   (https://github.com/DelSkayn/rquickjs/blob/master/README.md#wasm32-unknown-unknown). Parsing
   non-ISO strings with `Date.parse` is implementation-defined, and moment falls back to `new Date(str)`
   for those, so `moment("Nov 28 2026")` can differ.
6. **RegExp.** Each engine has its own regexp implementation (V8 Irregexp; QuickJS libregexp; Boa
   uses the `regress` crate, https://github.com/boa-dev/boa/blob/main/core/engine/Cargo.toml).
   Standard syntax agrees, but catastrophic-backtracking timing and very new flags may not. The
   interrupt handler covers runaway patterns in QuickJS.
7. **`Buffer`.** Today it is Node's real `Buffer`, from the host realm. A polyfill (bun's or
   feross/buffer, or LLRT's `llrt_buffer`, marked partial) must cover the encodings scripts use
   (`base64`, `base64url`, `hex`, `latin1`/`binary`, `utf8`) and `Buffer.byteLength`.
8. **Console formatting.** Preman does **not** use `util.inspect`, only `JSON.stringify ?? String`,
   so most output stays the same. Differences come from `Error.stack` (3) and from `String(fn)`:
   QuickJS can strip function source when compiling to bytecode, so `embed`ded code may print
   differently.
9. **Shared module instances.** Today one memoised lodash/moment/chai instance is shared by every
   script in the process (1.4). A fresh context per script resets `moment.locale`, `_.mixin` and
   `chai.use`. Keeping one context per run (or process) keeps today's leak. Choose on purpose.
10. **`Function`/`eval` hiding.** Today the global is hidden but `(()=>{}).constructor` still
    reaches a working `Function` (_measured_), and ajv and lodash's `_.template` need it in their own
    realm. In one realm, either keep `Eval` and hide only the globals (same as today), or load the
    libraries before deleting the globals. Without `Eval`, ajv breaks.
11. **Timers and the job queue.** Only `setTimeout`/`clearTimeout` are exposed. `xml2js` async mode
    needs `setImmediate` inside the bundle. The host must reproduce the drain order: script body,
    then in-flight `sendRequest`s, then cancel timers, all inside one deadline. Callback timing
    against microtasks now depends on the Rust loop, not libuv.
12. **The thenable from `pm.sendRequest`** is not a `Promise` today. Keep it that way, or
    `instanceof Promise` checks in scripts change.
13. **Host-backed objects.** `pm.response.json()` and `PropertyList` results are host-realm objects
    today (so `x instanceof Array` is `true` for those, unlike literals). In a single realm
    everything agrees.
14. **Timeouts get stricter.** An interrupt handler stops a post-`await` infinite loop that today
    hangs the process. That is a deliberate improvement, but tests must expect the new error.

---

## 5. What has to be written by hand

Split: the `pm` shim stays **JavaScript**, bundled with the libraries. Rust supplies a small set of
host functions. Rewriting `PropertyList`, `Url`, the chai plugin and the `pm.test` bookkeeping in
Rust would mean re-implementing JS-visible semantics (getters, `Proxy`, `#private`, freeze) through
a binding layer for no gain. Most of the TypeScript can be transpiled as is.

| Piece | Where | Size estimate |
|---|---|---|
| Library prelude: one build step that bundles the 12 modules for the browser into lazy factories, with `Buffer`/`events`/`stream` polyfills; embedded as bytecode | build script + generated JS | ~1 MB generated; ~100 lines of build glue |
| `pm` shim: `sandbox.ts` JS-side logic (scope facades, `pm.test`, response facades, sendRequest thenable/drain, console formatting), `live-request.ts`, `property-list.ts`, chai plugin from `expect.ts`, `require` allow-list | bundled JS, transpiled from today's TS | ~1,100 lines reused, ~150 lines changed (realm, errors, host calls) |
| Host ops: store `get/getIn/set/unset/snapshot/has`, `interpolate`/`replaceIn`, cookies `get/has/toObject`, console sink, test sink, side-request record | Rust | ~250 lines |
| `pm.sendRequest` async op: input shape → `invokeHttp` (the Rust HTTP port) → response, cancellation, 10-call cap | Rust | ~150 lines plus the HTTP port itself |
| Event loop: job pumping, `setTimeout`/`clearTimeout`/`setImmediate`, drain, cancel-on-exit, wall-clock deadline via interrupt handler, memory limit | Rust | ~250 lines |
| Web globals not in QuickJS: `atob`/`btoa`, `TextEncoder`/`TextDecoder`, `URL`/`URLSearchParams`, `crypto.getRandomValues` (from LLRT modules, or a JS polyfill plus Rust RNG) | Rust or JS polyfill | ~100-300 lines, or LLRT crates |
| Error mapping: JS exception → `PremanError` with `abortsGroup`, gathered logs/tests as details, line-offset fix, timeout wording | Rust | ~150 lines |
| Parity tests: port `test/sandbox.test.ts` / `test/modules.test.ts` cases into a dual-run harness (TS vs Rust), plus a fixture per trap in section 4 | tests | ~400 lines |

Total: about **1,000-1,300 lines of new Rust**, about **1,100 lines of JavaScript reused** from
today's TypeScript, and a generated library bundle. Expect most of the effort to go into section 4,
not into the binding code.
