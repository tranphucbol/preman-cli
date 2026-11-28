# Wave 5a: the runner and the run side of `api/`

Branch `rust/wave-5a-runner`. Ports `packages/core/src/runner.ts` and
`packages/core/src/api/{run,events,bodies,select,selection}.ts`.

## Commits

| Commit | What |
| --- | --- |
| `ef0775b` feat(rust): port api select/selection | `core-api-rs` only: `src/select.rs`, `src/selection.rs`, `tests/select.rs` (14). Wave 5b cherry-picks this one. |
| `eb76c7a` refactor(rust): core-data-rs bindings and arbitrary_precision behind a default napi feature | so a plain rlib can depend on it without turning on `serde_json/arbitrary_precision` for the whole build |
| `fab9b3c` feat(rust): keep-alive ConnectionPool in core-http-rs transport (ADR-011 amendment) | `core-http-rs/src/port/pool.rs`, `HttpInvokeOptions.pool`, `tests/pool.rs` (3) |
| `19b8320` feat(rust): core-runner-rs ... | the new crate, the TS recorder, the replay test, `tests/bodies.rs` |
| `c555f66` test(rust): core-runner-rs events/select/cancel tests ... | `tests/events.rs`, `tests/protocol.rs` |
| last | `examples/bench.rs`, `record/bench.ts`, this file |

## Crates and files

### `rust/core-api-rs` (edits in their own commit)

- `src/select.rs`: `trait SelectionPort { pick_request(&[RunTarget], Option<&str>) ->
  Result<RunTarget, PremanError>; pick_environment(&[EnvironmentEntry]) -> Result<EnvironmentEntry,
  PremanError> }`, synchronous on purpose (a GUI port blocks the run thread while the window asks);
  `FailOnAmbiguity` + `FAIL_ON_AMBIGUITY`, the one ambiguity escape, with TS's messages.
- `src/selection.rs`: `CLI_CERT_LABEL`, `CONFIG_CERT_LABEL`, `NO_ENVIRONMENT_WARNING`,
  `enum EnvironmentChoice { Unchosen /* undefined */, NoEnvironment /* null */, Named(String) }`,
  `select_target`, `select_environment`.

### `rust/core-data-rs`

`[features] default = ["napi"]`; `napi` carries `napi`, `napi-derive`, `futures` and
`serde_json/arbitrary_precision`. Bindings sit in `#[cfg(feature = "napi")] pub mod bindings`
(`record/napi-feature.py` re-applies that after a `rust-anything refresh`). `port::load(path) ->
Result<Value, PremanError>` is public now. Gate passes; port.rs did not grow.

### `rust/core-http-rs`

`ConnectionPool` (ADR-011 amendment): idle sockets keyed `scheme://host:port`, at most 8 per
origin, idle for the server's `Keep-Alive: timeout=N` less 1 s (not parked when N <= 1), else 5 s
like Node's global agent. A socket is parked only when the body framing ended cleanly (not EOF
framing, not a stream, not cut short), the head is persistent (HTTP/1.1, no `Connection: close`),
the status is not 101 and the request did not ask to close. A parked socket that answers nothing is
dropped and the request redialled once. `HttpInvokeOptions.pool: Option<&ConnectionPool>`;
`None` keeps the old dial-per-hop behaviour (every existing caller passes `None`). One pool serves
one tokio runtime and one `TlsCertOptions` (sockets belong to the runtime that opened them), so
`HttpEngine` (pm.sendRequest, a runtime per call) does not get it. Gate passes (size 3.0x of
3.0x+50: about 87 lines of headroom left).

### `rust/core-runner-rs` (new, plain rlib, not bridged)

| File | Ports |
| --- | --- |
| `src/run.rs` | `api/run.ts`: `RunSelectionArgs`, `RunPorts`, `RunSelectionResult`, `run_selection`, `resolve_iterations` |
| `src/runner.rs` | `runner.ts`: `RunOptions`, `Machine` (what one run owns), `run_request`, `run_group`, `extract_return_code`, `is_business_success`, `new_store`, `persist` |
| `src/grpc.rs`, `src/http.rs` | `runGrpcRequest`, `runHttpRequest` (incl. `syncFinalHttpRequest`, the stream sink) |
| `src/scripts.rs` | `scriptSink` with the propagate/record throw policies |
| `src/emit.rs` | `requestEvents` and the script observer that streams console/test/side-request events |
| `src/events.rs` | `api/events.ts`: `RunEventSink`, `flatten_headers`; the event types are `preman-protocol`'s |
| `src/bodies.rs` | `api/bodies.ts`: `BodyStore` |
| `src/outcome.rs` | the outcome types, `aggregate_tests`, `aggregate_exit` |
| `src/faker.rs` | `SharedFaker`, the one process-wide `FakerSource` (ADR-035) |

