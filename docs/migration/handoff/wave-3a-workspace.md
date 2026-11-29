# Handoff: wave 3a, `packages/core/src/workspace/` and `packages/core/src/auth/`

Branch `rust/wave-3a-workspace`. Nothing under `packages/` was changed and nothing is enabled: the
TypeScript still runs everywhere. Three new crates, one hand edit to an existing one.

| Commit | What |
| --- | --- |
| `9f6878e`, `bce455a` | `rust/core-yaml-rs`: the YAML and zod behaviour every port shares (ADR-013) |
| `bdd6dc9` | `rust/core-workspace-rs`: `workspace/` behind the napi bridge |
| `b9c9f17` | `rust/core-vars-rs`: bindings behind a default `napi` feature |
| `c59e0fe` | `rust/core-auth-rs`: `renderAuth` behind the napi bridge |

## State

| Check | Result |
| --- | --- |
| `rust-anything gate rust/core-workspace-rs` | passed: 73 tests / 149 assertions, size 2.3x, coverage 97%, 58 exports |
| `rust-anything diff rust/core-workspace-rs` | 1538/1538 (3 by `known-diffs.jsonl`, below); 100 recorded throws |
| `rust-anything gate rust/core-auth-rs` | passed: 11 tests, coverage 100% |
| `rust-anything diff rust/core-auth-rs` | 1154/1154; 250 recorded throws |
| `rust-anything gate rust/core-vars-rs` | passed again after the hand edit, 981/981 |
| `core-yaml-rs` (plain crate, no gate) | fmt, clippy `-D warnings`, 15 unit + 6 golden tests against `yaml` 2.9.0 / `zod` 3.25.76 |
| `bench core-workspace-rs` | 3.9x slower overall. The file readers are faster (readRequestHeader / readGroupDefinition 2.2x, loadEnvironment 2.0x, listRequests 1.75x, saveEnvironmentValues 1.9x, findEnvironment 1.7x); everything that takes an entry, group or target is far slower, because those cross as JSON (listGroups, resolveSelector, targetLabel, resolveAuth) |
| `bench core-auth-rs` | 1.7x slower: one `renderAuth` is less work than the crossing |
| repo `typecheck`, `lint`, `format:check`, `test` | clean, 2418 passed / 30 skipped |

Neither crate is for enabling: they are Rust libraries for the http/, grpc/ and runner ports,
where an entry never crosses napi.

## `rust/core-yaml-rs` (plain rlib, not bridged)

- `parse`: a saphyr-parser 0.4.1 composer into a span-carrying `Node` tree and `Value`
  (`Null, Bool, Num(f64), Str, Seq, Map, Other{Binary, Set, OrderedMap, Date}`; `Map` iterates in
  JS object order). `Mode::Strict` is `yaml.parse` (duplicate keys and multiple documents fail),
  `Mode::Lenient` is `parseDocument().toJS()` (last duplicate wins, first document only). yaml's own
  errors (`Map keys must be unique`, multiple documents, `Set items must all have null values`,
  `Unresolved alias ...`) are byte-identical, with eemeli's ` at line L, column C:` and pointer
  (`located`). Syntax errors carry saphyr's wording (ADR-003).
- `emit`: `stringify` (lineWidth 0) byte-identical to `yaml.stringify`, including the plain /
  quoted / block choice of `stringifyString`. Folded scalars are written as literal (parse-equal);
  lineWidth-80 folding is not implemented.
- `edit`: `set_keyed_values` is `saveEnvironmentValues`' splice: only the edited value changes, the
  rest stays byte for byte; keep-style raw sets keep quotes and the inline comment; missing list,
  flow list, missing `value` pair and unknown key all handled. Proven by `golden/edits.jsonl`
  (72 cases, compared parsed per ADR-013). The other six edit operations of the research note
  (`setIn` with intermediates, delete, append, refusal) are not written yet: they belong to the
  `api/` mutations (wave 5).
- `check`: zod 3 as data (`Schema`, `Field`, `Presence`, `safe_parse -> Vec<Issue>`): all issues
  in shape order, passthrough, defaults, union first-success else `Invalid input`, zod's message
  text. `Issue::line(root)` takes `<root>` or `(root)` (definitions.ts).
- `golden/generate.mjs` regenerates every golden file from the real `yaml` and `zod`.

## `rust/core-workspace-rs`

