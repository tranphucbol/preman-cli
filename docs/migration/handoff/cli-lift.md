# CLI lift (MAP wave 7, Phase D `app lift` and npm platform packages)

Branch `rust/cli-lift`. Nothing committed; everything below is in the working tree.

## Results

| Check | Result |
| --- | --- |
| `app record` again with the ADR-040 masks (phase-a flags, `PREMAN_NATIVE=off`) | 741 cases |
| `rust-anything app replay . --build "$PWD/rust/app/target/release/preman"` | **741/741**, fallback rate 0.0% (0/741) |
| `rust-anything app lift .` | **refused**: `cli-rs: gate fails (ported)`; see "Lift: blocked" |
| `rust/core-rs` fmt / clippy `-D warnings` / `cargo test` | green |
| `actionlint .github/workflows/release.yml`, prettier on `rust/npm`, `release.yml`, `cases.mjs` | clean |
| `rust/npm` packages, installed from `npm pack` tarballs | right platform package only, `--version`, exit codes, signals, missing-package error all checked |

## ADR-040 re-record

- New named masks in `rust/app-cases/rust-anything.json`, each matching library text only (the
  whole match becomes `[..]`, so none of them may include preman's own words): `yamlerror` (yaml
  npm parse error with its source excerpt), `openssltls` (OpenSSL `SSL routines` lines, with
  Node's `write EPROTO ` prefix), `opensslkey` (`error:XXXXXXXX:<lib> routines::...`),
  `grpcjsnoconn` (grpc-js `No connection established. Last error: ... (...). Resolution note: `),
  `v8notfunction` (`<expr> is not a function`), `v8syntax` (`Unexpected token '...'`).
- `env-set-crlf-file`: `rust/app-cases/inputs/cases.mjs` now writes one blank line where it
  wrote two, so the case no longer depends on the TS writer folding blank lines (ADR-013). The
  difference left: on a CRLF file with two blank lines, TS writes one, Rust keeps both. Its
  trap twin `trap-089-env` changed with it.
- `run-grpc-script-modules.stderr`: the new recording saw a different line count between its two
  runs and wrote `...` (match anything). It is deterministic in 6 fresh runs here, so it was load
  (the script `require`s nine libraries into a vm under the recorder). I restored the committed
  file (the exact two-line `csv-parse/sync` error); replay passes with it. A later `app record`
  may do the same again: check its noise list.

## Wave 7: `packages/core/src/index.ts`

`rust/core-rs` (package `preman-core`, lib `preman_core`): the library surface as one crate,
`pub use` groups in `index.ts` order with the TS module in a comment, no renames;
`tests/surface.rs` names every item. Not wired into anything: `rust/app` reaches the crates
directly through `cli-rs`. TS names with a different Rust shape: `EXIT`/`ExitCode` are the `Exit`
enum; `failOnAmbiguity` is `FAIL_ON_AMBIGUITY`/`FailOnAmbiguity`; `LINT_RULES` is a `rules` module
of `&str`; the `*Args` option objects (`CreateRequestArgs`, `MoveArgs`, `ApplyImportArgs`, ...),
`WatchOptions`, `CollectionVariableWrite` and `LintRule` have no type: the Rust functions take
positional arguments. The crate's doc comment lists every mapping.

## npm platform packages (ADR-005, ADR-027)

- `rust/npm/launcher.cjs`: the `preman` bin after the cutover. Finds
  `@preman/cli-<platform>-<arch>` among its own `optionalDependencies`, runs its binary with
  inherited stdio, re-raises a signal, exits with the status. `PREMAN_BINARY_PATH` overrides the
  binary (as `ESBUILD_BINARY_PATH` does). Unsupported platform or missing package: an `error:`
  line naming the fix, exit 1.
- `rust/npm/pack.mjs <version> <binaries-dir> <out-dir>`: lays out the five platform packages
  (`os`/`cpu`, no `libc`: Linux is static musl) and `preman` (optional dependencies pinned to the
  exact version; description, license, repository and homepage from `packages/cli/package.json`
  so the npm page does not change at the cutover). Prints the folders in publish order.
- `google/**` protos: the binary looks for `vendor/google-protos` beside itself
  (`core_workspace_rs::port::atomic::bundled_proto_root`), as the TS bundle does. `pack.mjs`
  copies `packages/core/vendor` to `bin/vendor` in every platform package, and the release
  archives carry `vendor/` next to the binary. No recorded case imports `google/api`, so a
  package without the tree would pass every case; a fixture case for it would close that.
  `bundled_proto_root` also falls back to `CARGO_MANIFEST_DIR/../../packages/core/vendor`, so a
  release binary carries the CI checkout's path; harmless (it never exists on a user's machine),
  but it hides a missing `vendor/` on any machine that built from a checkout.
