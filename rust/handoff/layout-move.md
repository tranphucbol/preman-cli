# Layout move (Phase E, step E1, ADR-066)

Branch `rust/layout-move`, three commits on `154e51d`:

1. `5aabc6d` pure `git mv`, nothing edited.
2. `23201bc` one virtual Cargo workspace at the root; every manifest, path, script, workflow and
   recording follows the move. Does not compile alone: the identifiers follow in 3.
3. `e1368cb` Rust identifiers and comments take the new crate names (`core_api_rs` ->
   `preman_api`, `cli_rs::run` -> `preman::run`, ...), then `cargo fmt --all` (import order).

No behaviour change, no crate merged, no napi binding removed (E2), no TS build input moved (E3).
`rust/` keeps only the paperwork: MAP, DECISIONS, GLOSSARY, RULES, handoff/, research/,
cutover.sh, ts-source.mjs.

## What moved where

| Before | After | Package (lib) |
| --- | --- | --- |
| `rust/desktop/Cargo.toml`, `Cargo.lock`, `rustfmt.toml` | `Cargo.toml`, `Cargo.lock`, `rustfmt.toml` | virtual workspace |
| `rust/core-<x>-rs` (20 crates: errors, json, yaml, tls, tls-rustls, data, vars-dynamic, vars, workspace, auth, scripts, http, protobuf, grpc-client, grpc, import, postman, api, runner, report) | `crates/preman-<x>` | `preman-<x>` (`preman_<x>`) |
| `rust/core-rs` | `crates/preman-core` | `preman-core` (`preman_core`) |
| `rust/cli-postman-rs` | `crates/preman-cli-postman` | `preman-cli-postman` |
| `rust/read-request-header-rs` | `crates/preman-read-request-header` | `preman-read-request-header` (`read_request_header_rs`, kept: E4) |
| `rust/desktop/{protocol,appearance,update}` | `crates/preman-{protocol,appearance,update}` | names unchanged (`protocol`, `appearance`, `update`) |
| `rust/cli-rs` + `rust/app/src/main.rs` | `apps/cli` (`src/lib.rs` + `src/main.rs`) | `preman`: lib `preman`, bin `preman` |
| `rust/app/tests/app_cases.rs`, `rust/app/rust-anything.json` | `apps/cli/tests/`, `apps/cli/` | |
| `rust/desktop/app` | `apps/desktop` | `preman-desktop`, bin `preman-desktop` (was `preman`) |
| `rust/desktop/scripts`, `rust/desktop/media` | `apps/desktop/scripts`, `apps/desktop/media` | |
| `rust/desktop/ui` | `apps/web` | `preman-web` (was `preman-ui`) |
| `rust/desktop/web/island` + `shell.css`, `vite.config.ts` | `apps/web/island/` | |
| `rust/app-cases` | `tests/cases` (+ new `replay.sh`) | |
| `rust/desktop/e2e` | `tests/e2e` | |
| `rust/npm` | `npm` | |
| 26 `Cargo.lock`, 2 `.gitignore`, `rust/app/Cargo.toml` | deleted | one root lock, `/target/` |

The root lock was resolved fresh and every package version in it equals the one in all 26 old
locks (which never disagreed with each other). Third-party deps used by two or more members live in
`[workspace.dependencies]`; internal ones are path deps there, with `default-features = false` for
the 13 crates whose default feature is `napi`. Per-crate `[profile.*]` and `[workspace]` tables are
gone; the root keeps the desktop workspace's release, `wasm-release` and `rquickjs-sys` profiles.

