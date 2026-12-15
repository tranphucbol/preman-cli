# 125: Code mocks run Postman's scripts in preman's sandbox

Status: Proposed; amends 122 (code mocks only)

## Decision

preman reads and runs Postman 12's code mocks from the files Postman writes, unchanged: a folder
`postman/mocks/<slug>/` with `config.yaml` (or `config.yml`) and one JavaScript file per scenario,
plus the same shape under `postman/.dependencies/mocks/`, read only. It never writes Postman's
metadata on read: no `id` filled in, no legacy migration, no recreated or deleted handlers. It writes
only what the user does through preman, in Postman's shape, splicing YAML as
[069](069-a-yaml-edit-splices-only-the-edited-value.md) requires.

The scripts run in preman's QuickJS sandbox ([070](070-scripts-run-in-quickjs-on-bundled-library-builds.md)),
not in a Node process. Each running mock gets one long-lived runtime and realm on its own thread,
with a memory limit, the script deadline per call, and a Node facade: `http.createServer` with
request and response objects, `url`, `querystring`, `events`, `buffer`, `util`, `path`, `timers`, a
`crypto` subset and `assert`, beside the libraries the sandbox already bundles. A script that
requires anything else is marked `needs Node` before it starts, with the module, file and line.

preman owns the socket. Each running code mock is its own listener on `preman-mock`'s server, on the
port in `config.yaml` or the first free one from 4500 as Postman picks it, and the server answers
through a port with two implementations: the example route table of
[122](122-one-local-listener-mocks-and-captures.md), unchanged, and the script runtime in a new
crate, `preman-mock-js`. Every call is captured, journalled and refused as example calls are.

Scenarios, `x-mock-scenario`, the `latency`, `rate_limit`, `chaos` and `error` conditions,
`x-mock-session` and the `pm.state` API follow Postman, with Postman's answer bodies. `pm.state` is
per workspace, mock and session, held in memory by the mock and written behind to a `mock_state`
table in `history.sqlite`; it is never in the workspace and never shared with Postman.

## Rationale

Postman 12.40.4 runs a code mock in a forked Node process (its Electron run as Node), compiles the
script with full `require`, patches `http.createServer` so that it owns the port, and keeps
`pm.state` in its dataset engine daemon in the app profile. The format on disk is what a team
commits, so reading it as Postman writes it is what makes a workspace work in both apps.

QuickJS over a Node child process. A Node child runs every script, but preman would then need Node
18 or later on every machine where a mock starts (Postman ships its own), a worker script, an IPC
protocol, process supervision on three platforms, about 40 to 50 MB per running mock, and it would
run a cloned workspace's script with the user's full rights, which no other script in a workspace
has in preman. The sandbox needs none of that and starts a script in a few milliseconds. What it
costs is the facade and the scripts it cannot run. Postman's own guidance for scripts that also run
in its cloud already rules out `fs` and packages outside `pm.require`, so the scripts written to be
shared are the ones the facade covers, and the rest are named before they start rather than failing
on a call.

preman's listener over the script's. Postman lets the worker own the socket and learns about calls
from its logs. With preman in front, a code mock's calls land in the same capture, journal,
history, Calls view and MCP tools as example calls, and the Host check, body limit and loopback
journal hold for both.

One listener per code mock over one listener for all. A Postman script matches whole paths
(`url === "/cart/items"`); routing several mocks under one port would need a prefix the script does
not expect, and clients already point at each mock's own base URL.

`history.sqlite` for `pm.state` over the workspace or a second file. State in the workspace would be
a file Postman does not write and every call would dirty the tree. The history file already has a
writer thread, a migration path and is shared by the CLI and the desktop. The cost is a schema step
and keeping clear history and clear state apart.

## Consequences

- 122 rejected a committed mock definition and a stateful store. Both now exist for code mocks
  because Postman defined them; the example mock is unchanged.
- The sandbox gains a realm that outlives a run, `setInterval`, and its first memory limit
  (`Runtime::set_memory_limit`; 070 describes a memory cap that the code never set).
- Scripts that need `fs`, `child_process`, outgoing `http` or `https`, or npm packages from
  `node_modules` do not run in preman. `pm.mock`, `pm.datasets`, `overrides.bypass`, `origin`,
  HTTPS, WebSocket and, until a later phase, streaming responses are not supported.
- State set in Postman is not seen in preman and the other way round.
- An unknown `x-mock-scenario` answers with the default scenario, as Postman does; the call is
  marked and the response carries `x-preman-mock-scenario`.
- `history.sqlite` moves to schema 4 (`mock_state`, and a `mock` column on `mock_calls`).
- The desktop's "Mock server" section becomes "Mocks", with the example mock as its first row and
  each code mock as a tab with Logs, State and Endpoints. The page has 150,355 B of wasm headroom
  (124); if the tab crosses that line, a record redraws it by
  [106](106-the-page-weighs-what-it-carries.md), not this one.
- Estimated size: about 1,500 lines of TypeScript facade, 3,500 lines of Rust across
  `preman-mock-js`, `preman-workspace`, `preman-history` and the CLI, 3,500 across the desktop and
  the page, and 2,500 of tests. No new third-party crate.
