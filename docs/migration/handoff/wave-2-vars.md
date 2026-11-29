# Handoff: wave 2, `packages/core/src/vars/` -> `rust/core-vars-rs`

Branch `rust/wave-2-vars`. Nothing under `packages/` was changed and nothing is enabled: the
TypeScript still runs everywhere.

## State

| Check | Result |
| --- | --- |
| `rust-anything gate rust/core-vars-rs` | passed (fmt, clippy, 31 cargo tests, size 2.3x, coverage 97%, api, behavior) |
| `rust-anything diff` | 981/981 (VariableStore 210, interpolate 411, interpolateStrict 360; 252 recorded throws) |
| `rust-anything gate rust/core-vars-dynamic-rs` | passed again after the hand edit below, 2231/2231 |
| `bench` | 1.6x slower overall (interpolate 2.6x, interpolateStrict 1.3x, VariableStore 1.1x): crossing napi costs more than the work. Not for enabling; the crate is meant as a Rust library for waves 3-5 |
| repo `typecheck`, `lint`, `format:check`, `test` | clean, 2418 passed / 30 skipped |

## Crate layout

`src/port/` is the Rust API the next waves should call; `src/port.rs` is only the bridge surface
that reproduces the JS behaviour for `diff`.

- `store.rs`: `Scope` (`ALL` from globals to local, lookup walks it reversed; `name`, `parse`), `VariableStore`
  (`IndexMap` per scope, `IndexSet` dirty; `get`/`has`/`get_in`/`set`/`unset`/`snapshot`/
  `changes`/`has_changes`). `set` takes a string: the caller normalises (null -> `""`,
  primitives `String(v)`, else `JSON.stringify`), as the bridge does. `snapshot`/`changes` come
  back in JS object key order (`js_object`: array-index keys first, ascending).
- `interpolate.rs`: `interpolate(text, &store, &mut samples, &mut dyn DynamicSource)`,
  `interpolate_strict(.., label)`, `InterpolateResult`, `next_token` (a hand scan equal to
  `\{\{\s*([^{}]+?)\s*\}\}`, JS `trim` whitespace incl. U+FEFF, not U+0085). Error texts are the
  TypeScript's byte for byte (cycle, depth 10, strict with its three detail lines).
- `DynamicSource` is the seam for dynamic values: a trait with a blanket impl for
  `FnMut(&str) -> Result<String, PremanError>`. `NoGenerators` errs
  (`no Rust generator for dynamic variable {{$x}} yet`). The faker generators are still the open
  question from wave 1, so a caller passes its own source; the bridge only ever uses fed samples.
- `template.rs`: `Template` (`new`, `resolved`, `send`, `resend`, strict option), `Entry`,
  `EntryList` trait (`all`, `upsert`), `ResolvedList`, `resolve_list`, `resolve_list_again`.
  These are TS-only in the bridge (accessor / callback arguments), so they are proven by cargo
  tests only, not by recorded cases.
- `tests.rs`: the 19 tests of `test/vars.test.ts` that belong to `vars/` (snake_case), plus
  Template/resolveList and edge cases.

## Things the next agent must know

- **Hand edit in `rust/core-vars-dynamic-rs`** (Cargo.toml + `src/lib.rs`): its napi bindings
  now sit in `pub mod bindings` behind a default `napi` feature. Without it, depending on the
  crate linked its `#[napi]` exports into `core_vars_rs.node`, and its `rustAnythingWireInit`
  replaced ours ("wire buffers are not registered"). `core-vars-rs` depends on it with
  `default-features = false`. `rust-anything refresh` on the dynamic crate drops the edit (noted
  in its `lib.rs` header). Any later crate that depends on another bridged crate needs the same.
- `record/original.mjs` wraps the module: recorded `VariableStore` arguments serialize to
  `{scopes: {s: {$map}}, dirty: {s: {$set}}}`, and the original would fail `store.get is not a
  function` on that, so the wrapper puts the prototype back. The bridge parses the same shape.
- `record/inputs.mjs` regenerates `record/inputs.jsonl` (278 hand inputs). Record again with:
  `rust-anything record rust/core-vars-rs --inputs rust/core-vars-rs/record/inputs.jsonl --module $PWD/rust/core-vars-rs/record/original.mjs --node-arg=--import=$PWD/rust/ts-source.mjs --from-tests -- bunx vitest run test/vars.test.ts -t '^(?!.*(givenTwoGuidTokens|givenTwoOccurrencesOfSameDynamicVariable|givenTimestampVariables|givenDynamicVariableInsideResolvedToken)).*$'`
  The excluded tests produce random values (guid, timestamp) and cannot be recorded.
- The bridge reproduces V8's own TypeError texts for invalid scopes and non-store arguments
  (`Cannot read properties of undefined (reading 'get')`, `this.scopes[scope].get is not a
  function`, ...), checked against node. The clean `port::store` API takes a `Scope` enum and
  cannot hit those paths.
- `rust-anything.json` holds this worktree's absolute `root`, like the other crates.

## Open

- Faker generators (wave 1 question) still decide whether `DynamicSource` gets a Rust default.
- MAP.md row for wave 2 `vars/` can move to done (`core-vars-rs`, gate, 981/981; Template and
  resolveList cargo-tested only).
