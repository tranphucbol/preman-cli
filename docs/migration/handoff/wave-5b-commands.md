# Handoff: wave 5b, the command side of `api/`

Branch `rust/wave-5b-commands`, from `151a8eb`. Nothing under `packages/` or `test/` changed and
nothing is enabled: the TypeScript still runs everywhere. One new bridged crate,
`rust/core-import-rs`; eight new modules plus `command/` in the plain `rust/core-api-rs`; small
exported additions to `core-protobuf-rs`, `core-http-rs` (cherry-picked from wave 5a) and
`core-postman-rs`.

| Commit | What |
| --- | --- |
| `bbf4614` | `core-import-rs`: `import/` (curl, grpcurl, shell words) bridged, 756/756 recorded, error replay |
| `68765ed` | `core-api-rs`: `lint`, `specs`, `inspect`, `environments` + the scenario recorder |
| `8d158d4` | `core-protobuf-rs`: `schema::field_key` made `pub` (the skeleton needs it) |
| `000c05a` | `core-api-rs`: `protos` (method index, request skeleton) |
| `cd4423e` | `core-api-rs`: `import` (plan and apply a pasted curl/grpcurl) |
| `f9a27c3` | cherry-pick of wave 5a `ef0775b` "feat(rust): port api select/selection" (unchanged; `lib.rs` conflict resolved) |
| `023f27e` | `core-api-rs`: `command` and `command/` (copy as curl/grpcurl) |
| `8eabf59` | cherry-pick of wave 5a `fab9b3c`: keep-alive `ConnectionPool` in `core-http-rs` (ADR-011 amendment) |
| `3064748` | `core-postman-rs`: the proxy keeps its sockets alive across calls |
| `a6be01d` | `core-api-rs`: `migrate` (cloud workspace through the proxy) |
| `2026707` | `core-api-rs` command-side bench against the TypeScript |
| this one | handoff |

Merging with `rust/wave-5a-runner`: `f9a27c3` and `8eabf59` carry the same diffs as `ef0775b` and
`fab9b3c`; keep one copy of each.

## Why two crates

`import/` is pure string parsing (shell words, curl and grpcurl flags) over plain arguments, so it
is bridgeable and gateable with recorded real-world command lines: `core-import-rs`. Everything
else takes a workspace on disk, callbacks (`SelectionPort`, progress, the proxy) or engine
structs (`BuiltHttpRequest`, `ResolvedGrpcCall`) and is a library for `rust/app`, so it joins the
plain `core-api-rs` rlib next to `select`/`selection`, proven by cargo tests replaying TS-written
scenario fixtures (RULES: non-bridgeable units). `command/` renders from engine structs only
`api/command.ts` builds, so it lives in `core-api-rs::command::*` rather than its own bridge.

## State

| Check | Result |
| --- | --- |
| `rust-anything gate rust/core-import-rs` | passed: size 1.3x (1250 / 945), coverage 1073/1073 lines, 6 exports, 756/756 |
| `rust-anything gate rust/core-postman-rs` | passed after `3064748`: 118/118, 44 tests / 119 assertions, size 2.2x (1919 / 892) |
| `rust-anything gate rust/core-http-rs` | passed: 969/969, coverage 85% |
| `core-api-rs` `tests/recorded.rs` | 8 tests, 537 TS-recorded scenarios, all match: lint 61, specs 65, inspect 8, environments 22, protos 42, import 256, command 59, migrate 24 (134 of them errors: message, details, exit code) |
| `core-api-rs` `cargo test` | unit 6, catalog 15, host 13, mutate 43, recorded 8, select 14 |
| `core-import-rs` `cargo test --no-default-features` | unit 7, errors 1 (185 TS-written failures) |
| fmt / clippy `--all-targets -D warnings` | clean for core-api-rs, core-import-rs, core-protobuf-rs, core-http-rs, core-postman-rs (bridged ones with and without default features) |
| repo `typecheck`, `lint`, `format:check` | clean; Vitest not re-run (nothing outside `rust/` changed) |

`core-protobuf-rs` has no `rust-anything.json` (plain crate), so it has no gate; its tests pass.

## Bench

`core-import-rs` across napi (`rust-anything bench`): 1.1x slower overall (geomean). `parseCurl`
1.6x and `parseGrpcurl` 1.5x slower, `looksLikeUrl` 4.5x slower (one crossing for a regex),
`nameForUrl` 2.9x and `nameForMethod` 2.1x faster. Do not enable: the caller is `core-api-rs`.

`core-api-rs` in process against the TypeScript in Node, best of 5, same fixtures
(`cargo run --release --example bench` in `rust/core-api-rs`; `PREMAN_NATIVE=off node --no-warnings
--experimental-transform-types --import ./rust/ts-source.mjs rust/core-api-rs/record/bench.mjs`):

