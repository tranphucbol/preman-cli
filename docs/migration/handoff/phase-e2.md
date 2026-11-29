# The napi era ends, the goldens become cargo tests, the pairs merge (Phase E, step E2, ADR-066)

Branch `rust/phase-e2` on `29c5236`, with `rust-migration` (E3, `fdf79e9`) merged in at `8588a3f`.
Every crate went the same way in two commits: a pure `git mv` commit ("moves only"), then the
edits. Mechanical rewrites of recordings have their own commits and are listed below. No expected
value changed.

## What changed

1. **`crates/preman-golden`** (new, `publish = false`, dev-dependency only): reads a JSONL
   corpus, resolves location tokens, decodes the wire markers, and replays every case through a
   dispatch table the way `rust-anything diff` compared them (below). Its `tests/layering.rs` is
   the dependency check of item 4.
2. **napi deleted** in every bridged crate: the `napi`/`napi-derive` dependencies and features,
   `build.rs` (napi-build), `crate-type = ["cdylib", …]`, `index.cjs`, the generated `src/lib.rs`
   and `README.md`, `src/wire.rs`, `rust-anything.json`, `recorded-from.json`,
   `test-inputs.jsonl`, `record/napi-feature.py`, `record/inputs.{mjs,jsonl}`, the generated
   `.gitignore`s, `apps/cli/rust-anything.json`. The root `Cargo.toml` loses `napi*`, and internal
   crates keep their default features (only `preman-appearance` still opts out of its
   `generator`). Every library takes `[lints] workspace = true`.
3. **`src/port/` promoted to `src/`**: `lib.rs` is now docs plus `pub mod`/`pub use`. The old
   `src/port.rs` napi adapters (JSON in, JSON out) are test code now: `tests/bridge/mod.rs` in
   auth, grpc, http, import, postman, vars, workspace; inline `mod bridge` in tls; data and json
   need none. Callers name modules: `preman_x::port::m::f` -> `preman_x::m::f`.
4. **Pairs merged**: see the table. `preman-core` (facade) and `preman-read-request-header` are
   deleted; the latter's 1316 cases replay against `preman_workspace::collections::read_request_header`.
5. **ADR 062 undone in the TypeScript**: `packages/core/src/native/`, `scripts/native.ts`,
   `vite.native.ts`, `test/native.test.ts`, the vite plugin uses, `asarUnpack`, the engine's native
   log line, the `native` script, CI's native steps and `rust` job, `release.yml`'s `native` job
   and artifact checks. `collections.ts` and `catalog.ts` call `readRequestHeader` again. ADR 062's
   status reads "Superseded by 063" with a closing note.
6. **Run events move** from `preman-protocol` (`src/run.rs`) to `preman-runner` (`src/wire.rs`,
   with the body handles `BodyHead`, `BodyWindow`, `BodyMatch`, `BODY_FORMAT_LIMIT_BYTES` and the
   `number`/`optional` serde helpers). `preman-protocol` re-exports each by name, so
   `protocol::run::RunEvent` etc. still resolve; `RunArgs`, `RunAcknowledgement` stay in protocol.
   `preman-runner` gains a default feature `engine`: everything except `wire` sits behind it,
   because the page (wasm32) depends on protocol and the engine (rquickjs, tokio net, ring) does not
   build for wasm. Protocol depends on `preman-runner` with `default-features = false` through a
   path dependency (edition 2024 cannot drop a default feature the workspace entry keeps).
