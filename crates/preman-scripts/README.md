# preman-scripts

`packages/core/src/scripts/` in Rust: the pm script sandbox on rquickjs (ADR-009, ADR-010,
ADR-036).
A plain library crate, not bridged (ADR-028); see `docs/migration/handoff/wave-3b-scripts.md`.

- `src/sandbox.rs`: `Sandbox::run(ScriptRun) -> ScriptOutcome`, the port of `runScript`.
- `src/live.rs`: `PropertyList`, `Url`, `LiveBody`, `LiveRequest`.
- `src/send.rs`: `pm.sendRequest` up to the wire; `HttpPort` is the seam `http/` fills.
- `src/chain.rs`, `src/tests.rs`: `resolveScriptChain`, `countTests`.
- `src/faker.rs`: `FakerSource`, a `DynamicSource` backed by the bundled faker.
- `src/modules.rs`: the twelve modules `require` may load.
- `js/pm.ts`: the JavaScript half of the pm shim. `js/build.ts` bundles it, the sandbox modules,
  `js/src/expect.ts` and `js/src/dynamic/` into `src/js/`, which is generated and committed.
- `js/src/`: `errors.ts`, `expect.ts` and `dynamic/`, moved out of `packages/core/src/` (ADR-066).
  `js/` is the workspace package `@preman/scripts-js`; `@preman/core` re-exports these three
  modules from it until E4 retires the TypeScript.
- `js/intl.ts`: the en-US `Intl` shim every realm gets (ADR-036); `js/intl-data.ts` holds its
  tables, generated from Node's ICU by `js/intl-data.mjs`.
- `js/intl-cases.mjs`: records Node's `Intl` answers into `tests/intl/`, which `tests/intl.rs`
  replays against the shim.

After editing `js/pm.ts` or `js/intl.ts`, or after a sandbox module's version changes, run from
the repo root:

```sh
bun crates/preman-scripts/js/build.ts          # rewrite src/js/
cargo xtask codegen --check                    # fail if src/js/ (or a generated theme) is stale
```

After a Node upgrade (new ICU, CLDR or tz data), regenerate the tables and the recordings, then
rebuild:

```sh
node crates/preman-scripts/js/intl-data.mjs
cd crates/preman-scripts && node js/intl-cases.mjs && TZ=UTC node js/intl-cases.mjs
```

`cargo test` runs the ported suites; `cargo run --release --example bench` prints the timings,
and `cargo run --release --example bench -- '<script>'` runs one script and prints its output.
`known-diffs.jsonl` lists where the output differs from the TypeScript today, each citing its ADR.