| Call | Rust | TS | |
| --- | --- | --- | --- |
| `lintWorkspace(ws)` | 785 µs | 1515 µs | 1.9x faster |
| `describeWorkspace(ws)` | 561 µs | 1360 µs | 2.4x faster |
| `planImport` x242 texts | 1615 µs | 5410 µs | 3.3x faster |
| `copySelection` (admin/Login, env QC) | 801 µs | 1624 µs | 2.0x faster |
| `ProtoCache.index` cold | 249 µs | 471 µs | 1.9x faster |

Filesystem-bound and noisy (an earlier run: 925/2288, 674/1380, 1645/5347, 571/1107, 178/314).

## Layout

| TS | Rust |
| --- | --- |
| `import/{shell,plan,curl,grpcurl}.ts` | `core_import_rs::port::{shell::split_words, plan::DroppedFlag, curl::{parse_curl, name_for_url, looks_like_url, ParsedCurl}, grpcurl::{parse_grpcurl, name_for_method, ParsedGrpcurl}}`; `src/port.rs` is the bridge surface only |
| `api/lint.ts` | `core_api_rs::lint::{lint_workspace, lint_workspace_in, LintReport, LintedRequest, LintFinding, LintSeverity, rules::*}` |
| `api/specs.ts` | `core_api_rs::specs::{describe_specs, plan_specs, plan_spec_conversion, apply_spec_plan, remove_spec, link_checkout, collect_proto_files, is_proto_file, SpecPlan, ...}`; each workspace call has an `_in(.., shared_root)` twin |
| `api/inspect.ts` | `core_api_rs::inspect::{describe_workspace, WorkspaceSnapshot}` |
| `api/environments.ts` | `core_api_rs::environments::{select_environment, read_environment, write_environment_value}` |
| `api/protos.ts` | `core_api_rs::protos::{ProtoCache, ProtoIndex, ProtoMethod}` (`index`, `skeleton(method_path, tokens)`) |
| `api/import.ts` | `core_api_rs::import::{plan_import, plan_import_in, apply_import_plan, ImportPlan, PlanImportArgs}`; `mutate::write_request_file` added for the apply |
| `api/command.ts` | `core_api_rs::command::{plan_command, copy_selection, PlanCommandArgs, CopySelectionArgs, CopySelectionResult}` |
| `command/*.ts` | `core_api_rs::command::{format::CommandFormat, plan::{CommandPlan, Unexpressed, Revealed, CommandCerts}, shell::quote_words, curl::render_curl, grpcurl::render_grpcurl}` |
| `api/migrate.ts` | `core_api_rs::migrate::{migrate_cloud_workspace, migrate_through_proxy, list_cloud_workspaces, MigrateArgs, MigrationOutcome, CloudWorkspaceView}` (async; one `migration_progress` tracker across connect, read, convert) |

Every result type is `Serialize` with the TS field names, so `rust/app` can print `--json`
straight from it.

### For the CLI front door

- `lint`: `core_api_rs::lint::lint_workspace(dir) -> Result<LintReport, PremanError>`. Messages,
  remedies, rule ids and severities are byte-identical to the TS, which restates the runner's
  warnings (ADR 057): keep the two copies, do not share. Rendering stays in the CLI.
- `list`: `inspect::describe_workspace(dir)`. `env`: `environments::{read_environment,
  write_environment_value}`.
