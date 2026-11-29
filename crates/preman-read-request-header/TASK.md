# Port `readRequestHeader` to Rust

`readRequestHeader` (`packages/core/src/workspace/collections.ts:96`) took 35% of `node --import ./rust/ts-source.mjs packages/cli/src/bin.ts -d /private/var/folders/s7/cnxdyt5j1hq7fl_krgj8qfzw0000gn/T/opencode/ra/ws5000 lint`. Port it, and only it, in `src/port.rs` of this crate (/Users/lap16078/Documents/repos/preman/crates/preman-read-request-header). The bindings, the recorded cases and `rust-anything.json` are generated: leave them as they are.

## Rules

- Match the original exactly on every recorded case in `cases.jsonl`: values, errors and their messages, edge cases (empty input, Unicode, large numbers). Read the original first; port its behavior, not a cleaner idea of it.
- No `unwrap`, `expect` or `panic!` outside tests; no `unsafe` without a `// SAFETY:` comment.
- Keep helpers private; only the unit's functions are `pub`.
- Never hard-code recorded outputs or weaken tests; gate checks both.

## Loop

```sh
rust-anything build .
rust-anything diff .     # every recorded case must match
rust-anything gate .     # fmt, clippy, tests, unsafe, API, diff
```

Done when `diff` matches every case and `gate` passes. Do not switch the port on; `rust-anything go` does that once both pass.
