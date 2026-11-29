# Desktop runs: core-runner-rs behind the run seam

Branch `rust/desktop-runs`, from `6a8d11b`. A send from a real workspace (`PREMAN_WORKSPACE`)
now runs through `core-runner-rs` on a warm run thread. The sample workspaces still play the stub.

## What landed

### `core-runner-rs`: 875b2c3

- `run.rs`: `run_selection` is split into `prepare` (all resolution on the caller's thread:
  workspace, resources, requests, data rows, target, environment, config, TLS layers, globals,
  plus the iterations-on-a-single-request error) and `execute(prepared, machine)`. The behaviour is
  the same; the CLI's path is `prepare` then `on_run_thread(Machine::new + execute)`.
- `runner.rs`: `Machine` splits into `Warm { runtime, sandbox, pool, pool_certs }`, which is kept
  between runs, and the run's own parts: a new `CookieJar`, `GrpcEngine` (fresh `SharedChannels`)
  and `HttpEngine` with the run's `AbortSignal`. `Machine::with(warm, certs, signal)` reuses the
  pool only when the `TlsCertOptions` are equal (ADR-011: one pool per runtime and one cert set);
  otherwise it builds a fresh pool. `into_warm()` hands the warm part back.
- New `pub struct RunThread` (`new()`, `run_selection(&self, args, ports)`): keeps one idle
  `preman-run` worker (8 MiB stack, mpsc jobs, holds `Option<Warm>`). A run that finds it busy
  gets a cold worker. After a run the worker is parked only if the idle slot is empty; otherwise it
  exits. A worker that panicked is dropped and the run fails with `the run stopped unexpectedly`.
- `tests/events.rs` (+3): sequential warm runs match cold runs, and the cookie jar belongs to the
  run (Login then Profile sees no cookie); three overlapping runs all finish and the thread can be
  used again; a selection error is the cold error and leaves the thread usable.
- `examples/bench.rs` prints `{single, group, warmSingle, warmGroup}` (`record/bench.ts` typed to
  match). 30 rounds, main checkout:

  | | TS | Rust cold | Rust warm |
  |---|---|---|---|
  | one request | 4.59 ms | 10.93 ms | 5.59 ms |
  | group of 9 | 19.47 ms | 61.32 ms | 31.36 ms |

### Desktop app (`rust/desktop/app`)

- `Cargo.toml`: `core-runner-rs` and `core-workspace-rs` (`default-features = false`, needed only
  to name `RunTarget`/`EnvironmentEntry` in a `SelectionPort`).
- `src/bodies.rs` is deleted (ADR-039: `BodyStore` has one home). The stub, the seam and the live
  runner share one `core_runner_rs::BodyStore`; the stub maps its `PremanError`s with
  `live::engine_error`, which is now `pub`. That file's 5 unit tests went with it;
  `core-runner-rs/tests/bodies.rs` covers the same store.
- `src/runs.rs`: `State` holds an `AbortSignal`, and `Runs::cancel` aborts it, so an in-flight request,
  a delay or a script stops. The `AtomicBool` is gone (`is_cancelled` is `signal.aborted()`,
  test-only). `Run` gains `sink() -> Arc<dyn RunEventSink>`, which goes through the same gate as
  `emit` (frame batching, silence after cancel, `started` for `reportUnstarted`), plus `bodies()`
  and `signal()`. `Run::publish` and `NotPorted` are removed.
  This settles desktop-engine-2's open question: `Run` grew an abort handle instead of making
  the runner poll.
- New `src/run_live.rs`: `LiveRunner { host: Arc<EngineHost>, thread: RunThread }`, the port of
  Electron `host.ts` `startRun`:
  - `selectorFor`: a request becomes its absolute file, and a group becomes the names from its
    collection down, joined with `/`. A missing node gives `"<id>" is not in the catalog` /
    `reload the workspace and try again` (exit 1).
  - `windowSelection`: `pick_request` → `FAIL_ON_AMBIGUITY`; `pick_environment` →
    `no environment is selected, and this workspace has more than one` +
    `choose one from the environment menu in the toolbar:` + `  <name>` for each candidate.
  - Args as Electron passes them: dir/certBaseDir/workingDir = root, `timeoutMs ?? 600000`,
    runTimeout 0, scriptTimeout 5000, `delayRequestMs ?? 0`, `bail ?? false`, save true, the
    iteration count and data passed through, and everything else default. `RunArgs.environment`
    maps absent → `Unchosen`, `null` → `NoEnvironment`, name → `Named`.
  - Each warning goes to stderr as `preman: run warning: <w>` (Electron writes `run warning: ` to
    its log file) and is returned for `run-done`.