## Commands now

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy -p preman-web --target wasm32-unknown-unknown --locked -- -D warnings
apps/desktop/scripts/build.sh web           # the page; any desktop compile needs it
cargo build --release --locked -p preman    # target/release/preman
env -u CI -u FORCE_COLOR -u NO_COLOR cargo test --release --locked -p preman
env -u CI -u FORCE_COLOR -u NO_COLOR tests/cases/replay.sh "$PWD/target/release/preman"
cargo test --locked -p preman-protocol -p preman-appearance -p preman-update -p preman-web -p preman-desktop
bun run tauri:test                          # apps/desktop/scripts/build.sh test
CARGO_TARGET_DIR=$PWD/target rust-anything gate crates/preman-json
```

## Results

| Check | Result |
| --- | --- |
| `cargo fmt --all --check` | clean |
| `cargo clippy --workspace --all-targets --locked -D warnings` | clean (3 `unused dependency serde` manifest warnings, there at `154e51d` too) |
| clippy `-p preman-web` wasm32; `-p preman-desktop --features e2e --all-targets` | clean |
| desktop crates' tests (CI's set, above) | 474 passed, 0 failed; the old `rust/desktop` `cargo test --workspace` at `154e51d`: the same 474 |
| `cargo test --workspace --exclude preman-data --no-fail-fast` | 96 targets, 1231 passed, 2 failed (both checkout-path tests, below); `-p preman-data` 10 passed |
| `cargo test --release -p preman` (incl. `app_cases`) | green |
| `tests/cases/replay.sh target/release/preman` | 635/741; the old layout at `154e51d` gives the same 635/741, a byte-identical report (below) |
| release perf: `-p preman-web perf`, `-p preman-api --test perf` | 2 + 3 passed |
| `bun run typecheck`, `lint`, `format:check`, `build`, `test` | clean; 2420 passed, 28 skipped |
| `bun run native` + `build` | `native/preman-read-request-header/<platform>/read_request_header_rs.node` in both bundles; `PREMAN_NATIVE=require` CLI loads it |
| `bun run tauri:test` | sample 13/13 spec files, live 8/8, first run, no flake |
| island output (`editor.js`, `shell.css`) vs `154e51d` | byte-identical; the wasm differs only by the crate name |
| `actionlint` both workflows | clean |
| `target/` | one, at the root (22 GB after everything above) |

`rust-anything gate` passes for auth, cli-postman, http, import, json, vars, vars-dynamic. It
fails for data, grpc, postman, tls, workspace and read-request-header, the six whose recordings
hold absolute paths of the main checkout (`/Users/lap16078/Documents/repos/preman/rust/...`):

- `recording`: the paths were rewritten to `.../crates/...`, and the gate hashes the recording
  (`recorded-from.json` `cases_hash`, not a plain file hash), so it reports an edit.
- `behavior`: from this worktree those paths do not exist yet. Rewriting them to this worktree for
  a run gives data 912/912, tls 710/710, read-request-header 1316/1316, grpc 281/282 (its one
  known diff), workspace 1530/1538 (the rest name this worktree's repo root and its depth).

## Deviations and things to know

- **`cargo test --workspace` is not used yet.** preman-data's default `napi` feature turns on
  `serde_json/arbitrary_precision`; a workspace-wide build unifies it into every crate and 5 test
  targets fail (preman-protocol, preman-web, preman-desktop: numbers come back as maps). Each
  passes alone. CI and `cutover.sh` therefore test the desktop crates by name, as before the move.
  E2 drops the napi features and with them the reason.
- **Two core tests depend on the checkout path** and fail in any checkout but the main one, at
  `154e51d` too: preman-grpc `--test errors` reads `/Users/.../preman/crates/preman-grpc/fixtures`,
  preman-workspace's `given_recorded_failures...` hashes the checkout path into the personal dir.
  The move changes two such hashes, updated in `cases.jsonl`, `record/inputs.jsonl` and
  `tests/errors.jsonl`: `ws-rich-9cb4057c` -> `ws-rich-d787b659`, `ws-personal-1cca6f4c` ->
  `ws-personal-f898daa2` (sha256 of the new main-checkout path, first 8 hex).
- **The replay is date-bound.** 106 cases recorded `date: Sat, 28 Nov 2026 [..] GMT`; on any
  other day they fail (one distinct difference, `4892d381`). 741/741 needs the weekday and date
  redacted and a re-record; not done here (no behaviour change).
- **`tests/cases/replay.sh`.** rust-anything 5 reads cases only from `<repo>/rust/app-cases/` (also
  for `app record`, `drift`, `shadow`). The script links `rust/app-cases -> ../tests/cases` for
  the run and removes it after; it refuses if the path exists.
- **The desktop binary is `preman-desktop`.** One `target/` cannot hold two `preman` binaries.
  `tauri.conf.json` `mainBinaryName` is still `preman`, so the bundles are unchanged, but
  `tauri build` renames its output in place: after a local `bun run tauri:package`,
  `target/release/preman` is the desktop, not the CLI. Build the CLI after packaging.
- **rustfmt.** Root `rustfmt.toml` keeps only `style_edition = "2024"`; the desktop crates,
  `apps/web` and `apps/desktop` carry `max_width = 120`, and data, tls, vars-dynamic keep their
  own files, so nothing was reformatted. One style is a later choice.
- **Recorded absolute paths** in napi crates' `cases.jsonl` and `record/inputs.jsonl` now name
  `/Users/lap16078/Documents/repos/preman/crates/...`: right in the main checkout after the merge.
- `preman-vars/src/port.rs` still says `core-vars-rs: the bridge does not take ...` at run time;
  left alone as behaviour.
- `rust-anything build`/`gate` uses its own cache target unless `CARGO_TARGET_DIR` is set; set it
  to `$PWD/target` to keep one `target/`.

## After merging, in the main checkout

Not run here; expected from the results above.

1. `cargo test --workspace --exclude preman-data`: all green (both path tests pass there).
2. `CARGO_TARGET_DIR=$PWD/target rust-anything record crates/preman-<x>` for data, grpc, postman,
   tls, workspace and read-request-header: `cases.jsonl` unchanged in content, a new
   `recorded-from.json`; `gate` then passes for all thirteen.
