# Agents over MCP

The desktop app can serve the [Model Context Protocol](https://modelcontextprotocol.io), so a coding
agent on the same machine (Claude Code, Cursor, Codex, OpenCode and the like) can list, read, run and
edit the requests of the workspaces the app knows. The agent's runs show in the window like your own.
[Decision 092](../decisions/092-the-app-serves-agents-over-mcp.md) explains why it is built this way.

## Turning it on

Open **Settings → MCP** and tick **Serve agents**. The status line says where the server listens,
`http://127.0.0.1:47825/mcp` unless you change the port. It is off until you turn it on, it only
listens on `127.0.0.1`, and it stops when the app quits.

**Access** says what an agent may do:

| Switch         | Tools                                                                                                                     | Default |
| :------------- | :------------------------------------------------------------------------------------------------------------------------ | :------ |
| Serving at all | `list_workspaces`, `list_requests`, `read_request`, `search`, `get_variables`, `describe_grpc`, `as_command`, `read_body` | off     |
| Run requests   | `run`, `wait_run`, `cancel_run`                                                                                           | on      |
| Edit requests  | `write_request`, `import_request`, `set_variable`                                                                         | off     |

A tool that is switched off is not offered to the agent. A change applies to the agent's next call;
it need not reconnect.

## Connecting an agent

1. Under **Connect an agent**, pick your agent's tab: **Claude Code**, **OpenCode**, **Cursor** or
   **Codex**.
2. Pick how it connects: **HTTP** or **stdio**.
3. Click **Copy with token** (or **Copy** for stdio) and paste where the line under it says.

The window shows the snippet with the token masked; only the copy carries it.

| Agent       | Where the snippet goes                                     |
| ----------- | ---------------------------------------------------------- |
| Claude Code | run it in a terminal (`claude mcp add ...`)                |
| OpenCode    | `opencode.json`, or `~/.config/opencode/opencode.json`     |
| Cursor      | `~/.cursor/mcp.json`, or `.cursor/mcp.json` in one project |
| Codex       | `~/.codex/config.toml`                                     |

Over HTTP the agent talks to the server directly, and the config carries the token. In Cursor's
shape:

```json
{
  "mcpServers": {
    "preman": {
      "url": "http://127.0.0.1:47825/mcp",
      "headers": { "Authorization": "Bearer <token>" }
    }
  }
}
```

Over stdio the agent starts the app's own binary (the tab shows its path on your machine), which
with `--mcp` forwards to the running app and reads the token itself, so nothing secret is pasted. In
Codex's shape:

```toml
[mcp_servers.preman]
command = "/Applications/preman.app/Contents/MacOS/preman"
args = ["--mcp"]
```

Either way the app must be open with the server on; otherwise the agent is told to open preman and
turn it on. **Regenerate** replaces the token, and every agent holding the old one is refused from
its next call.

## What the tools take

- `workspace` is optional everywhere. Without it a tool uses the workspace open in the window, or the
  only one the app knows. With it, give the workspace's folder or its name.
- `request` is a request's id (`list_requests` shows it), its path of names (`payment/Echo`) or a
  name that is unique in the workspace. Two matches are an error that lists both.
- `run` uses the environment chosen in the window for that workspace unless given `environment`. It
  waits up to `wait_seconds` (60 by default) and answers each request's status, headers, timings,
  tests, console and the first 32 KiB of its body. `read_body` pages through the rest by the body's
  handle; `wait_run` picks up a run that was still going.
- `get_variables` hides the values of keys that look like credentials (`token`, `secret`,
  `password`, …). That is a guess from the name; a run still sends the real values.

## What is protected, and what is not

Every call carries the token, and a call from a web page is refused, so a site open in your browser
cannot reach the server. Any program you run as yourself can read the token from the app's
`state.json`, as it can read the workspace's files; the server is for agents you already trust with
your checkout. The log records each tool's name and how long it took, never what it was asked or
answered ([The log and debugging](diagnostics.md)).