- `src/live.rs`: `Live(Option<Arc<EngineHost>>)` + `host()`, so the runner shares the host's
  catalog. The module doc and `NOT_PORTED_DETAIL` now say that only protos are left.
- `src/main.rs`: the one swap. `live.host()` → `LiveRunner`, otherwise the stub.
- Tests: `run_live` (5): selectors; a transport failure as the outcome (`run-start` …
  `request-sent` … `response-failure`, `request-end`, `run-end` exit 2, `done`); a group sent
  twice; two environments with none chosen give the toolbar error after an unstarted build failure;
  a cancel during a request that hangs (the listener accepts and never answers) posts
  `done:cancelled` once, the runner returns within 2 s, and nothing more is posted. All 30 app tests
  pass and clippy is clean (`cargo clippy --all-targets`, with and without `--features e2e`).
- e2e: new `e2e/live/run.e2e.ts` sends Echo in the real fixture copy and sees the UNAVAILABLE
  failure, the `transport` summary and the pane return to Send. Live suite: 3 spec files pass.
  The sample suite: 9 spec files pass, including the 5 MB body windows and the stream cancel on the
  shared core `BodyStore`.

## Deviations

- ADR-039 says "one long-lived run thread per workspace". `RunThread` keeps **one warm** thread,
  but a run that overlaps another (a stream left open while something else is sent) gets a cold
  thread of its own, because Electron runs those concurrently. Serialising them would block a send
  behind an open SSE stream. Only the parked thread survives; extra threads exit after their run.
- `remember(runId, result)` (Electron keeps the result for report export) is not ported: nothing
  on the Rust side exports a run yet.

## How to run the checks

- `cargo test` / `clippy` for `app` need `rust/desktop/target/dx/preman-ui/release/web/public`.
  I copied it from the main checkout's build (ui/web are unchanged since `6a8d11b`).
- `--features e2e` needs `app/e2e/generated/wdio-plugin.js` (gitignored), copied from the main
  checkout. The e2e suites ran with `e2e/node_modules` symlinked to the main checkout's copy (the
  symlink is not committed): `cargo build -p preman-desktop --features e2e`, then
  `PREMAN_TAURI_APP=1 npx wdio run wdio.live.conf.ts` and `... wdio.conf.ts` from `rust/desktop/e2e`.

## Merge notes

- `rust-migration` has moved on to `9cb13e3` (wave 5b). It touches none of this branch's source
  files, but both branches change `rust/desktop/Cargo.lock` and `rust/core-runner-rs/Cargo.lock`.
  Take either side and run `cargo build` to regenerate.
- The app binary now links core-runner-rs (tokio, rustls, h2/grpc, QuickJS were mostly there
  already through core-api-rs/core-scripts-rs). I did not measure release size or launch time.

## Open questions

- Should ADR-039 be amended for the warm thread plus cold overflow (wording below), or should
  overlapping runs queue behind the one thread?
- Wave 5b ported `api/protos.ts` into core-api-rs. `live.rs` still answers `list-methods` and
  `message-skeleton` as not ported. Wiring them is the next desktop step, which this branch leaves
  alone.

## Proposed doc edits (for the orchestrator)

- MAP wave 7: mark desktop runs done (core-runner-rs behind the seam, 875b2c3 + this commit).
- DECISIONS.md ADR-039, amendment: "Desktop: `RunThread` keeps one warm `preman-run` thread per
  workspace (runtime, sandbox, keep-alive pool for one `TlsCertOptions`). A run that overlaps a
  busy one gets a cold thread, which exits afterwards. The cookie jar, the gRPC channels and the
  abort signal belong to the run. Warm: one request 5.6 ms, a group of 9 31 ms (TS 4.6 / 19.5)."