- `protos`: `specs::*` and `protos::ProtoCache`. `copy`: `command::copy_selection(&args, select,
  &mut dynamic)` takes the `SelectionPort` (`None` = `FAIL_ON_AMBIGUITY`) and a
  `core_vars_dynamic_rs` source. `import`: `import::plan_import` then `apply_import_plan`.
  `migrate`: `migrate::migrate_cloud_workspace(postman_app_data, args).await` on a tokio runtime
  with the time driver (the token harvest's 10 s timeout).

## Rebuild, re-record, measure

All from the repo root with `PATH=$HOME/.cargo/bin:$PATH`.

- `core-import-rs` bridge refresh: `rust-anything refresh rust/core-import-rs`, then
  `python3 rust/core-import-rs/record/napi-feature.py` and `cargo fmt`.
- `core-import-rs` record: `node --import ./rust/ts-source.mjs rust/core-import-rs/record/inputs.mjs`
  (command lines live in `record/commands.mjs`: ~170 curl lines from Chrome mac/Windows cmd/bash,
  Firefox, Postman, flag clusters, separators, substitutions, unterminated quotes, Unicode
  whitespace; ~47 grpcurl lines), then
  `PREMAN_NATIVE=off rust-anything record rust/core-import-rs --count 0 --inputs $PWD/rust/core-import-rs/record/inputs.jsonl --module $PWD/rust/core-import-rs/record/original.mjs --node-arg=--import=$PWD/rust/ts-source.mjs`.
  Inputs hold no paths, so a re-root needs no re-record.
- `core-import-rs` errors: `PREMAN_NATIVE=off node --import ./rust/ts-source.mjs rust/core-import-rs/record/errors.mjs`
  writes `tests/errors.jsonl`, replayed by `tests/errors.rs`.
- `core-api-rs` scenarios:
  `PREMAN_NATIVE=off node --no-warnings --experimental-transform-types --import ./rust/ts-source.mjs rust/core-api-rs/record/record.mjs [lint specs inspect environments protos import command migrate]`
  writes `tests/recorded/<module>.jsonl`. `--experimental-transform-types` is required:
  `api/protos.ts` uses a constructor parameter property, which strip-only mode rejects. Each
  scenario (`record/scenarios/<module>.mjs`) copies a fixture into a temp dir and sets
  `PREMAN_SHARED_PROTO_ROOT` to a temp shared root; paths are written as `$ROOT`, `$SHARED`,
  `$OUT`, `$CWD`, so a re-root needs no re-record. `record/functions.mjs` maps scenario names to
  the TS calls; `tests/recorded.rs` replays result or error plus every file written, removed or
  linked.

## Deviations

1. **Library text** (ADR-003), masked in `tests/recorded.rs`: YAML parse messages after
   `failed to parse <path>: `, protox messages after `cannot load <spec>: ` and in a spec plan's
   `loadError`, and V8 `JSON.parse` text after `request body is not valid JSON: `.
2. **protox is stricter than protobufjs.** A `.proto` protobufjs accepts but protox rejects
   (an unqualified name from another package, a proto3 enum whose first value is not 0) loads in
   TS and becomes a `cannot load` warning in Rust. Pre-existing `core-protobuf-rs` behaviour;
   the recorded protos are valid. Open question 2.
3. **Skeleton**: extension fields declared inside a message are not emitted (protobufjs would add
   them). Everything else proto-loader does is emulated: the flat package map, `shortname`
   lookups, nested types resolving to `null`, map/recursion `{}`, 64-bit `"0"`, enum zero by
   declared order.
4. **Spec list writes** splice the `specs` value into `resources.yaml` with
   `core_yaml_rs::edit_in::set_in` (ADR-013). Identical bytes for block lists; a flow-style
   `specs: [..]` comes out as a block list where `yaml` would re-print flow, so that one scenario
   compares the parsed file.
5. **Migrate progress**: the eight concurrent proxy walks interleave differently on tokio than on
   Node's event loop, so the per-25-reads liveness reports land at different read counts. The
   replay compares the phase reports in order plus the number of liveness reports, not the
   `calls` counter in each.
6. **The proxy now reuses connections** (closes wave 4's deviation 5): `PostmanProxy` owns a
   `core_http_rs::port::pool::ConnectionPool`; eight in flight dial at most eight sockets, later
   calls reuse them (`tests/keepalive.rs`). `web::fetch` gained a `pool` argument;
   `harvest_token` passes `None`.
7. **Environments with malformed YAML** are not recorded: `core-workspace-rs` `load_environment`
   parses leniently (its ADR-037 note) and recovers differently from `yaml`. Pre-existing; the
   environment scenarios use valid YAML of the wrong shape instead.
8. **`command` dynamic variables** come from the caller's `DynamicSource`; the fixture Echo's
   `{{$guid}}` is swapped for a fixed token in the recording because TS generates it at random.

## Risks

- `core-api-rs` has no `rust-anything` gate (plain crate): the proof is `tests/recorded.rs`.
  Re-record after any change to the eight `api/` files, `command/` or `import/`.
- `apply_import_plan`/`apply_spec_plan`/`migrate` write through `write_file_atomic`; nothing
  checks concurrent writers, as in TS.
- `ProtoCache` reloads on mtime change; two edits within the filesystem's mtime resolution are
  read as one, as in TS.

## Open questions

1. `copy` and `import` need the CLI's `SelectionPort` (TTY prompt) in `rust/app`; without it,
   `None` fails on ambiguity like a non-TTY run. Chose that default.
2. Should `core-protobuf-rs` accept what protobufjs accepts (deviation 2), or should the TS
   tighten? Left as is; it only turns a load into a warning.
3. Enable `core-import-rs` for the TS callers? Not proposed: slower across napi, and its caller
   moves to Rust.

## Proposed edits (not made)

- `MAP.md`: mark `api/{lint,protos,specs,import,command,migrate,inspect,environments}.ts`,
  `command/` and `import/` ported (`core-api-rs` modules, `core-import-rs`); `list`, `lint`,
  `env` have Rust entry points.
- `GLOSSARY.md`: Command plan = `core_api_rs::command::CommandPlan`; Import plan =
  `core_api_rs::import::ImportPlan`; Spec plan = `core_api_rs::specs::SpecPlan`; Proto cache =
  `core_api_rs::protos::ProtoCache`; Migration = `core_api_rs::migrate::migrate_cloud_workspace`
  (replaces the four-function entry); Lint report = `core_api_rs::lint::LintReport`.
- `DECISIONS.md`: the Postman proxy pools connections with `core-http-rs`'s `ConnectionPool`
  (ADR-011 amendment extended to the proxy); `core-api-rs` scenarios are recorded with
  `--experimental-transform-types`.
- `RULES.md`: "Progress or counters that depend on task interleaving are compared as phase order
  plus counts, never by exact value."
