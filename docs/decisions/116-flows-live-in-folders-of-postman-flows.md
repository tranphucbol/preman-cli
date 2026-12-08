# 116: Flows live in folders of postman/flows

Status: Accepted

## Decision

A flow's folder is a plain directory under `postman/flows`, nested as deep as it likes, with no file
of its own. preman finds every `*.flow` in `postman/flows` and its folders, skipping directories
whose name starts with a dot, and the catalog lists each folder as a `flow-folder` row before what it
holds: folders first, then flows, each by name.

- A flow or a folder is renamed and moved in place. A flow's rename writes its new `name` into the
  file and renames the file beside it, every other byte as it was (record 069). A new flow or folder
  whose name is taken still gets ` (2)`; a rename or a move onto a taken name is refused, naming the
  one in the way: `there is already a flow named "Pay" in postman/flows/Refunds`. A rename that only
  changes letter case goes through.
- A flow moves only between `postman/flows` and its folders, and a folder never into itself or a
  folder inside it. A request or a collection folder does not move into a folder of flows.
- Deleting a folder deletes what it holds. The page's dialog names it first.
- A change of path is followed everywhere a flow's path is written down:
  - the flow's entry under `flows.files` in `.postman/preman.yaml` (record 115);
  - its key under `cloudResources` in `.postman/resources.yaml`, which pairs it with its Postman
    cloud id;
  - the paths in `postman/flows/flow-resources.json` that name it, absolute or from the workspace
    root, each kept in the form it had;
  - the `flowId` of every Module block that reaches it, absolute or relative as written, and the
    relative `flowId`s of a moved flow's own Module blocks;
  - its recorded runs in the history;
  - the page's open tab, its folded folders, its selection and its per-flow run options.
- A Module block whose `flowId` is another machine's path finds its flow first at the same place
  under this workspace's `postman/flows`, then as the one flow of that file name in it or its
  folders, with a warning either way. Two flows of that file name are an error listing both.
- `preman flow run` and `lint` take a flow by its path, at any depth, or by its name or file name.
  A name two folders share is an error listing both; `preman flow list` shows each flow's path.
- The Flows section of the sidebar is a tree like Collections. A row renames with F2, a
  double-click or its menu; the flow's title in its header renames with a double-click or the `…`
  menu; a row moves by dragging it onto a folder or the section, or with Move to….

## Rationale

The user asked for flows in folders and for a rename. Postman's own docs say nothing about
folders of flows in Local View, so the layout came from what Postman writes: public repositories
with flows synced from it (for example `Ozzyboshi/postmantest`) keep them in plain subdirectories of
`postman/flows`, up to four deep, with no folder resource beside them. preman mirrors that, so a
folder made in either app is a folder in the other.

Postman also writes `postman/flows/flow-resources.json`, which lists each flow with its path and
the requests it uses, and keys flows by path under `cloudResources` in `.postman/resources.yaml`.
A move that left those behind would leave Postman with a flow it no longer finds, so a move rewrites
the entries that name the moved flow, as text, and leaves the rest alone. Many of those paths in
public repositories are another machine's (`C:/Users/...`); preman cannot know what they meant, so
it does not touch them.

A rename that took ` (2)` on a clash, as creating does, would give the user a name they did not
type, and a flow's `name` and file name would no longer agree. Refusing names the clash, and the
user picks again.

## Consequences

- Older preman builds list only the flows directly in `postman/flows`.
- Renaming or moving a flow that is running cancels its run: the open tab the run belonged to is
  gone under its old id.
- A flow renamed or moved outside preman (in Postman, or with `git mv`) leaves its `preman.yaml`
  entry and its history behind, as record 115 already says of renames.
- A Module block's `flowId` written on another machine is not rewritten on a move; it still finds
  its flow by file name, with a warning.
- Folders of flows are not ordered by hand: unlike collections, there is no `order` to keep, and
  Postman keeps none either.
