# 104: A flow run is an event log in the history file

Status: Accepted

## Decision

A flow run is recorded as the ordered list of the `FlowEnvelope`s it emitted, in the same
`history.sqlite` that keeps requests (095). Everything the drawer, `preman flow log` and the MCP
tool `read_flow_run` show of a past run is read back from that list; there is no second summary
format to keep in step with the live one.

- **Tables.** Migration 2 (`user_version` 1 → 2) adds three tables and two columns:
  - `flow_runs`: one row per run, written when `run-start` arrives and finished at `run-end`:
    `id`, `key`, `root`, `run_id`, `file` (the flow's node id), `name`, `started`, `duration_ms`,
    `outcome` (the stop reason's tag), `exit_code`, `stop` (the stop sentence), `stop_reason`
    (JSON), `scenario`, `environment`, `via`, `agent_client`, `agent_tool`, `agent_purpose`,
    `graph_hash`, `bytes`. A row without an exit code is a run still going.
  - `flow_events`: `run`, `seq`, `t_ms`, `node`, `firing`, `type` and the whole envelope as JSON.
  - `flow_packets`: `run`, `packet`, `bytes`, `cut`, `data`; the data of each packet a node
    emitted, read whole from the body store when the event carried only a preview, cut at the body
    limit and marked.
  - `entries` gains `flow_run` and `flow_node`, so a request a flow sent is an ordinary history
    entry that names its run and node.
- **What is kept of a run.** Every event, except a source's misses: per source node, every item
  `matched` or `buffered` is kept, the first 200 and the last 200 `missed` or `ignored` are kept,
  and one synthesized `dropped` event, at the first dropped item's place, counts the rest. A
  credential header in a received item (the names `read_history` masks) is stored masked.
- **How many.** The newest 100 flow runs per workspace; past that, and inside the workspace's
  256 MB cap that request entries share, the oldest run goes first, never the newest.
- **Who writes.** The desktop shell feeds the recorder the `flow-event` pushes it already relays
  to the window (`via=app`, or `mcp` when an agent's claim came first), and `preman flow run`
  feeds it its own events (`via=cli`). `PREMAN_HISTORY=off` and the history setting turn it off
  exactly as for requests: the live run still reaches the window, nothing is written.

## Rationale

A flow is long-lived and concurrent: a node may wait minutes for a callback while others fire. A
summary written at the end would lose a run that never ends and would be a second shape to build
the drawer from. The envelopes are already what the window draws live, so writing them as they
arrive makes a replay the same code path as a live run, makes `flow log --follow` a poll on
`seq`, and lets the user inspect a run while it is still going.

A separate file per run (NDJSON beside the profile) was the alternative. It needs its own
retention, its own masking and its own reader in the app and in MCP; one SQLite file already has
all three, with the write thread and the cap of 095.

## Consequences

- The history schema grows three tables and a migration; a version-1 file is upgraded in place, in
  one transaction, keeping its entries. An older preman opening a version-2 file sees the new
  tables and ignores them.
- A run's size is bounded by the kept-items rule, not by how long it ran: a webhook source that
  saw 50 000 unmatched callbacks keeps 400 of them and a count. The middle of such a stream is not
  recoverable from history; `--log <file.ndjson>` is the way to keep all of it.
- Events are written in batches by the one writer thread; a crash loses at most the batch in
  flight, and a run whose end was never written stays listed without an exit code.
- Attribution to an agent is made when the run starts (a pending MCP claim) or afterwards (095's
  `attribute`), for the run row and its request entries alike. Who cancelled a run is fixed when
  it starts: the desktop records every cancel as the user's.
