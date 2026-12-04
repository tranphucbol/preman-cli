# 100: An agent's requests are drafts until the user saves them

Status: Accepted; amends 099 (`send_tab` no longer saves, `edit_tab` keeps a draft)

## Decision

What an agent writes over MCP does not reach the collection's files until the user saves it. The
app keeps it as a **draft** in its own profile, and the window shows it where it will go.

- **Where drafts live.** `<profile>/scratch/<hash of the workspace root>/`: an `index.json` and one
  `.request.yaml` per draft (`apps/desktop/src/scratch.rs`). Nothing is written inside the
  workspace, so a draft is never in `git status` and never committed by accident. A draft is kept
  until the user saves it or throws it away; it outlives the window and the app.
- **Two kinds of draft.** A _new_ request (`create_request`) carries the catalog row it will have,
  under the collection or folder named, with the id of the file it will be saved as. An _edit_
  (`edit_tab`, `write_request`) carries only the text that stands in for an existing request's
  file. `ScratchItem` in `preman-protocol/src/scratch.rs` is both; `merge` lays new rows into the
  catalog after the last row of their group.
- **Every tool sees the drafts.** The MCP server merges them into the catalog it locates from, and
  reads a draft where it would read the file, so `list_requests`, `read_request`, `open_request`
  and `run` find a draft exactly where the user will.
- **Sending a draft writes nothing.** `RunArgs` and `Intent::Send` take an optional draft; the
  runner sends that document in place of the file's (`RunSelectionArgs.draft`), in the folder it
  belongs to, so the folder's auth, variables and scripts apply. A draft no file holds yet runs from
  the folder it names (`entry_at` in `preman-workspace`). `send_tab`, `run` and the window's own
  Send on a drafted tab all go this way; the window's Send on any other dirty tab still saves first.
- **The window.** A new draft is a row in its folder, its name in dim italic, with the agent's robot mark; an edited
  request keeps its row and gains the mark. Opening either shows the draft over the file as unsaved
  work. The row's menu has **Save to collection**, which writes the file through the engine like any
  save (creating it first for a new one) and drops the draft, and **Discard draft**, which asks first and
  drops it and shows the file again. Saving the tab with Cmd+S does the same as Save to collection.
  A tab the user typed into is never overwritten by a later draft; the conflict banner asks which to
  keep.
- **Writing the collection on purpose.** `create_request` takes `mode: "collection"` to write the
  file at once, and `import_request` always does; Settings → MCP → **Write the collection when
  asked** (on by default) turns both off, and everything an agent makes then stays a draft.

## Rationale

099 let agents edit the window's tabs but `send_tab` saved before running, because the engine ran
files; `create_request` and `write_request` wrote files straight away. An agent trying things out
therefore rewrote the user's collection, request by request, in a git working tree the user
commits. The user asked for the opposite default: an agent may try anything, and only the user
decides what becomes part of the collection.

Keeping drafts in the window's memory alone was the cheaper option and was rejected: `write_request`
has no window to keep it in, and a draft would be gone on restart while the agent still referred to
it. Keeping drafts inside the workspace (a `.preman/drafts` folder) was rejected too: every
workspace would need an ignore rule, and a draft would still show in a user's `git status`.

Sending a draft needed the runner to take a document in place of a file. The alternative, writing
a temporary file next to the real one, would have shown up in the file watcher, the catalog and git
for the length of the run.

## Consequences

- A draft is per machine and per profile: it does not travel with the repository, and another
  checkout of the same collection does not see it. That is the point, and also its cost.
- The draft folder is keyed by the workspace's root path; moving the workspace leaves its drafts
  behind under the old key.
- A new draft's id is the file it will be saved as, computed when it is drafted. If someone writes a
  file with that name before it is saved, the catalog's row wins and the draft becomes an edit of
  that file.
- A draft has no `order` until it is saved; it sits after its group's last row, and saving places
  it where the engine places any new request.
- Drag and drop, rename, duplicate, reveal and delete are not offered on a new draft's row, since
  they all act on a file.
