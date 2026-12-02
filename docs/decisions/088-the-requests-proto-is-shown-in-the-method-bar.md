# 088: A request's proto is shown in the method bar, and the engine describes it

Status: Accepted

## Decision

A gRPC request wears its `.proto` as a chip at the start of the method bar: the file's name and a
dot for how it stands (`ok`, `warn` when only the embedded descriptor stands behind it, `danger`
when it is missing or does not load), `descriptor only` when there is no `schema.location`, and a
glyph with `choose a proto` when there is neither. Its popover names the file relative to the
workspace, says why it does not load with the place 085's structured failure points at, counts its
methods, and holds the two actions on it: choose a different file, and show it in the Protos pane.

The page learns all of that from one read-only engine call, `describe-schema`, which takes the
request's node id, its draft when the tab has one, and optionally a file just picked. It answers with
the health, the `schema.location` as written or as it is to be written for the picked file, the
resolved file, its workspace-relative label, whether `.postman/resources.yaml` declares it, whether a
descriptor backs it up, the methods of the schema Send would use, and the failure. It reads through
the workspace's `ProtoCache`, so a file is parsed once per mtime whether the chip, the picker or
Generate asked.

Choosing a file goes through a native single-file dialog (`proto-file`) and writes only
`schema.location` to the draft, worked out by the engine as 084's picker works it out; Save then
splices it in place (069). An undeclared file opens the Protos pane with the declaration staged, as
084's picker does; a declared file that does not define the request's method opens the method
picker.

Two smaller things came with it. The create form takes an optional Method for a gRPC request, and
the request is written with that method and its `schema.location` before it opens. And Send on a
gRPC request with no `methodPath` does not send: the bar says "Pick a method first." with a button
that opens the picker, where it used to report `cannot parse methodPath ""`.

## Rationale

The review of the proto workflow found the request's proto invisible: the file Send reads was a
text field in Settings, and the only sign that it was wrong was a failed Send. 084 made
`schema.location` the one schema both Send and Generate use, which made it worth showing where
the method is chosen.

The alternative was to have the page work the state out from what it already has: the
`schema.location` text, the list-methods answer and its warnings. It cannot. It does not know
whether a relative path exists, how a shared link resolves it, or where a parse error points, and a
second reader of those rules would drift from Send's. One more engine call keeps the page holding
only answers.

The chip sits beside the method field rather than inside it as a lead: a lead owns a segment of the
field's value, and the chip owns a different value. "Pick a method first" is a check in the page
before Send rather than a new engine error, because nothing is wrong to report: a request made
without a method is a request whose next step is choosing one, and the CLI still says what it said.

## Consequences

- A gRPC tab asks the engine one more question when it opens and whenever `schema.location` or the
  presence of a `methodDescriptor` changes in the draft; the parse is cached by mtime, so the cost
  is a stat. The popover asks again when it opens, so a file edited outside the app shows its new
  state there.
- The protocol grows `describe-schema`, `SchemaDescription`, `SchemaHealth`, `SchemaFailure` and the
  `proto-file` dialog. The sample engine answers it with the fixture's `echo.proto`.
- `ProtoCache` keeps protox's structured failure beside its warning text, which is unchanged, so
  the warnings, the recordings and 085's text are untouched.
- Only the create form gained the Method field. The sidebar's "New gRPC request" asks for a name
  alone, as it did; that request says "Pick a method first" on Send.

Note, 2026-12-03: #41 changed the last point. The sidebar's "New gRPC request" now asks for a
name and the same optional Method as the create form. It also renamed the popover's show action
to "Manage protos", which opens the Protos pane scrolled to that proto's row.
