# Running preman locally

## Install

```sh
bun install
```

Rust comes from `rustup`; the workspace's `rust-version` is in the root `Cargo.toml`, and the page
needs the `wasm32-unknown-unknown` target and `dx` (dioxus-cli 0.7.10). The bun version is pinned
in `.bun-version`. A fresh git worktree needs its own `bun install` before `cargo xtask web` can
bundle the island; it shares `target/` with nothing.

## Build

`cargo xtask help` lists every step. What they produce:

| Command                     | Output                                                                    |
| --------------------------- | ------------------------------------------------------------------------- |
| `cargo build -p preman`     | `target/debug/preman`, the CLI                                            |
| `cargo xtask web`           | the CodeMirror island (vite), then the Dioxus page in `target/dx/`        |
| `cargo xtask desktop build` | the page, then `target/debug/preman-desktop`, which embeds it             |
| `cargo xtask dist`          | the release CLI and its archive with the google protos, in `target/dist/` |

The desktop binary embeds the built page at compile time, so a page change needs `cargo xtask web`
before the desktop build, and `cargo test --workspace` needs it once before it compiles at all.
`cargo xtask desktop` and `cargo xtask test` run it for you.

## Launch the desktop app

```sh
cargo xtask desktop                      # build the page and the shell, then run it
target/debug/preman-desktop <workspace>  # an unchanged build, against one workspace
```

A folder on the command line, or `PREMAN_WORKSPACE`, opens that workspace and skips the
open-workspace dialog. The same binary is also each workspace's engine process
(`preman-desktop --engine-host <root>`); you never start that by hand.

## Run the CLI from source

```sh
cargo run -q -p preman -- --help
cargo run -q -p preman -- list -d tests/fixtures/ws
cargo run -q -p preman -- run payment/Ping -d tests/fixtures/ws --url localhost:50051
```

`-d` points at a workspace; without it the CLI searches upward from the cwd, which inside this repo
finds nothing useful. The full option list is `apps/cli/src/help.txt`; read it there rather
than trusting a copy.

The flags that matter when poking at a workspace you do not own:

- `--var k=v` overrides one variable for the run, repeatable
- `--no-save` stops the run writing modified variables back to the environment file
- `--url <target>` retargets without editing the request
- `--bail` stops a collection run at the first failure
- `-v` shows body, headers, metadata and trailers

Prefer an exact selector (`payment/Ping`) over a partial one. Ambiguity is an error that lists the
candidates rather than a guess, so a vague selector costs a round trip.

Exit codes live in `crates/preman-errors`: `0` ok, `1` usage or config, `2` transport, `3`
business `return_code`, `4` a failed `pm.test`. A collection run reports the worst outcome in that
order. Exit `0` is the only one that means the call did what the request intended - a `2` with a
printed response is still a failure.

## Where the app keeps its data

The app reads the Electron app's files in the Electron app's place (ADR-004), so an installed build
and a source build share preferences, window bounds, open tabs and unsaved drafts.

| What      | macOS                                             | Elsewhere                             |
| --------- | ------------------------------------------------- | ------------------------------------- |
| app state | `~/Library/Application Support/preman/state.json` | `<config dir>/preman/state.json`      |
| log       | `~/Library/Logs/preman/preman.log`                | `<config dir>/preman/logs/preman.log` |

`apps/desktop/src/store.rs` owns `state.json`: written atomically, and a file it cannot read is a
first launch rather than a crash. Nothing above lives in the workspace, so `git status` in a
workspace stays clean while the app is open.

## Isolate a run

```sh
T=$(mktemp -d)
PREMAN_PROFILE_DIR="$T" target/debug/preman-desktop "$PWD/tests/fixtures/ws"
```

`PREMAN_PROFILE_DIR` replaces the app data directory for that launch, state and log both (the log goes to `$T/logs/`); it is
what every WebdriverIO spec does (`tests/e2e/launch.ts`).

## Reset

Quitting the app writes state, so delete while it is not running:

```sh
rm -f ~/Library/Application\ Support/preman/state.json
```

That returns the app to the first-run state without touching any workspace on disk.