- `.github/workflows/release.yml`:
  - `env.PREMAN_CLI: typescript`, read by the `version` job into output `cli` (anything but
    `typescript`/`rust` fails). The cutover is the one-line change to `rust` (ADR-007).
  - `cli` job: the five ADR-027 targets with `cargo build --release --locked` of `rust/app`,
    `PREMAN_VERSION` from the tag (cli-rs `build.rs`), musl through `musl-tools`, a static-link
    check on Linux, `--version` must equal the tag (the x64 macOS build is not run without
    Rosetta). Uploads `cli-<target>` with `cli/<target>/<exe>` and
    `archive/preman-<version>-<target>.tar.gz|.zip` (binary, `vendor/`, README, LICENSE).
  - `release` waits for `cli` and attaches the archives when `cli == rust`.
  - `npm` (the TS package) runs only when `cli == typescript`; the new `npm-cli` runs only when
    `cli == rust`: `pack.mjs`, then publishes each platform package and `preman` last with
    provenance and the dist-tag, skipping a version npm already has so a half-done run can be
    re-run.
  - Cost: the `cli` job runs on every release, also before the cutover, so a Rust target that
    stops building (ADR-009: QuickJS on Windows MSVC) blocks a TypeScript release. That is
    deliberate (the switch is never the first build of a target), but it is a new way to fail.

## Lift: blocked

`app lift` checks `gate` on every unit wired into `rust/app`. The one unit is `cli` ->
`rust/cli-rs`, a hand-built plain crate (no `rust-anything.json`: it was never bridged, and
`app wire` ran with `--skip-gate`). `gate` cannot run on it, so `lift` refuses; there is no
option to skip it. Every other check passes (replay 741/741, fallback 0, glue not a stub). The
13 bridged crates are not units of `rust/app` and were not the blocker.

Options, for the orchestrator:

1. **Lift by hand, the tool's steps one by one** (recommended): delete `original.rs`,
   `units/` and the clap parser from `rust/app` (main calls `cli_rs::run`), drop `clap`, add
   `rust/app/tests/app_cases.rs` (trycmd over `rust/app-cases/*.toml`, skipping cases with
   order noise), fmt/clippy/test, replay the pure binary, and an ADR saying the CLI unit's proof
   is the 741 app cases, not a function-level gate (its contract is argv to bytes). Open point:
   trycmd alone does not start the fixture servers or lay down the `--fresh` trees that replay
   does, so `cargo test` needs those set up first, or CI keeps `app replay` as the gate.
2. Bridge `packages/cli/src/main.ts` so `cli-rs` gets a `rust-anything.json` and a recorded
   `main(argv)`: the recording would see only exit codes, `cli-rs` is likely over gate's 3x line
   limit, and it adds napi bindings the lift then strips. Ceremony that proves less than replay.

## Other open questions

- npm scope: `@preman/*` names are free (404), but whether `tranphucbol` owns the `@preman` org
  is not known from here (`/-/org/preman/package` answers `{}`). If not, the platform packages
  need another scope (`SCOPE` in `pack.mjs`, `PACKAGE_PREFIX` in `launcher.cjs`).
- MAP "read-request-header-rs keeps its own yaml-rust2 parser; move it onto core-yaml-rs at the
  lift": nothing in the Rust CLI links `read-request-header-rs`; only the TypeScript CLI and the
  Electron engine load it. It goes away with them, so it is not a lift task.
- All bridged crates' `rust-anything.json` say `"root": "/Users/lap16078/Documents/repos/preman"`
  (the main checkout), so `gate` and `lift` in a worktree read the original from there. Same
  HEAD today; a branch that changes TS would gate against the wrong source.
