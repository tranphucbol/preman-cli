# Diagnosing a running app

Three places to look when "it did not work": the window (the Dioxus page in a webview), the shell
process, and one engine host per open workspace. The engine host is the same binary started as
`preman-desktop --engine-host <root>`.

## The log

One file, always on, nothing to enable.

| macOS                                | Elsewhere                               | What             |
| ------------------------------------ | --------------------------------------- | ---------------- |
| `~/Library/Logs/preman/preman.log`   | `<config dir>/preman/logs/preman.log`   | the current log  |
| `~/Library/Logs/preman/preman.log.1` | `<config dir>/preman/logs/preman.log.1` | the previous one |

With `PREMAN_PROFILE_DIR` set, it is `$PREMAN_PROFILE_DIR/logs/preman.log` instead. It rotates at
2 MiB and there are never more than the two files (`apps/desktop/src/diagnostics.rs`).

Each line is a timestamp, a level, and a message. The levels are `INFO`, `WARN`, `ERROR`, `FATAL`.
Engine lines are tagged with the host they came from (`preman-engine-<workspace>`), which is how
you tell two open workspaces apart:

```
2026-11-28T07:13:39.706Z INFO  preman-engine-ws: engine host started for /Users/you/repos/ws
2026-11-28T07:13:45.283Z WARN  preman-engine-ws: proto not loaded: cannot load .../openapi.yaml
```

```sh
tail -f ~/Library/Logs/preman/preman.log
```

The same lines stream into Settings → Diagnostics in the app.

**What is in it:** process and host lifecycle, engine failures, protos that would not load, and the
paths named in banners the user was already shown.

**What is never in it:** a URL, a header, a body, a variable name or a variable value. The engine
resolves `{{token}}` before it sends, so a log that recorded a request would be a credential file
under another name. That is a decision, not an omission - see
[ADR 035](../../../../docs/decisions/035-the-log-contains-no-traffic.md) and
[ADR 036](../../../../docs/decisions/036-the-log-says-how-bad-it-was.md).

It does name files inside the workspace, which means it contains your home directory. Read it
before attaching it to a bug report, and never paste it wholesale.

To see a request and its response, use the console drawer in the app. It logs every call the app
makes, with `pm.sendRequest` calls indented under the request that caused them.

## The engine host output

An engine host's stderr is its log: each tagged line is written to the one log at the level the
engine gave it, and the last 200 lines (each cut at 4 KiB) are kept for a failure banner. A host
that exits non-zero is respawned three times; after that the window shows the failure with that
tail (`apps/desktop/src/hosts.rs`).

If a workspace opens to a broken pane rather than to rows, read the tail first: the host failed
before it could answer, and the reason is in its own output rather than in the page.

## Panics

The build aborts on a panic. The shell writes what panicked to the log at `FATAL` before it dies;
an engine host prints it to stderr as tagged `FATAL` lines, which reach the same log. There is no
separate crash report file.

## The inspector

A debug build (`cargo xtask desktop`) has View → Toggle Developer Tools (Alt+Cmd+I): the webview's
inspector, for the page's DOM, console and network. A release build has no inspector. For the Rust
side, attach a native debugger (lldb, CodeLLDB) to `target/debug/preman-desktop`; an engine host is
a child process with `--engine-host` in its arguments.

## Reproducing without the window

If a failure is in the engine rather than the window, the CLI runs the same crates against the same
workspace, and its output is not filtered by a pane:

```sh
cargo run -q -p preman -- run <collection/request> -d <workspace> -v --no-save
```

`--no-save` keeps a diagnostic run from writing variables back. If it fails there, it is an engine
bug and a cargo test in the crate that owns it can hold it. If it only fails in the app, the
difference is `apps/desktop/` or `apps/web/`, and their tests are where it gets pinned down.
