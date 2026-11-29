# CLI front door (MAP waves 6, 8, 9, 10, 11)

Branch `rust/cli-front-door`. The whole of `packages/cli/src/` plus `packages/core/src/report/` is
Rust, and the front door in `rust/app` answers every argv with it.

## Results

| Check | Result |
| --- | --- |
| `rust-anything app replay . --build "$PWD/rust/app/target/release/preman"` (`env -u CI -u FORCE_COLOR -u NO_COLOR`) | 730/741, **fallback rate 0.0% (0/741)** |
| `cargo test` / `clippy --all-targets -D warnings` / `fmt` in `rust/cli-rs`, `rust/core-report-rs`, `rust/app` | green |
| `rust-anything gate rust/core-data-rs` (touched) | passed, 912/912 |
| `core-scripts-rs`, `core-api-rs` (touched, plain) | cargo test, clippy, fmt green |
| `core-workspace-rs` gate (touched) | fails only on 3 recorded `bundledProtoRoot` paths and a personal-dir hash in `errors.jsonl`, both recorded in another checkout; they fail the same at `HEAD` without this branch's change |
| `preman list --dir test/fixtures/ws`, 20 runs | 11 ms per run (Rust) vs 182 ms (node) |

Report: `rust/app-cases/replay-report.md`.

## What was built

- `rust/core-report-rs` (plain crate, wave 6): `report/json.ts`, `junit.ts`, `xml.ts`, `origin.ts`.
  `to_json_report`, `to_group_json_report`, `to_junit_report(RunReport)`, `render_xml`, JS
  `toFixed` (`to_fixed`, `fixed_number`).
- `rust/cli-rs` (plain crate, waves 6, 8 to 11): `cli_rs::run(args_os) -> i32` is `bin.ts`,
  `cli::main(argv)` is `main.ts`. Modules: `args` (a port of `node:util` `parseArgs` strict mode,
  UTF-16, its error texts), `color` (picocolors 1.1.1, nested-close replacement, its env/argv
  detection), `render/` (list, lint, env, command, import, protos, migrate, outcome),
  `reporters` (cli/json/junit, export targets), `import` (`cli/import.ts`), `prompt`
  (`SelectionPort` drawn with `inquire` on a TTY, `FAIL_ON_AMBIGUITY` otherwise), `progress`,
  `desktop` (`preman open`), `nodefs` (Node's fs error texts), `text` (UTF-16 padding, JS sort,
  `JSON.stringify` quoting). `help.txt` is `HELP` verbatim with its `${...}` filled at run time.
  `build.rs` takes the version from `PREMAN_VERSION` or `packages/cli/package.json`.
- `rust/app`: `src/cli.rs` now accepts every argv as the root command (the CLI owns its parser;
  a second clap parser could only disagree). `rust-anything app wire . cli-rs --command preman
  --command copy ... --command run` wired the unit `cli`; glue `src/units/cli.rs` calls
  `cli_rs::run(std::env::args_os())`. Kill switch: `RUST_ANYTHING_UNIT_CLI=original`.
- `rust/cli-postman-rs`: bindings moved behind a default `napi` feature (hand edit;
  `record/napi-feature.py` re-applies it after `refresh`) so `cli-rs` links it with
  `default-features = false`.

## Fixes in other crates (found by replay)

- `core-api-rs` `LintFinding`: `field` serialised before `message`, as `finding()` builds it
  (`lint --json` key order).
- `core-data-rs`: `could not read iteration data` detail is Node's `ENOENT: no such file or
  directory, open '<path>'`, not Rust's `os error 2`.
- `core-workspace-rs` `files.rs` `realpath`: the `lstat` error names the first missing part, as
  `realpathSync` walks the path.
- `core-scripts-rs`: a sync script timeout reads `failed: Error: Script execution timed out after
  Nms` (vm's error is from the context realm, so `messageOf` takes `String(cause)`); its test
  updated. `wave-3b-scripts.md` line 74 still quotes the old text.

## The 11 failing cases: all library text (ADR-003) or YAML write format (ADR-013)

| Case | Difference |
| --- | --- |
| `list-broken-request-file`, `run-grpc-config-invalid` | YAML parser error text (yaml npm vs Rust parser) |
| `env-set-crlf-file` | written YAML: the TS writer turns CRLF into LF and folds two blank lines into one; the Rust splice keeps both blank lines |
| `run-grpc-script-eval-denied`, `run-grpc-script-syntax-error`, `run-http-scripts-cookies` | V8 vs QuickJS error text (`eval is not a function` vs `not a function`, syntax error text) |
| `run-grpc-mtls-no-client-cert`, `run-grpc-mtls-wrong-passphrase`, `run-grpc-tls-to-plaintext-server`, `run-http-tls-flag-on-plain`, `run-https-mtls-no-client-cert` | OpenSSL / grpc-js vs rustls / tonic text |

`app replay` has no known-diffs file, so these stay red in the report until the orchestrator
decides how to record them.

## Deviations and risks left

- The interactive picker (TTY only) is `inquire`, not `@inquirer/prompts`: same messages and
  filter, different drawing. No recorded case reaches it (replay has no TTY).
- `protos` group order uses an ICU `localeCompare` approximation (`render/protos.rs`
  `locale_cmp`): punctuation, digits, letters, case-insensitive, lowercase first.
- JS quirks not reproduced: prototype keys as reporter or import format names (`--reporter
  constructor`), and integer-like keys sorting first in `--var` / saved-var objects.
- Non-UTF-8 argv is read lossily (Node does the same with U+FFFD).
- `cli-rs` has 23 unit tests and `core-report-rs` 6; most proof is the 741 replayed cases. The
  Vitest suites for render/reporters were not ported one by one.

## Next

- Decide the 11 library-text cases (known-diffs for app replay, re-record, or accept).
- `rust-anything app lift .` once those are settled: fallback is already 0.
