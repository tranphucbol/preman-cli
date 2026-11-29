# 062: Rust ports are optional native builds, with the TypeScript as fallback and reference

Status: Superseded by 063

## Decision

A hot core function may have a Rust port under `crates/<crate>/` (`rust/<crate>/` until the move of ADR-066 in [`docs/migration/DECISIONS.md`](../migration/DECISIONS.md)), made and checked with
`rust-anything`: its recorded cases (`cases.jsonl`, taken from the TypeScript) must all match and
`rust-anything gate` must pass before the port is used. The first is `readRequestHeader`
(`crates/preman-read-request-header`), which reads every request file when a workspace opens and when
`lint` runs.

The TypeScript stays, whole, as the reference the port is recorded against and as the fallback.
Callers read through a dispatcher (`readHeader` in `workspace/collections.ts`) that `loadNative`
(`src/native/load.ts`) binds once, at module load, to the port when a build for
`${platform}-${arch}` loads and to the TypeScript otherwise. The port's errors are rethrown as
`PremanError`, which is what the TypeScript throws.

The `.node` is a Node-API module, so one build per platform serves Node, Bun and Electron's utility
process without a rebuild. `bun run native` builds `crates/<crate>/prebuilt/<platform>-<arch>/`
(`index.cjs` and the `.node`); `vite.native.ts` copies every directory there beside the CLI bundle
and the engine bundle, as `native/<crate>/<platform>-<arch>/`. `bun run build` never compiles Rust.
The release workflow builds macOS arm64 and x64, Linux x64 and arm64 (on Ubuntu 22.04, for glibc),
and Windows x64. The npm package carries all five and the arm64 DMG carries its own, unpacked from
the asar.

`PREMAN_NATIVE=off` runs the TypeScript; `PREMAN_NATIVE=require` makes a port that cannot load an
error. CI's test job and both release smoke tests set `require`. The engine host logs which code
answered.

## Rationale

`readRequestHeader` was the largest single cost of `lint` and of `buildCatalog`: a full YAML parse
per file, about 0.2ms each. The port parses with `yaml-rust2` and reproduces the `yaml` library's
YAML 1.2 core schema, uniqueness errors, tag and alias handling, and Node's `fs` error text. Measured
on a 5000-request workspace on an M-series Mac: `buildCatalog` drops from about 1100ms to about 690ms
under Node, and `preman lint` from about 2.4s to about 1.9s.

Keeping the TypeScript is the point, not leftover caution. A contributor without Rust, a platform the
release did not build for, and a musl Linux all get it and get the same answers. And the recorded
cases have to be taken from something: a port that replaced the original would have no reference
left to check against.

Prebuilt binaries in per-platform npm packages (`optionalDependencies`) were refused for now. They
are the standard shape for large addons, but they mean five more published packages and a version
lockstep between them, for a one-megabyte library. One package with five builds in `dist/native/`
costs about five megabytes of download.

Rewriting the CLI or the engine in Rust was not the question. The unit is one function, and the
interface the CLI and the window call does not change.

## Consequences

- Every bundle is bigger by one `.node` per platform it carries, about 1MB each.
- A YAML syntax error from the port has the same class and file path but different wording after
  the colon: `yaml-rust2`'s message, not the `yaml` library's line-and-snippet one. `rust-anything
diff` compares errors by class, and so does `test/native.test.ts`. A missing file reads the same
  in both.
- The port emits no `YAMLWarning` for an unresolved tag; the value is the same string.
- `rust-anything diff` and `gate` run only where the cases were recorded, because the cases name
  files by absolute path. CI instead runs `cargo fmt`, `clippy` and `cargo test` on the crate, and
  `test/native.test.ts` compares the port with the TypeScript over the fixtures on Linux and macOS.
- A change to `readRequestHeader` makes the recording stale, and `gate` says so. Re-record, port
  the difference, and rebuild with `bun run native`. Until then the two disagree.
- `rust-anything enable` and `disable` do not apply: the dispatcher is written by hand because the
  generated block finds the crate relative to the source file, which no bundle has.

> Superseded by ADR 063. The Rust tree became the product instead of a set of optional builds
> under the TypeScript, and Phase E2 of the port (ADR-066 in [`docs/migration/DECISIONS.md`](../migration/DECISIONS.md)) deleted the
> Node-API builds, `bun run native`, `PREMAN_NATIVE` and the loader. `readRequestHeader` is the
> TypeScript again everywhere it runs; its port is `preman_workspace::collections::read_request_header`,
> still checked against the same recorded cases by `cargo test -p preman-workspace`.
