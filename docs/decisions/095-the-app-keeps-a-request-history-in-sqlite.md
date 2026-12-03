# 095: The app keeps a history of what it sent, the user's and the agents', in one SQLite file

Status: Accepted

## Decision

The desktop app remembers every request a run sent, whoever started it, with what came back, and
shows it in a History pane. An agent's run through MCP (092) is marked as the agent's, with the
client that sent it and the reason it gave, and the agents' other calls are kept beside it.

- **Where it is recorded.** In the shell (`apps/desktop/src/history/`), from the run events every
  engine host already pushes, beside the MCP collector in `deliver`. No engine and no crate under
  `crates/` knows history exists, and no workspace file changes. An entry is written when its
  request ends: the request exactly as sent (after scripts and interpolation), the response head,
  the body, SSE frames (500 at most), test results and console lines (500 at most), the exit code,
  the environment and the iteration.
- **Bodies.** A body the `response-body` event carried whole is kept as it came. A longer one (the
  event carries 256 KiB) is read from the engine a window at a time, right after the request ends,
  while the engine still holds it (013 keeps 20); a body over the limit (10 MB by default) is kept
  cut and the entry says so. The window reads a kept body as it reads one the engine holds, through
  `history_body`, so the body viewer pages it the same way.
- **Storage.** One SQLite file, `history.sqlite`, in the profile beside `state.json`, through
  `rusqlite` with SQLite compiled in (`bundled`). Tables: `entries` (the list's columns plus one
  JSON column for the rest), `bodies` (one BLOB per entry, read with `substr`), and `activity` (the
  MCP calls). WAL, incremental auto-vacuum, `user_version` for migrations. On Unix the file is
  created `0600`. One writer thread does every insert; the window's reads share the connection.
- **Agents.** The MCP `run` tool tells history which run is the agent's once the engine answers
  with its id, which may be before, during or after the run's events. The client's name is the
  `clientInfo.name` the stdio bridge passes on as `x-preman-client`, or else the HTTP
  `User-Agent`; `run` takes an optional `purpose`. Every tool call is kept in `activity` (tool,
  outcome, duration, client, workspace, the request it named — never the arguments' values or the
  answer); a request refused for its token is kept as `unauthorized`. The timeline shows an agent's
  runs as entries and its edits and refused calls as rows of their own; Settings → MCP shows the
  last 20 calls of every kind. Agents can read the history through `list_history` and
  `read_history`, which mask credential-looking headers as `get_variables` does.
- **Limits and control.** Per workspace: 500 entries and 256 MB, the oldest going first. Settings →
  History turns recording off (on by default), clears a workspace or everything, and says where
  the file is. Forgetting a workspace clears its history. Recording off records nothing, agent
  activity included.

## Rationale

015 listed response history for v1.1 and it was never built. The response pane shows only the last
run of each request, in memory, gone when the workspace is switched. Once 092 let agents send
requests, "what did the agent just call, with what, and what came back" became a question the
window could not answer after the fact.

Recording in the shell rather than in the engine keeps 067's rule that an engine knows nothing of
its front end, and costs nothing new: the shell already sees every push, for every workspace, to
feed the MCP collector. The CLI is out of scope; a terminal run already prints what it sent.

SQLite was chosen over an append-only `index.jsonl` with a file per body (the first plan). The
pane filters by text, source, outcome and request, and trims to a count and a size; with files
that is a full read and a rewrite of the index each time, and a crash between writing a body and
the index leaves orphans. One file with a transaction per entry does not, and a body BLOB read by
`substr` keeps the viewer's memory constant. The cost is a C library compiled into the app
(`libsqlite3-sys`, about 1 MB in the binary and a C compiler at build time, which every desktop
target already needs for `ring`), and a file only SQLite reads. The history lives in the app's
profile and is not shared across machines; there is nothing to merge.

Keeping requests exactly as sent means the file holds credentials: an `Authorization` header, a
token in a URL. Masking at write time was refused, because a history that cannot be sent again or
compared byte for byte is not worth keeping, and a heuristic mask would miss most secrets anyway.
The file is the user's own, readable by them alone, under their profile, and the Settings tab says
so beside the switch that turns it off.

This does not amend 035: the log still holds no traffic. History is a separate file with its own
retention and its own switch, made to be read by the user, not shipped with a bug report.

## Consequences

- `apps/desktop` gains `rusqlite` (`bundled`). `preman-protocol` gains `history.rs` (settings,
  query, rows, entries, status) and `mcp.rs` gains `McpActivity` and `MCP_CLIENT_HEADER`. The
  engine crates are unchanged.
- The shell answers `history_list`, `history_entry`, `history_body`, `history_body_search`,
  `history_body_format`, `history_delete`, `history_clear`, `history_status` and
  `save_history_settings`, and emits `history-changed` with the workspace's root after each write.
- A body longer than the event's preview is read from the engine a second time, on the writer
  thread; the run's own events are not delayed.
- An agent's tool calls are kept even when the window never shows them: Settings → MCP is where
  the user sees what an agent read.
- The sample engine (`PREMAN_SAMPLE`) records nothing: its runs never pass through `deliver`.
