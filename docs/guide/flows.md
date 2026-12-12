# Flows

A flow is a Postman Flows file, `postman/flows/<name>.flow`, checked in beside the collections. Its
blocks send requests from those collections, wired so one response feeds the next, and preman runs
it locally from the desktop app's **Flows** section or from `preman flow run`.

<img src="../media/flow.gif" alt="Running a flow on the canvas, reading the Login block's output and the run log" width="900">

preman reads the file Postman writes and keeps the bytes it does not change, so a flow edited here
still opens in Postman. A block kind preman does not run is kept as it is and fails only when a run
reaches it. Every option and block is in [the reference](../reference.md#flows).

## The Flows section

The sidebar's **Flows** section lists every flow under `postman/flows`, in the folders it sits in.
Click a flow to open it on a canvas in its own tab.

### Create a flow

1. Click **New flow** in the section header, or right-click a folder and choose **New flow**.
2. Type a name and click **Create**.

The new flow opens on an empty canvas. **New folder** in the header, or on a folder's menu, makes a
folder under `postman/flows`. A name that is already taken gets ` (2)` added.

### Rename, duplicate or move a flow

- To rename a flow or a folder, select it and press `F2`, double-click it, or choose **Rename** from
  its menu. The flow's title in the canvas header renames it too, with a double-click or its `…`
  menu.
- To copy a flow, right-click it and choose **Duplicate**.
- To move a flow or a folder, drag it onto a folder, or onto the section to move it to the top. Or
  right-click it and choose **Move to…**.

A rename or move onto a name a flow already uses is refused, and the message names it:
`there is already a flow named "Pay" in postman/flows/Refunds`. The move carries the flow's entry in
`.postman/preman.yaml`, its kept runs and its open tab with it. Deleting a folder deletes the flows
inside it, and the dialog says so first.

## The canvas

A flow's blocks are Postman's. A request block names its collection and request, the variables it
takes, and where each one comes from. The toolbar holds **Undo**, **Redo**, **Fit to view**,
**Auto layout**, **Run**, **Run options**, **Run history** and **+ Block**.

### Build a flow

1. Click **+ Block** and choose a block.
2. Drag the block where you want it.
3. Drag from one block's output to another block's input to wire them.
4. Select a block to edit its settings in the inspector's **Config** tab.

Each edit is written to the `.flow` file at once. `⌘Z` undoes it and `⌘⇧Z` redoes it. Press
`Delete` or `Backspace` to remove the selected blocks or the selected wire, and the arrow keys to
nudge the selected blocks along the grid.

### Feed a request its variables

A request block takes one input for each `{{variable}}` its request uses: in the URL, params, path
variables, enabled headers, the body, auth, and a gRPC message or metadata. Dynamic variables like
`{{$guid}}` and variables only a script sets are left out. An input left unwired keeps the value
from `--var` or the environment; a wired one sends whatever packet arrives.

### Run a flow

1. Open **Run options** beside **Run** to pick a scenario, an environment and a timeout in seconds.
2. Click **Run** or press `⌘↩`.

Each card turns to its status as it fires. While the run is going, **Run** becomes **Cancel**, and
`Escape` on the canvas cancels it too. Select a card and open **Last run** to read the packets it
took and gave.

### Branch and loop

If and Condition pick a path with a TypeScript or FQL expression, Evaluate computes a value,
Validate checks one against a JSON Schema, Delay waits and OR joins two branches. For and Repeat run
the blocks after them once per item, and Collect gathers the answers back into a list in order. A
branch not taken is skipped, so a run ends when its work is done. A wire may lead back to poll a
request until its answer changes, bounded by `--max-loop`.

<img src="../media/polling.gif" alt="A flow polling an order's status: the request runs four times, its pass picker steps back through the answers, and the timeline shows each wait" width="900">

Postman's Data blocks are there too. String, Number, Bool, Null, dates, List and Record hold values
edited on the card, Select picks a path out of a packet, and Template writes text from variables.
Create and Get Variable carry a value across the canvas, and Get Configuration reads the flow's
settings with `{{variables}}` from the environment. Each block is listed under
[logic and loop blocks](../reference.md#logic-and-loop-blocks) and
[data blocks](../reference.md#data-blocks).

## Environments

A flow runs against the environment picked in **Run options**, or `-e <name>` on the command line.
Get Configuration and every request block read their `{{variables}}` from it.

### Choose whether scripts update the environment

A request block's "Allow scripts to update environment variables" decides whether what its scripts
set is written to the environment file, as `preman run` does. A block without its own setting asks
the next layer:

1. the flow's default, set in the flow settings view of the right sidebar under **Scripts may update
   the environment**;
2. the workspace's default, set in **Settings → Flows**;
3. on, as Postman does.

The block's checkbox says where its answer came from, for example "Off, from the workspace", and
**Inherit** removes the block's own setting. The flow settings view links to the workspace default
with **Change in Settings**. Both defaults are saved in `.postman/preman.yaml`, which the CLI reads
too, and `--no-save` turns writing off for one run whatever they say.

After a run, the block's **Last run** tab shows a table of what its scripts set, with the value
before and after, headed by whether it was saved or refused. Click a value to copy it.

## Runs

Every run, from the app, the CLI or an agent, is kept as an event log in the history file, the
newest 100 flow runs per workspace. `PREMAN_HISTORY=off` turns that off. See [History](history.md).

### Read a run again

1. Click **Run history** in the toolbar to open the run drawer under the canvas.
2. Choose **Log** or **Timeline**.
3. Scrub the timeline to replay the canvas at that moment.

To see where a packet came from, select its block, open **Last run**, and click **Show the path**
under **Where this came from**. The path back to the start lights up on the canvas.

### Read a run from the terminal

`preman flow runs` lists the kept runs, newest first, and `preman flow log` prints one again:

```sh
preman flow log last                 # the newest run
preman flow log last --node Login    # only the Login block's lines
preman flow log <run-id> --follow    # keep reading a run that is still going, like tail -f
```

`--node` takes a block's title or id. Running flows from a script or CI is in
[Running from the terminal](cli.md#flows).