## Public API (desktop engine and CLI)

```rust
use core_runner_rs::{run_selection, RunSelectionArgs, RunPorts, RunSelectionResult,
    RunEventSink, RunEvent, BodyStore, AbortSignal, SelectionPort, EnvironmentChoice};

pub fn run_selection(args: &RunSelectionArgs, ports: RunPorts<'_>)
    -> Result<RunSelectionResult, PremanError>;

pub struct RunSelectionArgs {          // Default; field per TS RunSelectionArgs
    pub dir: String, pub selector: Option<String>, pub env: EnvironmentChoice,
    pub url: Option<String>, pub tls: Option<bool>, pub tls_certs: TlsCertInput,
    pub cert_base_dir: String, pub timeout_ms: u64, pub run_timeout_ms: u64,
    pub script_timeout_ms: u64, pub iteration_count: Option<u32>,
    pub iteration_data: Option<String>, pub delay_request_ms: u64,
    pub vars: IndexMap<String, String>, pub save: bool, pub prefer_descriptor: bool,
    pub bail: bool, pub working_dir: Option<String>, pub insecure_file_read: bool,
    pub safe_eval: bool,
}
pub struct RunPorts<'a> {              // Clone + Default; every port optional, as in TS
    pub select: Option<&'a dyn SelectionPort>,          // None = FAIL_ON_AMBIGUITY
    pub sink: Option<Arc<dyn RunEventSink>>,            // events, live
    pub bodies: Option<Arc<Mutex<BodyStore>>>,          // response-body only when present
    pub signal: Option<AbortSignal>,                    // cancel
}
pub struct RunSelectionResult {
    pub outcome: Option<RunOutcome>,      // single request
    pub group: Option<GroupRunOutcome>,   // collection or folder
    pub exit_code: Exit,                  // 0-4, worst outcome for a group
    pub warnings: Vec<String>,
}
pub trait RunEventSink: Send + Sync { fn run_id(&self) -> &str; fn emit(&self, event: RunEvent); }
```

- `run_selection` blocks. Selection, environment, config and certificates resolve on the caller's
  thread (so a `SelectionPort` may block it); the requests then run on one dedicated thread
  (`preman-run`, 8 MiB stack) that owns the `Sandbox`, a current-thread tokio runtime, the
  `ConnectionPool`, one `CookieJar` and `SharedChannels`. Call it from a worker thread in the
  desktop engine, not from an async task.
- Cancel: `AbortSignal::abort()` from any thread. The request on the wire ends as a transport
  failure (`the request was cancelled` for HTTP, `CANCELLED` for gRPC); a group enters no further
  request and reports `bail_reason: Cancelled`. As in TS, a running script and the
  `--delay-request` wait are not interrupted.
- Events are `protocol::run::RunEvent` (`rust/desktop/protocol`, crate `preman-protocol`): the
  runner depends on that crate by path and emits its types directly, so the engine forwards them
  without converting. `emit` is called from the run thread, in order.
- `BodyStore` (`head`, `window`, `search`, `format`, `release`, `publish`) is the one the
  desktop's `bodies.rs` duplicates; the engine can switch to `core_runner_rs::BodyStore` and share
  the `Arc<Mutex<_>>` it passes in `RunPorts.bodies` with its body requests.
- Errors: a thrown `PremanError` carries `exit_code` (`Exit::Cli` for build/selection errors). A
  single request that throws still emits `response-failure` (stage build), `request-end` and
  `run-end` with exit 1 before `run_selection` returns the error, as TS does.

## Settled points, as implemented

- **Sandbox**: one per `run_selection` (single request or whole group), on the run thread above;
  loaded modules are shared within the run, each script gets a fresh realm (ADR-036). The code
  said nothing against this.
