# 092: The app serves agents over MCP, off until turned on

Status: Accepted

## Decision

The desktop app serves the Model Context Protocol, so an agent on the same machine can list, read,
run and edit the requests of the workspaces the app knows. It is off until turned on in Settings →
MCP, and the tab says what an agent may do through it:

- **Where it runs.** In the app, not in an engine host and not in `crates/`. The server
  (`apps/desktop/src/mcp/`) is a Streamable HTTP endpoint on `127.0.0.1` (port 47825 by default),
  built on `rmcp` and served by `axum` on the app's own Tokio runtime. Each tool call becomes the
  same `HostCall` the window sends, through the same `Hosts`, so the engine is unchanged and still
  knows nothing of what is in front of it (067).
- **Two ways in.** An agent that speaks HTTP is given the URL and a bearer token. An agent that only
  starts a process is given the app's own binary with `--mcp`, a stdio bridge that reads the port
  and token from `state.json` and forwards each message to the running app. The bridge answers
  "open preman and turn it on" when nothing listens; it never starts an engine of its own.
- **Who may call.** A request carries `Authorization: Bearer <token>` or is refused with 401, and a
  request carrying any `Origin` is refused with 403, which closes the server to web pages: an agent
  sends no `Origin` and a browser always does. The token is 32 random bytes, kept in `state.json`
  beside the settings, regenerated from the tab, and never logged.
- **What it may do.** Reading is what turning it on allows: `list_workspaces`, `list_requests`,
  `read_request`, `search`, `get_variables`, `describe_grpc`, `as_command`, `read_body`. Running
  (`run`, `wait_run`, `cancel_run`) is a separate switch, on by default; editing (`write_request`,
  `import_request`, `set_variable`) is a third, off by default. A tool that is off is not listed,
  rather than listed and refused. Changing a switch or the token takes effect on the next request
  without restarting the listener; only turning it on or off or moving the port does.
- **Stateless.** Every request is answered on its own (`rmcp`'s stateless mode, JSON responses): the
  app keeps no MCP session an agent would have to re-establish after the app restarts.
- **What it touches.** A workspace argument is optional and defaults to the one open in the window,
  then to the only one the app knows; a name matches a root or a workspace name, and two matches are
  an error that lists both. A request is named by its id, its path of names (`payment/Echo`) or a
  unique name, with the same rule. A run's environment defaults to the one the window chose for that
  workspace. A workspace that is not open gets an engine host that is reaped after the idle timeout,
  as a released one is; the open one is never reaped by an agent's call (`Hosts::lend`).
- **What the window sees.** An agent's run on the open workspace is a run like any other: its events
  reach the window, so the response pane shows it. An agent's write to a request open in a tab is
  announced as an external change (011), so a clean tab reloads and a dirty one shows the conflict.

## Rationale

An agent working on a service wants to call the service's endpoints the way its developer does,
with the workspace's environments, auth and scripts. The CLI already does that, but an agent driving
`preman run` reads a terminal rendering, cannot hold a response body to page through, and starts a
fresh engine, proto compile included, on every call. MCP is the interface agents already speak.

The server lives in the desktop app rather than in a new `preman mcp` command because the user asked
to turn it on in the app, and because the app already holds what an agent needs and a CLI would
rebuild: one warm engine per workspace (068), the environment the user picked, and a window that can
show the user what the agent did. Putting it in an engine host was refused: one server per
workspace would be one port per workspace, and an engine host may not know it has a front end.

A stdio-only server was refused because it would be a process outside the app, with its own engines,
invisible to the window. HTTP-only was refused because several agents start servers as processes and
cannot be given a URL. So the bridge is the app's own binary, the same move 068 made for the engine,
and it carries no logic beyond forwarding.

`rmcp` is the official Rust SDK. Writing the protocol by hand (JSON-RPC, initialize, tool schemas)
was a day's work and a permanent chase after a protocol that is still changing; the SDK's cost is
about a hundred locked crates, most of them already here for Tauri and gRPC.

The token and the `Origin` check exist because `127.0.0.1` is not a boundary: any process on the
machine, and any page in a browser through DNS rebinding, can reach it. The permissions exist
because running a request can move money in the services preman is pointed at, and editing writes
files in someone's checkout; a user turning the server on to let an agent read should not have
granted either.

## Consequences

- `apps/desktop` gains `rmcp`, `axum` and `tokio-util`. `preman-protocol` gains `mcp.rs`: the
  settings, the server's state and the tab's view of both. The engine crates are unchanged.
- The log names each tool call, whether it was refused and how long it took, and never its
  arguments or its answer (035). The response pane is where an agent's request can be seen.
- `get_variables` masks values whose key looks like a credential (`token`, `secret`, `password`,
  `key`, ...). That is a heuristic, because nothing in the format marks a secret, and `run` sends
  the real values regardless. An agent that can run can always read a credential back from an echo
  server; the switch, not the mask, is the protection.
- A run's answer carries each request's head, tests, console and the first 32 KiB of its body, with
  the body's handle so `read_body` can page through the rest (013). The app keeps the last 32 runs an
  agent started; a run that outlives `wait_seconds` is collected by `wait_run`.
- A run on a workspace that is not open can outlive its engine host if it takes longer than the idle
  timeout (5 minutes). Accepted: such a run is not what the server is for, and the call says the
  engine stopped.
- Changing the shared proto root stops every engine (as before); an agent's call in flight then gets
  the stopped-engine error and the next one starts it again.
- Two copies of the app on one profile are already refused (074), so one port per profile holds. A
  throwaway profile (`PREMAN_PROFILE_DIR`) has its own settings, off by default, so the e2e suites
  never listen.
