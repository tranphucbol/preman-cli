# 099: Agents drive the window's tabs, and the window shows who did

Status: Accepted; amended by 100 (drafts, `send_tab`)

## Decision

092's tools act on files; an agent could change a request but could not show it to the user. This
record adds tools that act on the window, and three places in the window that say what agents are
doing.

**Window tools.** `open_request`, `reveal`, `list_tabs`, `read_tab` and `close_tab` are read tools;
`create_request`, `edit_tab` and `select_environment` need **Edit requests**; `send_tab` needs
**Run requests**. The MCP server never touches the page itself: a tool sends one `McpUiRequest` on
the `mcp-ui` event with a request id, the page answers with `mcp_ui_answer`, and the shell waits 5 s
(`UI_TIMEOUT` in `mcp/ui.rs`) before refusing with "the window did not answer". They act only on
the workspace the window shows; another workspace is refused with its name, never switched to.

- **Locating a request.** `collection`, `folder` (a path, `a/b`) and `request` (a name, an id or a
  path) narrow one another (`locate` in `mcp/window.rs`). Two matches are refused with every
  candidate's `id (path)`; none is refused with what the folder holds.
- **A tab's handle is its request's id**, or `active` for the tab in front. No handle table to
  expire, and a tab the user opened is reachable the same way as one the agent opened.
- **Where a tab opens.** Settings → MCP → Window: in the background (the default), in front, or as
  the agent asks with `focus`. A background tab never moves the user's selection, scroll or
  keyboard focus. Bringing the window forward is a separate switch, off by default.
- **Editing.** `edit_tab` replaces exact text in a tab's YAML draft, each `old_text` occurring once,
  and leaves it unsaved; the user saves or discards it. A tab with unsaved field edits is refused
  rather than merged, and an optional `revision` from `read_tab` refuses an edit to text that
  changed since. `send_tab` saves the draft first, then runs like `run`. `close_tab` closes only a
  clean tab this agent opened.

**Who is an agent.** The client name 092 already reads: the `x-preman-client` header the `--mcp`
bridge sets; else the `clientInfo.name` the HTTP client gave at `initialize`; else its
`User-Agent`. The server stays stateless: no MCP sessions. It answers an `initialize` with an
`Mcp-Session-Id` that carries the name (`preman-agent.<name>.<nonce>`, base64url), which the
client sends back with every call; rmcp's stateless transport ignores it. A `User-Agent` is not
enough: OpenCode introduces itself with `opencode/…` and then calls with `node`.

**What the window shows.** The shell keeps the calls in flight and the newest 200 finished (`Live`
in `mcp/live.rs`, in memory) and pushes the whole list on `mcp-live` after each change; the page
reads it once with `mcp_live` and follows.

- **A chip in the status bar**, before the console toggle: absent while MCP is off, `MCP` in the
  danger tone when the server failed, `MCP · <tool>` while a call runs, `MCP · <n> agents` for the agents
  seen in the last 10 minutes, a dim `MCP` otherwise. A click shows the Agents section, or
  Settings → MCP when the server failed. Nothing opens on its own.
- **The sidebar is three folding sections:** Collections, Environments and Agents. Environments
  lists the workspace's environments; a click shows what one holds without choosing it, and only
  the check mark at the row's end, a radio to assistive tech, chooses the one requests are sent with (the tab bar's picker stays).
  At first a click chose and a hover action showed the table, which made browsing an
  environment's variables point the next Send at it. Agents lists each agent's last 20 calls grouped
  by the request they were about (an id, a path and a name of one request are one group; calls on
  no request, and environment, variable and run calls, group as Workspace); the same call made
  several times in a row is one row with its count; agents and requests fold, and a click on a
  call opens its request. The
  section folds are kept in the window layout (`Layout.sections`); the agents' and requests' folds
  last as long as the window, as the calls do.
- **Marks.** A tab an agent opened or edited carries a robot glyph saying which agent and what it
  did, as does its row in the tree, and a folded group above it. While anything is held, a toggle
  beside the tree filter shows only those rows.

## Rationale

The request/answer envelope keeps the page the only owner of tabs and drafts (record 072): the
shell cannot see unsaved text, and an agent editing the file under a dirty tab would only raise a
conflict. Five seconds is long enough for a page that is loading a request and short enough that a
hidden or closed window fails the call while the agent is still waiting on it.

Background by default because an agent works while the user does; a tab that jumps to the front
mid-keystroke takes the user's input. Locating by collection and folder lets an agent name a
request the way the tree shows it, and refusing ambiguity keeps the rule every other tool follows.

Sessions were weighed and left out. They would let a reconnecting agent keep its tabs and expire
idle ones, but every client already sends a name, and the bridge would have to carry a session
header for no gain the user sees.

## Consequences

- Two agents with the same client name are one agent in the window. The name travels with the
  client, so it survives an app restart; an agent connected before this build, or one whose
  client drops the session id, shows its `User-Agent` until it connects again.
- The live list is lost when the app quits; History (record 095) is the record that lasts.
- A call row cannot cancel the run it started: a call does not carry the run's id. `cancel_run`
  still does.
- The robot mark in a tab replaces nothing; in a tree row it sits in its own column before the git
  mark, so the column invariant of the tree holds.
- The window tools fail while the window is closed or another workspace is open; the file tools of
  092 still work then.
