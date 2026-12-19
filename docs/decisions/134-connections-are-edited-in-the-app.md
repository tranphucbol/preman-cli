# 134: Connections are edited in the app, one value at a time

Status: Proposed

## Decision

The desktop app creates, edits, renames, duplicates, deletes and tests the connections of
`.postman/connections.yaml`, which record 131 left to a text editor. Plan 040 has the phases.

- **The file stays the source.** Every write splices the one value that changed and keeps the rest
  of the file byte for byte (record 069): a new connection is appended under the others, an edited
  url keeps its quoting style, a rename changes only the key, a delete takes the connection's lines
  and nothing else.
- **The url and the fields are one value.** The tab shows Host, Port, User, Password, Database, TLS
  and, for Postgres, Schema, split from the url by `preman-sql-url`, a pure crate the page and the
  engine share. Editing a field rewrites the url, editing the url rewrites the fields, and a url
  the fields cannot hold (a `{{whole url}}`) is kept as written. `{{tokens}}` are never split.
- **A test runs the driver a run uses and nothing else.** It connects once, reads the server's
  version (and on MySQL and Postgres the TLS version the session negotiated), closes, and answers
  the server, the masked url and the TLS facts, or the server's own message and code.
- **A literal password is warned about, not refused.** The tab says it goes into git and offers to
  move it into a personal environment as `{{<name>Pw}}`. Only a personal environment takes it:
  record 061 keeps a shared one in the checkout, where the password would land in git again.
- **Used by counts in the active environment.** A request that names the connection as written
  counts everywhere; one that names it through a variable counts where the variable resolves to it.

## Rationale

Record 131 made connections a file of names and urls and left editing it to the user: one
mistyped `ssl-mode`, one password pasted into a url, and the first sign was a failed run. A form
over the url catches both early, and a test that only connects separates "cannot reach the server"
from "the query is wrong".

Keeping the url as the stored value, not the fields, means a file written by hand or by an older
preman reads the same, a url pasted from a cloud console is one paste, and nothing new goes into
the file. The cost is the codec: a hand-written splitter that keeps `{{tokens}}` whole and composes
a url back byte for byte when nothing changed, tested in its own crate.

Writing one value at a time costs a YAML splice per edit instead of rewriting the file from the
form, which is what keeps comments, ordering and quoting a user wrote.

Refusing to move a password into a shared environment costs a disabled button until a personal
environment is selected; the alternative, a personal layer over a shared environment, was rejected
by record 061.

## Consequences

- `.postman/connections.yaml` becomes a file the app writes, so the watcher's own-write rules and
  the YAML splice apply to it like to a request file.
- The page depends on `preman-sql-url` through `preman-protocol`, so the codec stays free of
  dependencies that do not build for wasm.
- A rename does not rewrite requests that name the old connection. Used by shows them first, and
  the delete dialog names them.
- The test never runs a statement other than the version probe, so it proves the credentials and
  the network, not that the user may read a given table.
