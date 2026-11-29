# 077: Diagnostics without Node

Status: Accepted; amends 035 and 040

Condenses ADR-049 and ADR-050 of the migration
([docs/migration/DECISIONS.md](../migration/DECISIONS.md)).

## Decision

The log keeps 035's, 036's and 056's rules: one file, `preman.log`, no traffic, four levels, the
engine's lines tagged, watchable from Settings while it is written (`apps/desktop/src/diagnostics.rs`).
There is no Node diagnostic report and no inspector: a panic in the shell, an engine host or the page
is written to the log at `fatal` with its location and backtrace. `PREMAN_INSPECT` is read by
nothing. To debug an engine host, attach `lldb` (or the platform's debugger) to the process
started as `preman --engine-host <workspace>`.

Resources (`apps/desktop/src/resources.rs`) keeps 040's rule that nothing samples while the tab is
shut. It shows resident memory per process — the shell, each engine host, and the webview — and on
macOS counts WebKit's helper processes (content, GPU, networking) that started after the app,
because they are XPC services with no public link back to the app that started them. The tab says
so. Peak is the highest value seen while the tab was open.

## Rationale

The Rust shell and its hosts run no Node, so a Node report or inspector has nothing to attach to,
and QuickJS speaks no debugger protocol to bridge. Dropping the WebKit helpers from Resources would
understate the app's memory by about half; private WebKit SPI would tie the count to the app at the
cost of an API Apple does not promise.

## Consequences

A bug report gets a log line and a backtrace, not a heap snapshot or a report file. Another WebKit
app launched after preman is counted in its Resources rows.