- **HTTP**: the run's `ConnectionPool` is passed into every `invoke_http` of the run; the pool
  lives and dies with the run (Node's global agent outlives it; nothing observable differs).
- **gRPC**: `GrpcEngine::new(Arc::new(SharedChannels::default()))` per run.
- **Faker**: `SharedFaker` sends each generator call to one process-wide thread (`preman-faker`)
  that owns the only `FakerSource::from_env()`. With `PREMAN_FAKER_SEED` the sequence is
  continuous across requests and runs of one process, as in TS.
- **Exit mapping** in the runner: gRPC `!ok` 2, `return_code` present and not `OK`/`1` 3, failed
  tests 4; HTTP no response 2, `!ok` 3, failed tests 4; group: error > transport > business > test,
  a run-budget timeout raises to transport unless already 1.
- **Events**: share a crate (no conversion layer).

## Proof

Not bridged: `runSelection` needs servers, ports, a sink and a body store, and nothing in it is a
pure unit worth a napi bridge; the pure helpers (`extractReturnCode`, `isBusinessSuccess`,
`resolveIterations`, `flattenHeaders`) are covered by the end-to-end replay. So the proof is TS
recordings replayed in cargo tests, as earlier plain crates did. No `known-diffs.jsonl`: nothing
needed one.

- `tests/replay.rs`: the 20 scenarios of `fixtures/scenarios.json` (HTTP group, save, bail,
  iteration data, aborted signal, single requests, build failure, selector failure, iterations on a
  single request, no environment, SSE stream; gRPC payment group, bail on transport failure, save,
  ping, business failure, transport failure, expected-code mismatch, unreachable target) run
  through Rust `run_selection` against Rust servers that answer as the recorder's Node and grpc-js
  servers did (`tests/support/servers.rs`: the `startHttpServer` routes with Node's header shape, an
  SSE server, a tonic echo server). Events, the result digest (outcome or group, warnings, exit
  code, tests, console lines, side requests, saved vars), the thrown error and the written
  environment files all match after normalisation (ports, paths, uuids, trans ids, clocks, `date`;
  gRPC `content-type`/`date` server headers, which grpc-js and tonic send differently; consecutive
  `response-frames` merged). 20/20.
- `tests/protocol.rs`: `rust/desktop/protocol/fixtures/run-events.jsonl` (the desktop's own
  recording) replayed: the five runs made again in Rust push the same events and `run-done`. 5/5.
- `tests/events.rs` (37): all of `test/events.test.ts` (26), the run half of `test/select.test.ts`
  (6), the group case of `test/cancel.test.ts`, `aggregateTests` (as a live group, since a
  `RunOutcome` cannot be faked from three statuses in Rust), plus the structured-clone case as a
  serde round trip.
- `tests/bodies.rs` (19): all of `test/bodies.test.ts`.
- `core-api-rs/tests/select.rs` (14): the selection half of `test/select.test.ts` and the
  selection branches it implies.
- `core-http-rs/tests/pool.rs` (3).

Not ported here: `test/groups.test.ts` other than `aggregateTests` (workspace selectors and
labels, already in `core-workspace-rs`), the HTTP half of `test/cancel.test.ts` and
`test/stream.test.ts` (core-http-rs's, wave 3c), `test/timeouts.test.ts` (`resolveTimeouts` is the
CLI's), `test/e2e.test.ts` and `test/http-e2e.test.ts` (they drive `main(argv)`; the scenarios
above cover their runner paths).

### Record / replay commands (from the main checkout after merge)

```bash
bun install
# the runner's recording: 20 scenarios against Node + grpc-js servers
PREMAN_NATIVE=off node --import ./rust/ts-source.mjs rust/core-runner-rs/record/run-selection.ts
# the desktop protocol's recording (unchanged by this wave; re-record only if events change)
node --import ./rust/ts-source.mjs rust/desktop/protocol/scripts/run-events.ts
# replay
cd rust/core-runner-rs && PATH=$HOME/.cargo/bin:$PATH cargo test
# one scenario, with both sides dumped normalised
REPLAY_ONLY=grpc-payment REPLAY_DUMP=/tmp/replay cargo test --test replay
# the gates that changed
rust-anything gate rust/core-http-rs
rust-anything gate rust/core-data-rs
```

`run-selection.jsonl` holds absolute paths and ports of the recording machine; the replay reads
them back out of each record's `context`, so it does not need re-recording after a move.

## Numbers

Tests: core-runner-rs 58 cargo tests (bodies 19 in about 0.7 s, events 37 in 0.4 s, protocol
0.35 s, replay 1.4 s), core-api-rs select 14, core-http-rs pool 3; clippy `-D warnings` and fmt
clean for the four crates; `bun run typecheck`, `lint`, `format:check` clean.

Bench (`record/bench.ts`, release, Apple Silicon, same Node test server for both, median of 30):

| `runSelection` | TypeScript | Rust |
| --- | --- | --- |
| `admin/Profile` (one request with post-response tests) | 6.3 ms | 12.9 ms |
| `admin` (9 requests, scripts, 2 `pm.sendRequest`, crypto-js) | 21.5 ms | 60.0 ms |

Rust is slower end to end, and the trace says where: the wire is quick (request sent to head in
0.15-0.5 ms, the pool reuses one socket per origin), but every script pays ADR-036's fresh realm
(1-3 ms each), and every run starts a new `Sandbox` (about 3 ms) and loads `chai` (about 3 ms) and
any `require`d library (crypto-js about 4 ms) again, where Node keeps them for the life of the
process. A single request spends about 1.3 ms in workspace discovery and selection.

## Deviations

1. A gRPC invoke that rejects (metadata validation in grpc-js; `Err(String)` from
   `core-grpc-client-rs`) is thrown as `PremanError::new(message)` with no details; TS's plain
   `Error` reached `toErrorInfo` with its stack as the detail. Library/stack text: ADR-003.
2. `core-data-rs` built without `napi` reads a number literal past `f64::MAX` (`1e999`) in
   iteration JSON as a parse error instead of `Infinity`. The bridged build is unchanged.
3. The HTTP pool lives per run; Node's agent lives per process. A second run opens a new socket.
4. `BodyStore` exists twice now (here and `rust/desktop/app/src/bodies.rs`).

## Risks

- `core-http-rs` has about 87 lines of size-gate headroom left.
- The run thread and `SharedFaker` thread are named threads; a host that forbids spawning threads
  cannot call `run_selection`.
- `SelectionPort` is synchronous; a desktop port has to block the calling thread while the window
  answers (the runner never holds a lock or runtime while asking).
- `tests/replay.rs` and `tests/events.rs` bind ephemeral ports only (never 19099 or 47100-47133).

## Open questions

1. **Sandbox lifetime vs. speed.** Per run (as settled) costs 6-10 ms per run against TS's warm
   process. A long-lived run thread in the desktop engine owning one warm `Sandbox` across runs
   would match today's process-wide module cache and recover most of it, but it changes
   `run_selection`'s threading (the caller would hand work to that thread). Not done; the current
   API does not close that door.
2. **One `BodyStore`.** Should `rust/desktop/app` switch to `core_runner_rs::BodyStore`?
3. **Pool lifetime.** Keep the pool per run, or let the engine own one per process (one runtime
   for all runs)?

## Proposed doc edits (for the orchestrator)

- MAP.md: add `core-runner-rs` = `runner.ts`, `api/run.ts`, `api/events.ts`, `api/bodies.ts`
  (plain crate, TS replay); `core-api-rs` += `api/select.ts`, `api/selection.ts`; note
  `core-http-rs` has the keep-alive pool and `core-data-rs` has a `napi` default feature.
- DECISIONS.md, ADR-011 amendment: "Implemented: `ConnectionPool` in core-http-rs, owned per
  run by core-runner-rs; one pool per tokio runtime; `pm.sendRequest` does not pool." Add the
  sandbox-per-run and events-share-`preman-protocol` decisions as implemented, with the bench cost.
- GLOSSARY.md: `RunEventSink` (trait, `run_id` + `emit`), `RunPorts`, `RunSelectionArgs`,
  `EnvironmentChoice` (Unchosen/NoEnvironment/Named for undefined/null/name); `Outcome` lives at
  `core_runner_rs::RunOutcome` (enum Grpc/Http), not `core::run::Outcome`.
- RULES.md: "A crate a plain crate depends on must not force a feature on shared deps (e.g.
  `serde_json/arbitrary_precision`); put such features behind the bridged crate's `napi` feature."