7. **`cargo test --workspace` is the one command** (ADR-067 ends): `cargo xtask test` passes
   `--workspace` unless `-p` names packages, so `cargo xtask check` (CI's `rust-desktop` job) runs
   every golden. `rust/cutover.sh` no longer needs `rust-anything`.

## Old -> new

| Before | After |
| --- | --- |
| `preman-tls` + `preman-tls-rustls` | `preman-tls`: `resolve` (old `port.rs`), `certs`, `config` |
| `preman-vars` + `preman-vars-dynamic` | `preman-vars`: `interpolate`, `store`, `template`, `dynamic` |
| `preman-grpc` + `preman-grpc-client` | `preman-grpc`: `auth`, `call`, `client` (`client/{cache,invoke,status,transport}`), `engine`, `message`, `schema`, `target` |
| `preman-postman` + `preman-cli-postman` | `preman-postman::app_data::default_postman_app_data`; corpus `cases.app-data.jsonl` |
| `crates/preman-update` | `apps/desktop/src/update.rs` + `src/update/{eligibility,manifest,swap,updater}.rs` |
| `crates/preman-core` | deleted (nothing depended on it) |
| `crates/preman-read-request-header` | deleted; `fixtures/*` -> `crates/preman-workspace/fixtures/request-header/`, `cases.jsonl` -> `crates/preman-workspace/cases.request-header.jsonl` |
| `preman-json` `src/port.rs` | `src/comments.rs` (`mask_comments`, `offending_line` re-exported at the root) |
| `preman-data` `src/port.rs` | `src/rows.rs` (`load`, `row_for` at the root) |
| `preman-protocol` `src/run.rs` | `preman-runner` `src/wire.rs` (protocol re-exports) |
| `*/src/port/*.rs` | `*/src/*.rs` |
| `*/src/port.rs` (adapters) | `*/tests/bridge/mod.rs` |
| `preman-http` `src/port/values.rs` | `tests/bridge/values.rs` (grpc's bridge includes it by `#[path]`) |
| `*/tests/errors.rs` (grpc, http) | `*/tests/bridge/errors.rs` |
| workspace `src/port/tests.rs` (errors replay) | `tests/bridge/errors.rs` |
| `src/js.rs` | kept only where logic uses it, trimmed: data (private markers), http (`number_to_string` for the runner), tls (private), workspace (`sort`, `number`), protobuf (unchanged) |
| `src/utf16.rs` | kept in json (logic); vars' `dynamic` has a private `units`; deleted elsewhere |

## Record scripts

Deleted (they fed `rust-anything record`, nothing reads their output): `record/inputs.{mjs,jsonl}`
in auth, grpc, http, import, postman, vars, workspace; `record/napi-feature.py` everywhere;
`preman-vars/record/original.mjs`; `preman-http/record/roundtrip.mjs`; every `test-inputs.jsonl`.

Kept, because a test reads what they wrote: `record/errors.mjs` (+ `original.mjs`, which it
imports; import's `commands.mjs` too) in auth, grpc, http, import, postman, workspace ->
`tests/errors.jsonl`; `record/wire.mjs` in grpc, http, postman -> `tests/fixtures/wire.json`;
`preman-protobuf/record/converter.mjs`; `preman-api/record/{record,functions}.mjs` + scenarios;
`preman-runner/record/run-selection.ts`; `preman-protocol/scripts/*.ts`;
`preman-yaml/golden/generate.mjs`; `preman-workspace/record/make-fixtures.py` (Python; wrote the
committed fixtures and their symlinks). `preman-api/record/bench.mjs` and
`preman-runner/record/bench.ts` are benchmarks of the TypeScript, not goldens: left for E4.

## The golden harness

- **Tokens**, resolved in `preman_golden::resolve` at test time: `$ROOT` (the checkout, from
  `CARGO_MANIFEST_DIR`), `$USER_HOME` (`$HOME`; not `$HOME`, which preman-import's recordings use
  literally), `"$ROOT_ANCESTORS"` (a JSON array element standing for every directory above the
  checkout), `$SHA8{path}` (first 8 hex of sha256, the hash `paths.ts` puts in a personal
  workspace name), `$RELATIVE{from}{to}` (node `path.relative`). `preman-api`'s recordings already
  used `$ROOT` with their own resolver.
- **Comparison**, as `rust-anything diff`: a case passes if both threw (error text not compared,
  as the gate did not) or both returned the same value after `JSON.stringify` (key order counts,
  array-index keys first like V8, `-0`/`NaN`/`Infinity` as `$num`, a missing value as
  `$undefined`). A panic fails. Class scenarios (`{class, ctor, calls, results}`) compare step by
  step and stop after a constructor error. A known diff passes only with exactly its recorded
  actual. Mismatches are reported grouped by function with the first differing path.
- **Wire `undefined`**: the gate went through the binary wire, where an `Option` result of `None`
  was `undefined`, not `null` (only `findWorkspace` wrote `null`). The bridges reproduce that with
  `preman_golden::or_undefined`.
- **Generated fixtures**: `preman-workspace` cases write into `fixtures/scratch/` in recorded order;
  `bridge::fresh_scratch()` clears it (and the personal workspace under `~/.config/preman`) under a
  mutex first. The 1000 `cases.request-header.jsonl` cases recorded against
  `writeBigWorkspace(5000)` in a temp dir now read `fixtures/generated/ws5000`, which
  `tests/bridge/big_workspace.rs` writes (byte-identical to `tests/support/big-workspace.ts`, checked
  with `diff -r`). Both folders are gitignored.

## Mechanical rewrites of recordings (each its own commit)

| Commit | Files | Rewrite |
| --- | --- | --- |
| `d3f51c0` | cases.jsonl of cli-postman, data, grpc, postman, read-request-header, tls, workspace; grpc known-diffs.jsonl; grpc, workspace tests/errors.jsonl | `/Users/lap16078/Documents/repos/preman` -> `$ROOT`, then `/Users/lap16078` -> `$USER_HOME` |
| `8e30e59` | workspace cases.jsonl, tests/errors.jsonl | `"$ROOT","$ROOT/rust","$ROOT/crates/` -> `"$ROOT","$ROOT/crates","$ROOT/crates/` (4 `deriveIncludeDirs`; E1 renamed `rust/core-workspace-rs` but not its parent); `"/","/Users","$USER_HOME",…,"$ROOT"` -> `"$ROOT_ANCESTORS","$ROOT"` (5); one relative path -> `$RELATIVE{…}{…}`; `ws-rich-d787b659`, `ws-personal-f898daa2`, `ws-40da0700` -> `$SHA8{…}` of the path they hash (23 occurrences in cases, 7 in errors) |
| `b37ab18` | workspace cases.request-header.jsonl | `$ROOT/crates/preman-read-request-header/fixtures/` -> `$ROOT/crates/preman-workspace/fixtures/request-header/` (87); `/private/var/folders/…/T/opencode/ra/ws5000/` -> `$ROOT/crates/preman-workspace/fixtures/generated/ws5000/` (1000) |
| `a0e1c76` | cases.jsonl of tls, postman, data, grpc, workspace; grpc known-diffs.jsonl; grpc, workspace tests/errors.jsonl | E3's moves: `$ROOT/test/fixtures` -> `$ROOT/tests/fixtures`; `"$ROOT/test"` -> `"$ROOT/tests"` (1); `$ROOT/packages/core/vendor/google-protos` -> `$ROOT/crates/preman-workspace/vendor/google-protos` (3) |

## Numbers

Golden replays (`cargo test -p <crate> --test golden`), against the old gate counts in MAP.md:

| Crate | Corpus | Passed | Old gate |
| --- | --- | --- | --- |
| preman-json | cases.jsonl | 498/498 | 498/498 |
| preman-vars | cases.jsonl (210 `VariableStore` scenarios) | 981/981 | 981/981 |
| preman-vars | cases.dynamic.jsonl | 2231/2231 | 2231/2231 (vars-dynamic) |
| preman-tls | cases.jsonl | 710/710 | 710/710 |
| preman-data | cases.jsonl | 912/912 | 912/912 |
| preman-workspace | cases.jsonl | 1538/1538 | 1538/1538 |
| preman-workspace | cases.request-header.jsonl | 1316/1316 | 1316/1316 (read-request-header) |
| preman-http | cases.jsonl (74 class scenarios) | 969/969 | 969/969 |
| preman-grpc | cases.jsonl | 282/282 (1 known diff) | 282/282 (1 known diff) |
| preman-auth | cases.jsonl | 1154/1154 | 1154/1154 |
| preman-import | cases.jsonl | 756/756 | 756/756 |
| preman-postman | cases.jsonl | 118/118 | 118/118 |
| preman-postman | cases.app-data.jsonl (macOS only) | 1/1 | 1/1 (cli-postman) |

The errors replays (`tests/errors.jsonl`) still pass: auth 250, grpc 96, http 89, import 185,
postman 52, workspace 122.

## Results

Run on macOS (arm64) at the tip of this branch, after merging rust-migration (`fdf79e9`):

| Check | Result |
| --- | --- |
| `cargo xtask check` (fmt, web, clippy workspace / desktop `e2e` / web wasm32, `cargo test --locked --workspace`) | clean; 95 test binaries, 1234 tests, 0 failed |
| `env -u CI -u FORCE_COLOR -u NO_COLOR cargo test --release -p preman` | 24 passed (trycmd `app_cases` included) |
| `tests/cases/replay.sh target/release/preman` | 741/741 |
| `bun run typecheck`, `lint`, `format:check`, `build` | clean |
| `PREMAN_SKIP_PERF=1 bun run test` | 98 files, 2410 passed, 33 skipped |
| `cargo xtask e2e` (sample + live) | 13/13 and 8/8 specs, first run, no flakes |
| `actionlint` ci.yml, release.yml | clean |

On Linux (Docker `rust:latest`, aarch64, from a `git archive` of the branch plus `git init`):
`cargo test` of preman-golden and the eleven ported crates passes, the errors replays included,
and every golden above has the same count except `cases.app-data.jsonl` (ignored off macOS).
Without `git init`, three workspace `repoRootFor` cases fail as described above.

## Commands now

```sh
export PATH=$HOME/.cargo/bin:$PATH
bun install                         # after pulling: E3 added workspace packages
cargo xtask check                   # fmt, web, clippy x3, cargo test --workspace
cargo test --workspace              # needs the page built once (cargo xtask web)
cargo test -p preman-workspace --test golden -- --nocapture   # one crate's goldens, with the summary
cargo xtask cases                   # the 741 recorded CLI cases
```

## Deviations and things to know

- **preman-data behaviour fix**: the `numbers.json` case (`1e400`) passed only because the napi
  feature turned on `serde_json/arbitrary_precision`. `rows.rs` now falls back to a small JSON
  parser when serde reports "number out of range", reading such numbers as `±Infinity` like
  `JSON.parse`. The runner sees the same value the TypeScript did; before, without the feature, it
  failed.
- **preman-runner `engine` feature** (see item 6): an ADR is proposed.
- `crates/preman-runner/fixtures/run-selection.jsonl` still names absolute
  `/Users/lap16078/Documents/repos/preman/test/fixtures/...` paths; its test does not resolve them,
  so it was left alone.
- The goldens now run on Linux in CI (`cargo xtask check` on ubuntu-24.04). They were recorded on
  macOS; see Results for what was verified on Linux. Three `repoRootFor` cases need the checkout
  to be a git repository (they expect `$ROOT`, found by its `.git`): a `git archive` export fails
  them, a clone or worktree passes.
- `preman-tls`'s unit tests read `tests/fixtures/ssl` (E3 moved it); fine until E4 decides what
  `tests/fixtures` becomes.
- golden.rs headers still mention `rust-anything gate` as where the corpus came from.

## Open questions

1. `preman-api/record/bench.mjs`, `preman-runner/record/bench.ts` and the `record/*.mjs` that wrote
   kept goldens run the TypeScript, which E4 deletes. Keep them as provenance, or delete with E4?
2. `cases.app-data.jsonl` only means something on macOS (`~/Library/Application Support`); it is
   `#[ignore]`d elsewhere. Record the Linux/Windows branches, or leave them uncovered?
3. Should `preman-runner`'s `wire` become its own small crate instead of a feature split?
