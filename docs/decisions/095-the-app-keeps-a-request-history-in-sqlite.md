# 095: The app keeps a history of what it sent, the user's and the agents', in one SQLite file

Status: Accepted

## Decision

The desktop app remembers every request a run sent, whoever started it, with what came back, and
shows it in a History pane. An agent's run through MCP (092) is marked as the agent's, with the
client that sent it and the reason it gave, and the agents' other calls are kept beside it.
`preman run` writes into the same history, so a request an agent ran from a terminal shows there
too.

- **Where it is recorded.** `crates/preman-history` holds the types, the file and a recorder fed
  run events. The shell feeds it the events every engine host already pushes, beside the MCP
  collector in `deliver`; `preman run` feeds it its own run's events through the runner's
  `RunPorts` sink and body store. No engine crate knows history exists (`preman-history` depends on
  the runner's event types, not the other way), and no workspace file changes. Each entry says
  which way it came: `app`, `mcp` or `cli`. An entry is written when its request ends: the request exactly as sent (after scripts and interpolation), the response head,
  the body, SSE frames (500 at most), test results and console lines (500 at most), the exit code,
  the environment and the iteration.
- **Bodies.** A body the `response-body` event carried whole is kept as it came. A longer one (the
  event carries 256 KiB) is read from whoever holds it a window at a time, right after the request
  ends: the engine, while it still holds it (013 keeps 20), or the command line's own body store; a body over the limit (10 MB by default) is kept
  cut and the entry says so. The window reads a kept body as it reads one the engine holds, through
  `history_body`, so the body viewer pages it the same way.
- **Storage.** One SQLite file, `history.sqlite`, in the profile beside `state.json`, through
  `rusqlite` with SQLite compiled in (`bundled`). Tables: `entries` (the list's columns plus one
  JSON column for the rest), `bodies` (one BLOB per entry, read with `substr`), and `activity` (the
  MCP calls), and `settings`. WAL, incremental auto-vacuum, `user_version` for migrations. On Unix
  the file is created `0600`. In each process one writer thread does every insert, and the
  window's reads share its connection; SQLite's locking and a busy timeout keep the app and a
  `preman run` from writing over each other. The shell checks the file's `data_version` once a
  second, so the command line's entries reach an open History without a reopen.
- **The command line.** `preman run` finds the profile as the app does (`PREMAN_PROFILE_DIR`, else
  the platform's app data folder), opens or creates the file and records every run, CI included,
  unless `PREMAN_HISTORY=off` or Settings → History has recording off. It prints nothing about
  history and its exit code never depends on it; `--verbose` says why a file could not be opened.
  A run counts as an agent's when `PREMAN_AGENT` names one, else `AI_AGENT`, else a variable an
  agent sets in its shell (`CLAUDECODE`, `OPENCODE`, `CURSOR_AGENT`, `GEMINI_CLI`,
  `CODEX_SANDBOX`); `PREMAN_PURPOSE` is its reason. No flag was added: the CLI's help is a recorded
  case (066).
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
  the file is. The settings live in the file, not in `state.json`, so the command line obeys
  them. Forgetting a workspace clears its history. Recording off records nothing, agent
  activity included.

## Rationale

015 listed response history for v1.1 and it was never built. The response pane shows only the last
run of each request, in memory, gone when the workspace is switched. Once 092 let agents send
requests, "what did the agent just call, with what, and what came back" became a question the
window could not answer after the fact.

Recording in the shell rather than in the engine keeps 067's rule that an engine knows nothing of
its front end, and costs nothing new: the shell already sees every push, for every workspace, to
feed the MCP collector.

The command line was first left out, since a terminal run already prints what it sent. But agents
run `preman run` from their shell as often as they call MCP, and a history that shows one and not
the other answers "what did the agent call" only half. So the recorder moved out of the shell into
a crate both front ends use, and the settings moved into the file. Recording every CLI run, CI
included, was chosen over recording only where the app is installed: it is simpler to explain, and
`PREMAN_HISTORY=off` keeps a job out. Telling an agent from a person by the variables agents set is
a guess; it names the agent when one of them is set and is overridden by `PREMAN_AGENT`, and a
miss only files a run under **You**.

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

- `crates/preman-history` is new: its types build without its `store` feature, which is what
  `preman-protocol` (and so the wasm page) takes; the app and the CLI build the store, with
  `rusqlite` (`bundled`, compiled with `musl-gcc` for the static Linux CLI as QuickJS is).
  `preman-protocol` re-exports the types in `history` and `mcp` and adds `HISTORY_EVENT` and
  `MCP_CLIENT_HEADER`. The engine crates are unchanged.
- The CLI's recorded cases and its trycmd test run with a throwaway `PREMAN_PROFILE_DIR`, so a test
  never writes the developer's profile. A CLI run's output is byte for byte what it was.
- The shell answers `history_list`, `history_entry`, `history_body`, `history_body_search`,
  `history_body_format`, `history_delete`, `history_clear`, `history_status` and
  `save_history_settings`, and emits `history-changed` with the workspace's root after each write.
- A body longer than the event's preview is read from the engine a second time, on the writer
  thread; the run's own events are not delayed.
- An agent's tool calls are kept even when the window never shows them: Settings → MCP is where
  the user sees what an agent read.
- The sample engine (`PREMAN_SAMPLE`) records nothing: its runs never pass through `deliver`.
