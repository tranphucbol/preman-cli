# History

The desktop app keeps every request preman sends, yours and an agent's, from the window, over
[MCP](mcp.md) or with [`preman run`](cli.md), as it went out, with the response that came back. You
can read an old response again, compare it with today's, copy the request as a command, or send it
once more. [Decision 095](../decisions/095-the-app-keeps-a-request-history-in-sqlite.md) explains
why it is built this way.

<img src="../media/history.gif" alt="Sending Login and Profile, opening History with Cmd+Y, and sending the older Login again" width="900">

## Opening it

- the clock button at the top of the sidebar,
- **History** in the command palette,
- <kbd>Cmd</kbd>+<kbd>Y</kbd> (<kbd>Ctrl</kbd>+<kbd>Y</kbd> outside an editor on Windows and Linux).

History opens over the editor, for the workspace that is open. The list on the left is newest
first and grouped by day; each row says what was sent, its status, when, how long it took and who
sent it. Filter it by text, by who sent it (**All**, **You**, **Agents**), and by outcome.

Pick a row to see the entry:

- the URL or method path, exactly as sent, after variables and scripts,
- the environment and when, with the status, time taken and size beside the response,
- for an agent's run, the agent's name, whether it came through MCP or the CLI, and the purpose it
  gave,
- the request as sent (body, headers, metadata), above the response (body, headers, tests and
  console), in the same viewer a live response uses, with find and pretty-print.

The row's buttons copy the request as a `curl` or `grpcurl` command, open the request in the
editor, delete the entry, and **Send again**, which sends the request as it is in the workspace now.

An agent's other calls show in the list too when they changed something (`write_request`,
`import_request`, `set_variable`, `cancel_run`) or were refused. Reads are not listed there; the
last 20 calls of any kind are under **Settings → MCP → Recent activity**.

## Runs from the command line

`preman run` writes into the same file, so its requests show in History with the app's, marked
**CLI**. An open History picks them up within a second. The CLI prints nothing about it and its
exit code never depends on it.

A run counts as an agent's when the agent says so or leaves a sign in its shell:

| Variable         | Meaning                                                                    |
| :--------------- | :------------------------------------------------------------------------- |
| `PREMAN_AGENT`   | The agent's name, as History shows it. Wins over every guess below         |
| `AI_AGENT`       | Set by several agents to their own name, such as `opencode`                |
| `CLAUDECODE`, …  | Set by Claude Code, OpenCode, Cursor, Gemini CLI and Codex in their shells |
| `PREMAN_PURPOSE` | Why the agent ran it, shown with the entry like an MCP run's `purpose`     |
| `PREMAN_HISTORY` | `off` keeps the run out of the history, as for a CI job                    |

Unticking **Record history** in the app turns it off for the CLI too.

## Earlier responses of one request

Once a request has been sent, a chip beside the response tabs names the response showing, such as
`14:02:11 · 3 of 3`. Click it for the request's earlier responses and pick one to show it in place
of the latest; **Back to latest** returns. Sending again, or switching request, shows the live one
again. **Open in History** at the foot of the list opens the entry in History.

## What is kept, and where

Everything is in one SQLite file in the app's profile:

| System  | File                                                       |
| :------ | :--------------------------------------------------------- |
| macOS   | `~/Library/Application Support/preman/history.sqlite`      |
| Linux   | `$XDG_CONFIG_HOME/preman/history.sqlite` (`~/.config/...`) |
| Windows | `%APPDATA%\preman\history.sqlite`                          |

**Settings → History** names the file, with a button that shows it in the file manager.

Requests are kept exactly as they were sent, so a token in a header or a password in a body is in
the file. Only your user can read it, it never leaves the machine, and the app's log still holds no
traffic. The MCP `read_history` tool hides the values of headers that look like credentials, as
`get_variables` does.

By default the app keeps, for each workspace:

- the newest 500 entries,
- at most 10 MB of each response body; a longer one is cut and its entry says where,
- at most 256 MB in all.

The oldest entries go first when a limit is reached. All three are set in **Settings → History**,
which also lists each workspace's entries and size, with **Clear** for one workspace and **Clear
all history**. Forgetting a workspace in the app clears its history too.

A flow run is kept as the ordered log of its events (record 105): every firing, every packet a
node sent (cut at the body limit), and what each listening node received. Each such node keeps
every item that matched, and the first and last 200 that did not; a line says how many in between
were not kept. The newest 100 flow runs of a workspace are kept, inside the same 256 MB. Headers
that look like credentials are masked in what a listening node received. `preman flow runs` lists
them and `preman flow log` reads one back; see [the CLI](cli.md#flows).

Every call a [mock server](mock.md) receives, from the app or from `preman mock`, is kept in the
same file with the answer it got: the newest 1000 calls and 64 MB of them per workspace, apart from
the limits above, each body cut at 1 MB. `preman mock calls` lists them, and clearing a workspace's
history clears them too. With history off, or `PREMAN_HISTORY=off` for `preman mock`, a running
mock still holds its last 1000 calls in memory, for its pane and its journal, and nothing reaches
the file.

Untick **Record history** and nothing new is kept, from the app or the CLI; what is kept stays
until you clear it.

`PREMAN_PROFILE_DIR` points both the app and the CLI at another profile folder, as the tests do.
