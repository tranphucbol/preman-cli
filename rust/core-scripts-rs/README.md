# core-scripts-rs

`packages/core/src/scripts/` in Rust: the pm script sandbox on rquickjs (ADR-009, ADR-010).
A plain library crate, not bridged (ADR-028); see `rust/handoff/wave-3b-scripts.md`.

- `src/sandbox.rs`: `Sandbox::run(ScriptRun) -> ScriptOutcome`, the port of `runScript`.
- `src/live.rs`: `PropertyList`, `Url`, `LiveBody`, `LiveRequest`.
- `src/send.rs`: `pm.sendRequest` up to the wire; `HttpPort` is the seam `http/` fills.
- `src/chain.rs`, `src/tests.rs`: `resolveScriptChain`, `countTests`.
- `src/faker.rs`: `FakerSource`, a `DynamicSource` backed by the bundled faker.
- `src/modules.rs`: the twelve modules `require` may load.
- `js/pm.ts`: the JavaScript half of the pm shim. `js/build.ts` bundles it, the sandbox modules,
  `scripts/expect.ts` and `vars/dynamic/` into `src/js/`, which is generated and committed.

After editing `js/pm.ts`, or after a sandbox module's version changes, run from the repo root:

```sh
bun rust/core-scripts-rs/js/build.ts          # rewrite src/js/
bun rust/core-scripts-rs/js/build.ts --check  # fail if src/js/ is stale
```

`cargo test` runs the ported suites; `cargo run --release --example bench` prints the timings,
and `cargo run --release --example bench -- '<script>'` runs one script and prints its output.
`known-diffs.jsonl` lists where the output differs from the TypeScript today, each citing its ADR.
