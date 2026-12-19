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

| Switch         | Tools                                                                                                                                                                                                                                                                                                                                                           | Default |
| :------------- | :-------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | :------ |
| Serving at all | `list_workspaces`, `list_requests`, `read_request`, `search`, `get_variables`, `describe_grpc`, `describe_topic`, `as_command`, `read_body`, `list_history`, `read_history`, `list_flows`, `read_flow_run`, `mock_status`, `list_mocks`, `list_mock_calls`, `read_mock_call`, `read_mock_state`, `open_request`, `reveal`, `list_tabs`, `read_tab`, `close_tab` | off     |
| Run requests   | `run`, `wait_run`, `cancel_run`, `send_tab`, `run_flow`, `start_mock`, `stop_mock`, `clear_mock_state`                                                                                                                                                                                                                                                          | on      |
| Edit requests  | `write_request`, `import_request`, `set_variable`, `create_request`, `edit_tab`, `select_environment`                                                                                                                                                                                                                                                           | off     |

A tool that is switched off is not offered to the agent. A change applies to the agent's next call;
it need not reconnect.

**Window** says where a tab an agent opens or creates shows up: **In the background** (the
default; you stay on your tab), **In front**, or **As the agent asks**. **Bring the window
forward** raises the app when a tab opens in front; it is off by default.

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
- `run` and `send_tab` run a [SQL request](sql.md) read-only: a statement that changes data is
  refused, even when the request allows writes.
- `run` takes an optional `purpose`: one line on why the agent is sending it, shown beside the run in
  the app's [History](history.md).
- `list_history` lists what was sent in a workspace, newest first, by the user and by agents, and
  filters by `request`, `text`, `source` (`all`, `you`, `agents`) and `outcome` (`any`, `ok`,
  `failed`); `read_history` reads one entry whole, with its body's first 32 KiB.
- `list_flows` lists the workspace's flows (`postman/flows/*.flow`, and those in its folders) with their inputs, scenarios,
  problems and last run. `run_flow` runs one, named by its id, its file name or a unique name, with
  `inputs`, `scenario`, `environment` and `timeout_seconds`, and waits like `run`; it answers the
  stop explanation and every firing. `cancel_run` stops it. `read_flow_run` reads a kept run back
  by its run id, its number in [History](history.md) or `last`: the stop explanation, each firing
  and its outcome, the misses of each listening node grouped by reason, and a preview of every
  packet. A long run answers its first and last firings and packets, with `truncated` saying how
  many there were.
- `start_mock` starts the workspace's [mock server](mock.md) the way the window's **Start** does,
  from the settings the window keeps, with an optional `port` and `environment`; a remembered port
  that is busy moves to a free one, a `port` the agent gives fails instead. It, `stop_mock` and
  `mock_status` answer the state, the listener's URL, its journal's URL and how many calls it kept.
  `list_mock_calls` lists the calls the mock received since it last started, the newest 50 unless `limit` (at most 1000)
  says otherwise, or the first after `since`, an id; `read_mock_call` reads one by `id` with its
  answer, credential-looking headers masked and each body cut at 32 KiB like `read_body`.
- The same tools reach a [code mock](mock.md#code-mocks) under `postman/mocks` when `mock` names
  one, by the name `list_mocks` gives, its folder's name or its title. `list_mocks` lists the
  example mock and each code mock with its scenarios, its `// @endpoint` lines, its state and
  address, and why preman cannot run it when it needs Node. `start_mock` with `mock` also takes a
  `scenario` for calls without `x-mock-scenario`. `read_mock_state` reads a code mock's
  `pm.state`, running or not, and `clear_mock_state` deletes one `key`, one `session` or all of
  it. No tool writes a mock's script: an agent edits those files like any other.
- The tab tools act on the workspace open in the window, and are refused while the window is closed
  or shows another workspace. They find a request by `collection` (a name or id), `folder` (a path
  of names inside it, `Orders/Refunds`) and `request` (a name in that folder, an id or a whole
  path). Two matches are an error listing each one's id and path; none lists what the folder holds.
- A tab is named by its request's id, which `open_request`, `create_request` and `list_tabs`
  answer, or `active` for the tab you are on.
- `edit_tab` changes a tab's YAML as an unsaved draft you can save or discard, each `old_text`
  replaced by its `new_text` and found exactly once. Given the `revision` `read_tab` answered, it
  refuses text that changed since. It refuses a tab with unsaved changes made in the form.
  `send_tab` sends what the tab shows, like `run`, without writing it. `close_tab` closes only a tab
  the same agent opened, with nothing unsaved but its draft.
- `get_variables`, `read_history`, `run_flow`, `wait_run` and `read_flow_run` hide the values of
  keys that look like credentials (`token`, `secret`, `password`, …), in a flow's inputs and in
  its packets' previews. That is a guess from the name; a run still sends the real values.

## What is protected, and what is not

Every call carries the token, and a call from a web page is refused, so a site open in your browser
cannot reach the server. Any program you run as yourself can read the token from the app's
`state.json`, as it can read the workspace's files; the server is for agents you already trust with
your checkout. The log records each tool's name and how long it took, never what it was asked or
answered ([The log and debugging](diagnostics.md)).

## Seeing what an agent does

While the server is on, a chip at the right of the status bar says what agents are doing: `MCP`
when none has called lately, `MCP · 2 agents` for the agents seen in the last 10 minutes, `MCP · run` while
a call is under way, and `MCP` in red when the server stopped. Click it for the **Agents** section
of the sidebar, or for Settings → MCP when the server stopped.

The sidebar folds into **Collections**, **Flows**, **Environments** (click one to choose it; its
**Variables** action shows what it holds) and **Agents**, which lists each agent's last 20 calls
grouped by the request they were about, with calls on no request under **Workspace**. The same
call made several times in a row is one row with its count, and a refused call says `failed`;
agents and requests fold, and a click on a call opens its request. An agent is named by what its
client calls itself at `initialize`.

A robot mark on a tab, on its row in the tree and on a folded folder above it says an agent opened
or edited it; hover for which agent. While anything is marked, the robot button beside the tree's
filter shows only those rows.

## An agent's drafts

Nothing an agent writes changes your collection's files until you save it. `create_request`,
`edit_tab` and `write_request` keep the agent's text as a **draft** in the app's own profile, never
in the workspace, so it is never in `git status`. A request the agent created is a grey row in the
folder it named; a request it edited keeps its row; both carry the robot mark. Open one and the draft
shows as unsaved work.

- **Save to collection** (the row's menu, or Cmd+S on its tab) writes the file and the draft is gone.
- **Discard draft** throws it away, after asking; an edited request shows its file again.
- **Send**, from you or from the agent's `send_tab` or `run`, sends the draft as it stands, in its
  folder with the folder's auth, variables and scripts, and writes nothing.

Drafts stay until you save or discard them, through restarts. An agent can still write a file at
once with `create_request`'s `mode: "collection"` or with `import_request`; Settings → MCP →
**Write the collection when asked** turns that off, and everything stays a draft.

## Seeing what an agent did

Every request an agent's `run` sent is in the app's [History](history.md), marked with the agent's
name and the `purpose` it gave, and kept exactly as sent with what came back. The agent's name is
the one its client gives when it connects (the `--mcp` bridge passes it on), or else its HTTP
client's. Edits and refused calls show in the same timeline; Settings → MCP lists the last 20 calls
of every kind, reads included, with the request each one named and whether it was refused — a call
with the wrong token too.
