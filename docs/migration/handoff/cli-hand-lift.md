# CLI hand lift (MAP Phase D `app lift`, ADR-043; CI replay job; ADR-044 release gating)

Branch `rust/cli-hand-lift`, from `25277d5`.

## Results

| Check | Result |
| --- | --- |
| `env -u CI -u FORCE_COLOR -u NO_COLOR rust-anything app replay . --build "$PWD/rust/app/target/release/preman"`, macOS arm64 | **741/741**, 2m57s, the pure binary (no fallback left to report) |
| The same in Docker `rust:latest` (Linux arm64, Node 22, bun 1.3.4, rust-anything 5.0.1) | 734/741; the 7 differ by platform only, see "Linux" |
| `rust/app`: `cargo fmt --check`, `clippy --all-targets -D warnings`, `cargo test --release` | green; `tests/app_cases.rs` runs 175 cases in ~1 s |
| `rust-anything app lift .` | `rust/app is already lifted` (manifest `"lifted": true`) |
| `bun run typecheck`, `lint`, `format:check`, `test` | clean; 2418 passed, 30 skipped |
| `actionlint` on `ci.yml`, `release.yml` | clean |

Size and startup, macOS arm64, Node v22.23.4, `PREMAN_NATIVE=off`, 30 runs, median (min / p90):

| | Rust `rust/app/target/release/preman` | Node `packages/cli/dist/preman.js` |
| --- | --- | --- |
| `preman --version` | 4.5 ms (3.9 / 5.6) | 107.9 ms (94.2 / 149.4), ~24x |
| `preman list --dir test/fixtures/ws` | 5.3 ms (4.4 / 7.0) | 115.9 ms (101.7 / 154.9), ~22x |
| Size | 17,878,288 B; 14,914,480 B stripped | 556.8 kB bundle, plus Node |

`rust/app` has no `[profile.release]`: no `strip`, no `lto`.

## What changed

- Removed from `rust/app`: `src/original.rs` (fallback to the TypeScript), `src/cli.rs` (clap
  router), `src/units/{mod.rs,cli.rs}` (glue and the `RUST_ANYTHING_UNIT_CLI=original` kill
  switch), the `clap` dependency (`Cargo.lock` lost its tree).
- `rust/app/src/main.rs`: `cli_rs::run(std::env::args_os())`, its `i32` clamped to `0..=255` into
  `ExitCode`. `cli-rs` owns `parseArgs` and reads the whole argv.
- `rust/app/rust-anything.json`: `"lifted": true`. The `wired[].switch` field stays because the
  tool's parser requires it (`missing field switch` without it); nothing reads it any more.
- `rust/app/tests/app_cases.rs` (trycmd, dev-dependency `trycmd = "1.2.1"`): the cases that need
  neither a fixture folder (the toml names no `test/fixtures`) nor a fixture server (`.effects` is
  `db\n(nothing reached the servers)`): 175 of 741. It asserts `CI`, `FORCE_COLOR` and `NO_COLOR`
  are unset, because the cases were recorded without them and picocolors' rule turns colour on
  for any `CI`. Run it as `env -u CI -u FORCE_COLOR -u NO_COLOR cargo test --release`.
- `.github/workflows/ci.yml`, new job `cli-replay` on `macos-latest`: bun + Node 22 + `bun
  install --frozen-lockfile` (the servers import grpc-js), `npm install -g rust-anything@5.0.1`
  (the recording version), stable Rust with rust-cache, `fmt --check`, `clippy -D warnings`,
  `cargo build --release --locked`, the trycmd subset, then `app replay` with the three variables
  unset; uploads `replay-report.md` on failure.
- `.github/workflows/release.yml` (ADR-044's "make `cli` non-blocking"):
  - `release`: `!cancelled() && version ok && desktop ok && (cli ok || PREMAN_CLI == typescript)`.
  - `npm`: `!cancelled() && PREMAN_CLI == typescript && native ok && release ok`; explicit,
    because `success()` would count the transitive `cli` failure through `release`.
  - The `cli` job still runs on every tag and is not `continue-on-error`, so a broken target
    shows red without stopping a TypeScript release.

## Linux

The 7 cases that fail on Linux, each because the platform differs from the one that recorded
them, not because the port does; the TypeScript takes the same branches:

- `import-several-collections-no-into`: the fixture has `payment/Echo.request.yaml`. APFS is case
  insensitive, so importing `echo` collides and becomes `echo (2)`; ext4 has no collision.
- `migrate-list-bad-port-file`, `migrate-list-not-running`, `migrate-not-running`: Postman's
  `DevToolsActivePort` is under `.config/Postman` on Linux, `Library/Application Support/Postman`
  on macOS.
- `open-dir-flag-no-workspace`, `open-no-workspace`, `open-no-workspace-cwd`: `preman open` says
  the desktop app is only packaged for macOS before it looks for a workspace. The last three are
  also in the trycmd subset, so `cargo test` fails on Linux too.

So the replay job runs on macOS. Linux and Windows behaviour is proven only by the `cli` release
job's build and `--version`.

Running Linux in Docker from a macOS tarball: build it with `COPYFILE_DISABLE=1`, or the `._`
AppleDouble files become cases replay cannot read (`stream did not contain valid UTF-8`).

## Open questions

1. Linux as a proven platform: re-record those 7 with platform-aware normalizers (ADR-040 allows
   that only by re-record), split them into per-platform cases, or accept macOS as the only
   replayed platform. Today the musl and Windows binaries ship on build + `--version` alone.
2. `[profile.release]` with `strip = true` (−3 MB) and perhaps `lto = "thin"`, `codegen-units = 1`:
   not done, since it changes the release build and its time.
3. `cli-replay` costs a macOS runner (~3 min replay plus the build) on every push. Restrict it to
   paths under `rust/` and `packages/` if that is too much.
4. The manifest's `switch` field is dead but required by rust-anything 5.0.1.

## Proposed doc edits (orchestrator owns MAP and DECISIONS)

- MAP Phase D, `app lift` row: "done by hand (ADR-043, cli-hand-lift): pure binary 741/741 on
  macOS, 734/741 on Linux (platform-only differences)". The npm row: "`cli` non-blocking before
  the cutover done; CI replay job done (`ci.yml` `cli-replay`, macOS)".
- ADR-043: its "which a trycmd test cannot" is now partly wrong: `rust/app/tests/app_cases.rs`
  runs the 175 cases that need no server or fixture folder; `app replay` stays the gate.
- ADR-047 (proposed): "The CLI's cases are replayed on macOS only". Decision: `cli-replay` runs on
  `macos-latest` because the cases were recorded there and 7 depend on the platform. Cost: Linux
  and Windows behaviour is unproven by cases; a platform-only bug (path case, config dirs) ships
  unseen until someone replays there. Alternative rejected for now: per-platform recordings.
