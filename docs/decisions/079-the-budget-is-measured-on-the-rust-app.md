# 079: The performance budget is measured on the Rust app

Status: Accepted; amends 016 and 017; supersedes 027 and 029; the size of the embedded page
amended by 106

Condenses ADR-020, ADR-034 and ADR-039 of the migration, and the packaging round's budget rows
([docs/migration/DECISIONS.md](../migration/DECISIONS.md)).

## Decision

016 stands: every row in [`docs/performance.md`](../performance.md) is a test that fails. The rows
are now asserted in three places:

- `crates/preman-api/tests/perf.rs` and `apps/web/src/model/perf.rs`: the rows that are a function
  call (`build_catalog`, the warm switch, the console merge, the sidebar filter). They skip
  themselves in a debug build and under `PREMAN_SKIP_PERF=1`, and take the best of three runs after a
  discarded first.
- `tests/e2e/specs/perf.e2e.ts` and `editor-perf.e2e.ts`: in-page rows (catalog to first row,
  sidebar scroll, tab switch and keystroke at the median, as 017 reads them).
- `tests/e2e/perf/launch.e2e.ts`, run by `cargo xtask perf` on a release e2e build with
  `PREMAN_PERF=1`: launch, the 5000-request open, idle memory of every process, and the size of
  the embedded page (2.5 MiB of wasm, 3.5 MiB in all).

The in-page timings keep their budgets. Launch is measured from spawn, since a Tauri app runs no
JavaScript before its page: spawn to first row is gated at 1200 ms with the page's own share held to
800 ms. Idle memory is gated at 350 MB across the shell, the engine host and the webview's helpers.

The catalog reads request headers on up to eight threads and raises the first error in the order a
sequential walk would.

## Rationale

The old instruments measured Electron: Chromium's process list, `performance.mark` in three Node and
Chromium processes (027), and the cost of evaluating Node modules at engine start (029). None of
those exists in the Rust app, which has no module evaluation to defer; what replaces them is a clock
started at spawn and resident memory per process. Opening a file costs about 150 µs and dominates the
catalog build, so reading in parallel took 5000 requests from 760-1180 ms to 230-280 ms.

## Consequences

From spawn the old 800 ms cold-start row is not met; the gate sits over the measured value (867-879
ms) so it catches a regression without claiming the row, and where the page's 630 ms goes has not
been taken apart. The parallel catalog builds a listing first and may read a second broken file the
sequential walk would never have reached. CI cannot hold clock budgets on a shared runner (030), so
`PREMAN_SKIP_PERF=1` is set there and a regression is the developer's to catch locally.
