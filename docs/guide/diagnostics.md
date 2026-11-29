# The log and debugging

## The log

The app writes one log, `preman.log`, holding process lifecycle, engine host spawns, exits and
crash reasons, every failure the engine turned into an error you saw, and everything the engine
wrote to its own output. **Settings ▸ Diagnostics** shows it as it is written and reveals the log
folder for you. The folder is:

| Platform | Log folder                       |
| :------- | :------------------------------- |
| macOS    | `~/Library/Logs/preman`          |
| Linux    | `~/.config/preman/logs`          |
| Windows  | `%APPDATA%\preman\logs`          |

Each line is timestamped and carries one of `INFO`, `WARN`, `ERROR` or `FATAL`; a line from an
engine host names the workspace it serves:

```
2026-11-28T07:13:39.692Z INFO  preman starting: 1.4.0 (tauri 2.12.0, webview 21621.1.15.11.10)
2026-11-28T07:13:39.701Z INFO  preman-engine-acquiring-core: engine host started for /Users/you/repos/acquiring-core
2026-11-28T07:13:49.283Z WARN  preman-engine-acquiring-core: proto not loaded: cannot read /Users/you/repos/acquiring-core/api/proto/refund.proto
```

The log rotates once at 2 MiB, to `preman.log.1`.

There is nothing to turn on and nothing to filter, and it holds no traffic at all: no URL, no
header, no body, no variable. The engine resolves `{{token}}` before it sends, so a log that
recorded a request would be a credential file with a different name; the console drawer is where you
look at a request. It does name files inside your workspace, which means your home directory is in
it — worth a glance before you attach one to a bug report. See
[ADR 035](../decisions/035-the-log-contains-no-traffic.md),
[ADR 036](../decisions/036-the-log-says-how-bad-it-was.md) and
[record 077](../decisions/077-diagnostics-without-node.md).

## A crash

A panic in the shell, in an engine host or in the page is written to the log at `FATAL`, with where
it happened and a backtrace. That line is what a bug report needs.

## Debugging the engine

Each open workspace has its own engine host: the app's own binary, started without a window as
`preman --engine-host <workspace>`. **Settings ▸ Resources** lists the shell, each engine host and
the webview with their memory; find a host's process id with `ps` (or Activity Monitor, or Task
Manager) by that argument, and attach `lldb` (or your platform's debugger) to it. There is no
JavaScript inspector: scripts run in QuickJS, which speaks no debugger protocol.

To run the app from source with a debug build, see [Building from source](install.md#building-from-source).
