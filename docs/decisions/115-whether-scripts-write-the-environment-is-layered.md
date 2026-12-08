# 115: Whether scripts write the environment is layered: block, flow, workspace, on

Status: Accepted; replaces how 114 reads a block without the setting

## Decision

A Request block's "Allow scripts to update environment variables" (`scriptsModifyEnvVars`) is read
from the nearest place that sets it:

1. the block's own key in the flow file, `true` or `false`;
2. else the flow's default;
3. else the workspace's default;
4. else on, Postman's default for a new block.

- The flow's and the workspace's defaults live in `.postman/preman.yaml`, preman's own workspace
  file, which the CLI and the desktop both read:

  ```yaml
  flows:
    scriptsModifyEnvVars: false # every flow in this workspace
    files:
      postman/flows/Normal Refund.flow:
        scriptsModifyEnvVars: true # this flow
  ```

  A flow is named by its path from the workspace root, with `/`. The flow file itself holds no
  preman key.

- The app edits the flow's value in the flow's settings panel ("This flow"), with an inherit choice
  that says what it then reads ("On, Postman's default"), and the workspace's in one place only:
  Settings > Flows, a view about the open workspace ("For refund-core"), with a switch and "Use the
  default". The flow's panel shows the workspace's value as a read-only line, "Workspace default:
  On", with a link to that view. Clearing a value removes its key, and the maps it leaves empty, and
  changes nothing else in the file (record 069).
- The block's checkbox says where its value comes from when the block has none of its own: "On, from
  the flow", "Off, from the workspace", "On, Postman's default". "Inherit" removes the block's key
  from the flow file and leaves the rest byte for byte.
- A block preman adds writes no `scriptsModifyEnvVars`: it inherits. It still starts with
  `trackGlobalEnvironment: true`, as Postman's new blocks do.
- `--no-save` beats every layer for the whole run.
- A block whose scripts set something that is not written says so, in the log and on the CLI under
  its line: `not saved order_no=o-42: scripts may not update the environment (from the flow)`, or
  `...: the run was started with --no-save`. A write keeps its note, `saved order_no=o-42 →
postman/environments/QC.environment.yaml`. Both carry the values, and the value each had before,
  on the event, so a front end can show them as a table.

## Rationale

114 read a block without the key as off, because Postman writes the key on every block and a block
without it had been written by an earlier preman. The first real flow it met, a refund chain whose six
blocks preman had written, then dropped the order number `Create Order` set, and the next block sent
an expired order. The person running it had never seen the setting; Postman's own default is on, and
`preman run` writes by default. A missing key reading as off left the safe choice to a setting nobody
could see. A layer above the block lets one choice cover a flow or a workspace, and on is the answer
when no one chose.

Where the flow's default lives had a real alternative: a preman key inside the `.flow` file. Postman
writes flow files from its own model when it saves a flow in Local View and when it pulls one from
the cloud ([Native Git](https://learning.postman.com/flows/get-started/flows-native-git.md)), and
nothing documents that it keeps keys it does not know; record 104 lists that round trip as
unverified. A key Postman may drop on its next save would turn a flow's writes back on without
anyone touching it. `.postman/preman.yaml` is the file record 090 made for preman's own settings
because Postman rewrites `resources.yaml`; Postman does not read it.

New blocks inherit rather than write `true`. An explicit `true` on every new block would beat a flow
or workspace that says off, so the layers would only ever govern old blocks. Postman reads a block
without the key as its default, on, so the file round-trips the same either way.

## Consequences

- With nothing set anywhere, a flow's blocks write the environment, as Postman does and as
  `preman run` does. A flow written before 114 that never meant to write now does; `--no-save`, or
  "Off" on the flow or workspace, stops it.
- Renaming or moving a flow file outside preman orphans its entry in `preman.yaml`; the flow then
  reads the workspace's default. An older preman ignores the `flows` key.
- Settings > Flows holds only what a workspace keeps. The other run defaults (`--max-loop`,
  `--timeout-script`, `--timeout`, `--idle`, the environment) are options of a run with no
  workspace value, so they are not there until one is stored.
- A flow tab's saved document carries the view it was read with, so the page lays what it wrote to
  `preman.yaml` since then over it; another window on the same workspace sees a change when it next
  reads the flow.
- Fixture flows that set the key `false` now log a "not saved" note where they logged nothing, so
  the recorded event log of `login-profile` gained one note.