`src/port/` is the Rust API; `src/port.rs` is only the bridge surface. Modules: `path` (Node's
posix `path`), `text` (JS trim, `localeCompare` via `icu_collator` root, Node fs error texts),
`atomic`, `paths`, `links`, `schemas`, `definitions`, `discover` (incl. `config.ts`),
`environments`, `request_file`, `collections`, `resources`, `files` (incl. `inherit.ts`).

- Ported but kept TypeScript in the bridge (functions or a Document cross badly): `fileReader`
  (Rust `FileReader`), `resolveCollisionWith` (takes an `FnMut`), `loadResources` (`Resources`
  with `include_dirs_for`), `setKeyedValues` (in `core-yaml-rs`; `refresh` still generates its
  binding, so the bridge implements it on a stringified document, but nothing records it).
- Mirrored, not imported: `ScriptLevel`, `ScriptOrigin`, `request_origin()`, `origin_of()` from
  `scripts/chain.ts` (in `files.rs`), and `TlsCertInput` from `tls/certs.ts` (in `discover.rs`,
  because `core-tls-rs` exposes no typed input). Whoever ports `scripts/` should take these over.
- Environment-dependent values have injectable forms: `shared_proto_root_from`, `personal_dir_in`
  (config home). The plain forms read `PREMAN_SHARED_PROTO_ROOT`, `XDG_CONFIG_HOME`, `HOME`.
- `bundled_proto_root()` looks beside the executable (`vendor/google-protos`), then falls back to
  `CARGO_MANIFEST_DIR/../../packages/core/vendor/google-protos` (open question 3).
- Directory listings are sorted by name bytes, as libuv's `scandir` returns them to Node; Rust's
  `read_dir` is in OS order.
- `resolveAuth`: a request's `auth: null` is still the request's (`!== undefined`), as in TS.
- `parse_request_file` wraps a YAML or I/O failure in a `PremanError` with the same message; the
  TypeScript lets the raw `Error` through (the CLI then prints its stack).
