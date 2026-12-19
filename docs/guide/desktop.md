# The desktop app

The desktop app (`apps/desktop`) puts a window in front of the same engine: it opens a workspace,
edits requests and environments, and runs them. The CLI and the app read and write the same files,
so a request created in the window runs from the terminal, and a file changed by either one appears
in the other on its next read. [Install](install.md#the-desktop-app) covers getting it onto macOS,
Windows or Linux. Shortcuts below are written for macOS; on Windows and Linux `Cmd` (`⌘`) is `Ctrl`
and `Option` (`⌥`) is `Alt`.

## Workspaces

The app can create an empty workspace, named from the workspace dropdown, the File menu or the
command palette, always under `~/.local/share/preman/workspace`; `Open workspace…` remains the way
to a workspace that already exists anywhere else.

Window bounds, open tabs, and unsaved drafts live in the app's own data directory
(`~/Library/Application Support/preman` on macOS, `~/.config/preman` on Linux, `%APPDATA%\preman`
on Windows), never in the workspace, so `git status` stays clean while the app is open
([ADR 010](../decisions/010-explicit-save-and-app-state.md),
[record 074](../decisions/074-the-app-keeps-electrons-state-json.md)).

## Requests, folders and collections

A new request comes from either end of the window. The sidebar's context menu on a collection or a
folder offers **New request**, whose submenu lists **HTTP**, **gRPC**, **Kafka producer**, **Kafka
consumer** and **SQL**, and **New folder**; each puts one inside it. The `+` in the tab row, beside the
environment picker, asks the same as one form — the protocol, a name, and which collection or folder
it goes in, with **New folder** beside its **Create**. That form's destination list starts at the
workspace root, which is where a collection lives, so the first one can be made from there too. Both
lists mark each protocol with the icon its requests carry on a flow's canvas.

Both ends ask a new gRPC request for its **Method** as well: the methods of the protos the workspace
declares, or _None yet_. The request is written naming the method and its proto, so it sends as
made.

The context menu on a request itself offers **Duplicate**, which copies the file — comments, scripts
and examples included — to `Foo copy` directly below the original and opens it. Duplicate copies
what is on disk, so save an edited tab first.

A collection or a folder is a document too — **Edit collection** or **Edit folder** on its context
menu opens its `.resources/definition.yaml` as a tab, with an **Auth** tab of its own and a **YAML**
one. There is no Send: a group is not an exchange, and running one is still **Run…**. A group that
has no definition file yet opens empty, and saving writes it
([ADR 049](../decisions/049-a-group-is-a-document-you-can-open.md)).

## Tabs

Each open request, collection, folder or flow has a tab in the row above the editor. `Ctrl+Tab`
moves to the next tab and `Ctrl+Shift+Tab` to the previous one, with `Ctrl` on macOS too.

Right-click a tab, or focus it and press the menu key, for its menu:

- **New Request** (`⌘T`) asks for a new request, as the `+` in the tab row does.
- **Duplicate Tab** copies the request's file to `Foo copy`, as **Duplicate** in the sidebar does.
  It is there for request tabs only.
- **Close Tab** (`⌘W`) asks first when the tab has unsaved changes. **Force Close Tab** (`⌥⌘W`)
  closes it without asking and drops them.
- **Close Other Tabs** and **Close All Tabs** ask once for the lot when any of them has unsaved
  changes. **Force Close All Tabs** does not ask.
- **Reveal in Sidebar** opens the sidebar's **Collections** section and selects the tab's row.

## A gRPC request, end to end

1. **Create it.** **New request › gRPC** on a collection or folder, or the `+` form with gRPC chosen,
   asks for a **Name** and a **Method**. The method is optional: leave it at _None yet_ to pick one
   in the request.
2. **Point it at a server.** The URL field takes a host and port; its placeholder is
   `{{grpc_url}}`. With no scheme, TLS is decided by the target (`:443`, or a known TLS host);
   the lock beside it pins `grpcs://`, and with the lock on a host without a port dials `:443`.
3. **Give it a proto.** The chip at the start of the method bar names the request's `.proto` and
   says whether it loads — `choose a proto` on a new request. **Choose a .proto file…** on its card
   sets `schema.location` relative to the request file; a proto the workspace does not declare yet
   opens **Protos** with the declaration staged. **Manage protos** on the card opens **Protos**
   scrolled to that proto's row, unfolded; for a proto not declared yet the button is **Declare in
   Protos**. A server that serves gRPC server reflection needs no proto: **Use server reflection**
   on the card makes the request ask the server, and the chip reads `Reflection`
   ([Server reflection](protos.md#server-reflection)).
4. **Pick the method.** The picker beside the method field (placeholder `package.Service.Method`)
   lists methods grouped by proto, the protos that did not load last under **Not loaded**. Choosing
   one writes `methodPath`, and `schema.location` when it comes from another proto. A **Not loaded**
   row shows why: the error, the failing line with a caret under the column, and **Open <file> at
   L:C** (`⌘↵`), which opens it at that line in your editor, **Reveal** (`⌥↵`) and **Retry**
   (`⇧↵`) — see [Protos](protos.md#picking-a-method) and
   [Opening a failure at its line](protos.md#opening-a-failure-at-its-line).
5. **Write the message.** **Generate example** in the **Message** tab writes a message for the
   method from the schema Send would use for the tab as it stands, unsaved edits included: the
   request's proto file, else the descriptor Postman embedded in it, or the server's answer for a
   reflected request. A string field named after a variable in scope is written as `{{name}}`. A
   client or bidirectional stream's message is a JSON array, one element per message sent, in
   order. **Metadata** holds the call's headers.
6. **Send.** A request with no method stops at _Pick a method first._ with a **Pick a method**
   button. One stopped by its proto or method shows **Not sent** with a `proto` or `method` tag and
   the error in place of the response — the file, line and column for a proto that does not compile,
   with **Open <file> at L:C** to go there.
   One that ran from the embedded descriptor shows a warning strip above the response, _Ran from
   the embedded descriptor: … is not on disk_.
7. **Watch a stream.** A streaming method's response is a stream viewer: each message, `↑ sent`
   and `↓ received`, newest first. Send on a client or bidirectional stream keeps it open after the
   request's messages: the **Message** tab's **Send message** sends what its editor holds, **End
   streaming** ends your side, and the request bar's **Cancel** ends the call
   ([Streaming methods](../reference.md#streaming-methods)).
8. **Save.** `Cmd+S` writes the request file; until then the chip, the picker and Generate read the
   draft.

**Manage protos**, the files icon after the picker, opens the **Protos** pane, which declares protos
and shows each one's health: its method count or where it fails, the requests that use it, and the
directories its imports resolve from. See [Protos](protos.md) for the chip's states, the picker's
notices and the pane, and [ADR 084](../decisions/084-a-requests-proto-is-its-schema-location.md).

## A SQL request

A SQL request shows **SQL** where an HTTP request shows its method, or the database's logo when
**Settings → Appearance → SQL requests show** says so. Its bar holds the database the connection
points at in the active environment, with its logo, the connection's name with the workspace's
connections a click away, and **Run**. **Query** holds the statement and **Format**, **Settings**
the row limit, the timeout and **Allow writes**. **Rows** shows the result as a grid; a write that is allowed waits for **Commit** or
**Roll back**, and rolls back by itself after 60 seconds. See [Querying a database](sql.md).

The sidebar's **Connections** section opens each connection in a tab to edit its fields, **Test**
it and see the requests that use it ([Editing connections](sql.md#editing-connections)).

## A Kafka request

A Kafka request shows **PRODUCE** or **CONSUME** where an HTTP request shows its method, in the
sidebar, the tabs, History and a flow. Its bar holds the brokers (`{{kafkaBrokers}}`, or
`localhost:9092, localhost:9093`) and the topic; the arrow beside the topic lists the cluster's
topics with their partition counts, asked of the brokers the bar names, with the tab's unsaved
edits and the chosen environment.

A producer's **Message** tab sets the key, the partition (by key, or a number) and the value, each
written as JSON, text, hex or base64, or encoded with a protobuf message or an Avro schema from the
registry on **Settings**. **Headers**, **Auth** (SASL PLAIN or SCRAM), **Scripts** and **YAML** are
the request's other parts. Send shows the partition and offset the record was written at, its key
and time, and **Read from this offset**, which makes a consumer that reads that partition from that
offset and opens it.

A consumer's **Read** tab names the topics and partitions, where the read starts (the beginning,
the end, a time, or the time the run began), which records it keeps (a key, or text the value
contains), when it stops (a record count, a duration, an idle time; with no record limit, only on
time) and how keys and values are decoded.

Send shows records as they arrive, newest first, with the records read and kept, and a bar per
partition; a click on a partition shows only its records. Stop ends a read
that is still going. A row opens in place and shows the whole record, read back from the engine
even when the row only holds a preview. The window keeps the newest 1,000 rows; **Show older**
pages back 500 at a time
([record 124](../decisions/124-kafka-on-rskafka-without-a-consumer-group.md)).

## Environments

An environment is made from the last row of the environment picker itself — **New environment…**,
below the values and a rule — or from the command palette. It is created empty and becomes the
active one, so the next `{{token}}` you write has somewhere to be set. A name another environment
already holds is refused rather than resolved to `Foo (2)`: an environment is reached by name, by
the picker and by `-e` alike, so two files answering to one name would be one of them silently
ignored. The picker is present in every workspace, including one with no environments yet.

A `{{token}}` in a field preman sends is painted as a pill; clicking it opens a box that says where
the name resolves and lets you change it there. The value is written when you press `Enter` or leave
the field: until then the line above it says **Enter to save**, then **Saving…**, then **Saved**.

A name defined nowhere opens the box Postman shows: type a value, then **Add to** lists the chosen
environment, the request's collection and globals, the one that would win first; `Enter` adds it to
that first one. With no environment chosen, **Select** picks one inside the box and **Create one**
makes a new one. If the name is defined in another environment, **Switch environment** chooses it
from the same list, and the box reads the name again. Globals are written to
`postman/globals/workspace.globals.yaml`, which is created on the first one.

For a defined name, the label above the field, _Value in QC_, opens the layers: each one preman
writes, with what it holds for the name. Pick one to edit it there; the box says when another layer
overrides it. **Move to** takes the winning value to another layer and out of its own, so a URL
kept in one environment can move to the collection or globals for every environment. A layer that
already holds the name reads **Replace in**, and the line above the field says **Moved**.

## Auth

The **Auth** sub-tab picks a type — **No Auth**, **Bearer Token**, **Basic Auth** or **API Key** —
and then asks for exactly the credentials that type sends, so a `{{token}}` goes in a field named
Token rather than a row you had to know to add, and is a pill there like the URL's.

Its first option, **Inherit from parent**, removes the request's own `auth:` block, which is how the format spells inheritance; the pane then names the
collection or folder your token is coming from and which type it is, and that name is a button that
opens it. A type preman cannot send says so in the pane instead of at the send. Credentials the file
carries that the chosen type does not read are kept and shown below, because nothing here deletes
something you wrote without saying so.

The block also wins over a header you wrote by hand, the way Postman's does. If a request declares
`bearer` auth and also carries an `Authorization` header, the block is what goes on the wire — so
the **Headers** sub-tab says which header is being replaced and what it said, above the list, before
you send. This is the direction Postman takes; the header that used to quietly beat a correct token
is the reason it changed ([ADR 050](../decisions/050-the-auth-block-wins-over-an-authored-header.md)).

## Bodies

A raw HTTP body and a gRPC message can be re-indented from the **Beautify** glyph at the right of
their toolbar. It rewrites whitespace and nothing else, so a bare `{{token}}`, `1e3`, `1.0` and a
twenty-digit id all survive byte for byte — a body is bytes that go on the wire, and a formatter that
reserialises them sends a different request. `Cmd+Z` reverts it, and a body it cannot read says so
rather than being quietly changed. The response pane's pretty-print toggle is the same gesture on the
other half of the app; that one does reserialise, because a response has already been sent
([ADR 031](../decisions/031-an-authored-body-is-re-indented-not-reserialised.md)).

The **Body** tab's type picker offers none, raw, urlencoded, formdata, file and graphql. A
urlencoded or formdata body is edited as a grid of keys and values, written to `body.content`. A
formdata row is text with a `value` or a file with a `src`, and switching a row off keeps the rest
of it. A request that still carries Postman's older `body.urlencoded` or `body.formdata` list is
edited there instead, and `preman lint` warns about it. A file body takes a path relative to the
workspace root ([record 103](../decisions/103-a-form-body-lives-in-body-content.md)).

## Responses

The response header counts up from the moment **Send** is clicked, so the wait is visible rather
than inferred, and settles on the transport duration once the exchange finishes — the number the
Timeline tab, the console and `--report` all agree on. The Timeline shows the wall-clock wait beside
it, which is where the difference between the two goes.

`Cmd+F` opens the same find bar in every editor: a request body, a script, the YAML tab and the
response body. It counts as you type (`3/12`), steps with `Enter` and `Shift+Enter`, and has
toggles for match case, whole word and regex; an editable editor adds a replace row on `Cmd+Option+F`.
A response body too large to hold in the window is searched by the engine instead, across the whole
body and exactly as typed, so the toggles are off there and stepping loads the part of the body each
hit is in ([ADR 013](../decisions/013-response-bodies-stay-in-the-engine.md),
[ADR 014](../decisions/014-codemirror-everywhere.md)).

A `text/event-stream` response is read as it arrives. The Body tab becomes a list of events, newest
first, each with the time it landed and expandable to its full data; the header states how many have
arrived and how many bytes, and says whether the stream is still open. Nothing about it waits for the
stream to close, which is the point — a completion stream is worth watching, not worth waiting for.
**Cancel** closes the socket and keeps every event that had already arrived; a stream the server or
the network cut short instead says so above the list. `preman run` does not stream: it buffers, so
`--timeout-request` stays a hard ceiling in CI
([ADR 052](../decisions/052-a-stream-is-a-response-in-parts.md)).

The console drawer logs every call the app makes, not only what the scripts said: each request
appears where it happened, with the logs and `pm.sendRequest` calls it caused indented under it, and
expands to show what was sent and what came back.

## Flows

A Postman flow opens on a canvas from the sidebar's **Flows** section, where it is built, run and
read back. After a run, a request block's **Last run** tab shows a table of what its scripts set in
the environment, with the value before and after, and whether it was saved. See [Flows](flows.md).

## Settings

**Settings…** (`⌘,`) is in the app menu on macOS and the File menu elsewhere. It opens on
**Appearance** each time, and the arrow keys move between views in its side list:

- **Preferences**: **Appearance** (themes, density, fonts, where alerts appear, and whether SQL
  requests show **SQL** or the database's logo), **Protos**
  (where a declared proto path is found on this machine), **MCP** (the server agents call; see
  [Agents over MCP](mcp.md)) and **History** (see [History](history.md)).
- **This workspace**: **Flows**, the workspace's flow defaults, saved in `.postman/preman.yaml`
  where the CLI reads them too.
- **This app**: **Updates** (see [Install](install.md)), **Command line** (the `preman` command that
  ships with the app), **Diagnostics** (see [The log and debugging](diagnostics.md)) and
  **Resources** (the CPU and memory of the app's processes, sampled once a second while the view is open).

## Notices

A failure with no pane of its own floats as an alert in a corner of the workspace column, bottom
right by default. A refused rename, move, duplicate or delete in the sidebar shows there, and so does
a file that could not be opened or revealed. So does the engine's state: an engine that could not
open the workspace shows an alert with **Reopen**, and one that is degraded shows a warning.

An alert stays until its close button or `Escape` closes it, and at most three stack at once. Each
has a button that copies its text. A request's failure is a banner in its editor instead, and a
setting's failure is a banner in its view. To move alerts to the top right, open **Settings →
Appearance** and change **Alerts** ([record 097](../decisions/097-window-notices-float-in-a-corner.md)).

## Keyboard shortcuts

| Shortcut                | Action                                                  |
| ----------------------- | ------------------------------------------------------- |
| `⌘K`                    | Open the command palette                                |
| `⌘⇧F`                   | Search the workspace from the sidebar                   |
| `⌘F`                    | Filter the sidebar, when the focus is not in an editor  |
| `⌘B`                    | Show or hide the sidebar                                |
| `⌘,`                    | Open Settings                                           |
| `⌘Y`                    | Open History                                            |
| `⌘S`                    | Save the active tab                                     |
| `⌘↩`                    | Send the active request, or run the active flow         |
| `⌘T`                    | New request                                             |
| `⌘W`                    | Close the tab                                           |
| `⌥⌘W`                   | Close the tab without asking to save                    |
| `Ctrl+Tab`, `Ctrl+⇧Tab` | Next tab, previous tab                                  |
| `⌘⇧O`                   | Open a workspace                                        |
| `Enter`                 | Open the selected sidebar row, or fold a collection     |
| `F2`                    | Rename the selected flow or flow folder                 |
| `⌘R`, `⌘⇧R`             | Reload the window, force reload                         |
| `⌘0`, `⌘=`, `⌘-`        | Actual size, zoom in, zoom out                          |
| `⌘F`                    | In an editor: find                                      |
| `⌥⌘F`                   | In an editable editor: find and replace                 |
| `⇧⌥F`                   | In a SQL query: format it, or the selection             |
| `⌘G` or `F3`            | In an editor: next match; add `⇧` for the previous one  |
| `Delete` or `Backspace` | On the flow canvas: delete the selected blocks or wire  |
| `Escape`                | On the flow canvas: cancel a pick or a run, or deselect |
| `⌘Z`, `⌘⇧Z`             | Undo, redo                                              |
