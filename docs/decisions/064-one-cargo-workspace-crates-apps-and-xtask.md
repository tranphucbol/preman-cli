# 064: One Cargo workspace: crates for the engine, apps for the front ends, xtask to build

Status: Accepted

Condenses ADR-066, ADR-067, ADR-068 and ADR-077 of the migration
([docs/migration/DECISIONS.md](../migration/DECISIONS.md)).

## Decision

The repository is one virtual Cargo workspace at its root: resolver 3, one `Cargo.lock`, one
`target/`, `[workspace.dependencies]`, `[workspace.lints]` and shared profiles. `default-members`
leave out the wasm page, which only builds for `wasm32-unknown-unknown`.

- `crates/preman-*` are the libraries: the engine, its parts, and the front ends' shared contract
  (`preman-protocol`). The directory name is the package name; there is no `core-` prefix and no
  `-rs` suffix.
- `apps/cli` is the `preman` package and binary. `apps/desktop` is the Tauri shell, package and
  binary `preman-desktop`; `tauri.conf.json` keeps `mainBinaryName = "preman"`, so bundles, the
  updater's swap and users see `preman`. `apps/web` is the Dioxus page (`preman-web`), with the
  CodeMirror island under `apps/web/island`.
- `xtask/` is the one build tool, `cargo xtask <command>` through `.cargo/config.toml`. It depends
  on the standard library only and shells out to cargo, dx, vite, bun, node, npx and WebdriverIO in
  the order their outputs depend on, so CI and a person at a terminal run the same steps.
- `cargo test --workspace` (or `cargo xtask test`, which builds the page first) is the one test
  command.

The JavaScript that remains is the CodeMirror island (`apps/web/island`, `@preman/island`), the
sandbox's bundled scripts (`crates/preman-scripts/js`, `@preman/scripts-js`), the WebdriverIO suites
(`tests/e2e`), the CLI cases' fixture servers (`tests/cases`) and the npm launcher (`npm/`). The root
`package.json` exists for those and nothing else.

## Rationale

The port grew one crate per TypeScript folder, 24 separate Cargo workspaces with their own lockfiles
and a 69 GB pile of `target/` directories, and a run crate that depended on a desktop crate. One
workspace gives one resolution of every dependency, one lint table and one place to build. Merging
the pairs the generator split (tls with its rustls glue, vars with its dynamic values, grpc with its
client, the CLI with its binary, the updater into the desktop) leaves crates that each say what they
are.

The desktop crate is not called `preman` because one `target/` cannot hold two binaries of that name.
A second build folder for one of them would undo the point of having one.

`xtask` has no clap or xshell: a dozen subcommands do not repay a slower cold build on every CI
runner.

## Consequences

`git log --follow` finds a file's history across the moves, which were committed apart from edits.
After a local `cargo xtask desktop package`, Tauri renames its output in place, so
`target/release/preman` is the desktop app until the CLI is built again; scripts name
`preman-desktop` when they mean the app. `xtask` parses its own arguments by hand. A crate must not
force a feature on a shared dependency (`serde_json/arbitrary_precision` once broke five unrelated
test targets this way), because in one workspace a feature turned on anywhere is on everywhere.