- `record/make-fixtures.py` writes `fixtures/` (a rich workspace, 17 broken workspaces, request
  documents, a shared proto root of symlinks). `record/inputs.mjs` builds 1538 inputs from those
  and `test/fixtures/{ws,http-ws}` through the real TypeScript. `record/errors.mjs` replays every
  recorded failure through the TypeScript into `tests/errors.jsonl`, because **`rust-anything
  diff` compares only that a case threw, not the error text**; `src/port/tests.rs` checks
  message, details and exit code of all 100. `tests/suites.rs` holds the ports of
  `workspace.test.ts`, `groups.test.ts` (less the runner's `aggregateTests`), the `resolveAuth`
  half of `inherit.test.ts`, `files.test.ts`, and the three `bundled-protos.test.ts` cases that
  load no proto.
- Re-record, from the repository root:

  ```sh
  python3 rust/core-workspace-rs/record/make-fixtures.py
  node --import ./rust/ts-source.mjs rust/core-workspace-rs/record/inputs.mjs
  rm -rf rust/core-workspace-rs/fixtures/scratch
  rust-anything record rust/core-workspace-rs --count 0 --inputs $PWD/rust/core-workspace-rs/record/inputs.jsonl --node-arg=--import=$PWD/rust/ts-source.mjs
  node --import ./rust/ts-source.mjs rust/core-workspace-rs/record/errors.mjs
  ```

  `--count 0` because generated cases would call `writeFileAtomic` and `writeSharedLink` on random
  paths. The write cases go to `fixtures/scratch/` (ignored) and are idempotent. The personal
  environment cases write into the real config dir, `~/.config/preman/workspaces/ws-personal-<hash>/`,
  exactly where preman would.
- `cases.jsonl` (4 MB) holds this worktree's absolute paths: after the merge, re-record from the
  main checkout and point `rust-anything.json`'s `root` there.

## `rust/core-auth-rs`

- `port::credentials::render_auth(Option<&core_yaml_rs::Value>, &VariableStore, &mut dyn
  DynamicSource) -> Result<RenderedAuthResult, PremanError>`. It takes the auth block as the
  workspace hands it over (`ResolvedAuth::auth`, `GroupDefinition::auth`), so it needs
  `core-yaml-rs` and `core-vars-rs`, not `core-workspace-rs`. Each credential resolves with fresh
  samples, as `interpolateStrict` without them. Messages and warnings are the TypeScript's; a block
  the schemas would refuse fails with V8's `TypeError` text where the property read would.
- The bridge has no generators (`NoGenerators`), so `{{$guid}}` in a credential fails through the
  bindings; Rust callers pass their source. A `store` that is not a `VariableStore` renders against
  an empty store and turns an undefined-variable failure into V8's `store.get` error, which is
  where the original fails.
- `record/inputs.mjs` (every auth block in the fixtures plus each credential shape against three
  stores and five non-stores), `record/original.mjs` (revives `VariableStore`), `record/errors.mjs`
  (`tests/errors.jsonl`, 250 failures checked in `tests/suites.rs`). Re-record with
  `rust-anything record rust/core-auth-rs --count 0 --inputs $PWD/rust/core-auth-rs/record/inputs.jsonl --module $PWD/rust/core-auth-rs/record/original.mjs --node-arg=--import=$PWD/rust/ts-source.mjs`.

## Hand edits `refresh` drops

`core-workspace-rs`, `core-vars-rs` and `core-auth-rs` put their bindings in `pub mod bindings`
behind a default `napi` feature (Cargo.toml + `src/lib.rs`), so a dependent crate links none of
their exports (a second `rustAnythingWireInit` replaces the dependent's own). After any
`rust-anything refresh`, run that crate's `record/napi-feature.py` and `cargo fmt`.

## Deviations

1. **Broken YAML in an environment file** (`known-diffs.jsonl`, 3 cases: `listEnvironments`,
   `listEnvironmentsIn`, `loadEnvironment` on `values: [`): `parseDocument().toJS()` recovers and
   loads the environment with no values; the port fails with `failed to parse <file>: ...`. Cited
   as ADR-003 (library error behaviour), which strictly covers error *text*, not recovery: see open
   question 1.
2. YAML syntax-error wording is saphyr's (ADR-003); yaml's own four errors are byte-identical.
3. `set_keyed_values` drops an explicit tag on the value it replaces (`!!int 5` set to `abc`);
   `yaml` keeps the tag and writes `!!int .nan`. Folded scalars are re-emitted as literal.
4. `parse_request_file` wraps raw errors (above).
5. `read-request-header-rs` drops non-string map keys; `core-yaml-rs` stringifies them as `toJS`
   does. Only a key like `1:` or `null:` in a request header tells them apart.
6. `localeCompare` is ICU4X root collation; Node uses ICU4C with the process locale. They agree on
   every recorded sort, but a locale with tailoring (e.g. `sv`) would differ.
7. A napi `String` refuses lone surrogates (as every bridged crate).

## Open questions (each answered with the option that closes no door)

1. Should the Rust load of a syntactically broken environment file recover like `yaml` does?
   Recovering means writing eemeli's error-recovery rules; failing loudly arguably serves users
   better. Kept failing, recorded as known-diffs; proposed as an ADR-003 amendment below.
2. Should `read-request-header-rs` move onto `core-yaml-rs`'s composer? It would drop the
   `yaml-rust2` copy and fix deviation 5, but needs its 1316 cases re-diffed. Not done.
3. Where does a Rust binary find the bundled google protos? Beside the executable is a guess at
   the packaging; the manifest fallback only works in a checkout.
4. Where do `ScriptOrigin` and `TlsCertInput` live once `scripts/` and a typed `tls/` exist?
   Mirrored here for now.

## Proposed edits (not made)

- **MAP.md**, wave 3 row: `workspace/` done as `core-workspace-rs` (gate, 1538/1538, 3 known
  diffs); `auth/` done as `core-auth-rs` (gate, 1154/1154); new shared plain crate
  `core-yaml-rs`. Merge notes: `core-vars-rs`, `core-workspace-rs`, `core-auth-rs` now have the
  `napi` feature; both new crates must be re-recorded from the main checkout.
- **DECISIONS.md**, ADR-003 amendment: "Where `yaml`'s lenient `parseDocument` recovers from a
  syntax error, the Rust parser fails with the file named; recorded as known-diffs." ADR-013 note:
  "`core-yaml-rs` is the one place the YAML and zod behaviour lives; stringify is byte-identical at
  lineWidth 0 only."
- **GLOSSARY.md**: `core::yaml` (`core-yaml-rs`: parse, emit, edit, check);
  `core::auth::{render_auth, RenderedAuth, RenderedAuthResult}`; `core::workspace::{RequestEntry,
  GroupDefinition, RequestGroup, RunTarget, Resources, EnvironmentEntry, SharedLink, FileReader}`.
- **RULES.md**: "`rust-anything diff` does not compare error text: prove preman's error messages
  with an `errors.jsonl` the TypeScript writes and a cargo test that replays it." and "A crate
  another crate depends on keeps its napi bindings behind a default `napi` feature; re-apply it
  with `record/napi-feature.py` after `refresh`."
