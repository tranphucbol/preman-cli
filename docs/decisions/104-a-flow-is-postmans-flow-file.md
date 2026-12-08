# 104: A flow is Postman's `.flow` file

Status: Accepted; [116](116-flows-live-in-folders-of-postman-flows.md) adds folders under
`postman/flows` and finds a Module block's flow in them

## Decision

preman runs the flows a Postman workspace keeps under `postman/flows/*.flow`, in the file Postman
writes, and keeps every byte of it that preman does not change. There is no preman flow format.

- **The file.** JSON: `version`, `name`, `description`, `flow` (with `nodes`, `connections`,
  `scenarios`, `io`, `modules` and the rest), `lockbox`, `info._postman_id` and the export stamps.
  A node is an entry of `flow.nodes` keyed by an eight-character id, with `type`
  (`<namespace>/<name>@<version>`), `pos`, `config` and `ui`; a connection is an entry of
  `flow.connections` naming a source and target node and port. Ports are the compound strings
  Postman writes: `success`, `output|<inputId>`, `requestVariables|<varId>`, `inputs|<id>`,
  `outputs|<id>`, `@`.
- **The kinds preman runs.** `ev/endpoint@3` (Start, its scenarios are data rows),
  `task/http-request@2` (one request of the workspace, run by the existing runner),
  `value/reference@2`, `portal/in@1`, `ev/output@2`, `output/viewer@1` and `system/module@1`
  (another flow, by `flowId`). Each is one file in `crates/preman-flow/src/nodes/` and one line in
  `KINDS`; nothing else names a type id.
- **preman's own kinds live in the same file**, as nodes of `flow.nodes` whose type is in the
  `preman/` namespace. If Postman turns out to drop or reject nodes it does not know, the fallback
  is a `flow.modules["preman"]` entry holding them; it stays documented and unbuilt.
- **What preman does not know, it keeps.** A node of an unknown type is read, kept byte for byte
  and fails only when a run reaches it: `unsupported node type "task/foo@1" (node a1b2c3d4)`. An
  unknown key anywhere is kept the same way.
- **Writes are splices** (record 069's rule for YAML, carried to JSON): an edit replaces the bytes of
  one value at the indentation its line has; a new node or connection is added as the last entry of
  its map, indented like its siblings.
- **A module's `flowId`** is the absolute path Postman wrote. preman resolves it as written (or
  relative to the flow), then as the file of the same name under `postman/flows/`, with a warning,
  because a path from another machine never exists here.

## Rationale

A flow that only preman can open would be a second source of truth beside the workspace the team
already shares in git. Reading Postman's file means a flow built in Postman runs in preman and in CI
unchanged, and an edit made in preman is a one-line diff a reviewer can read.

What the format is was worked out from six public sample files exported by "Postman/Local Mode" and
from Postman's documentation of Flows; there is no published schema. The node configs, port strings
and scenario rows above are what those samples show. Where the samples do not say what a key means
(a port called `AI`, a module's `ports` block), preman leaves the key as written and the code says
why.

Two things were **not** verified in the Postman app: that Postman opens a file with `preman/` nodes
in `flow.nodes` and saves it back without losing them, and that it accepts a relative `flowId` in a
module node. preman's own fixtures in `tests/fixtures/http-ws/postman/flows/` were written by hand
in the sample files' shape, not exported from Postman.

Storing preman's kinds in `flow.nodes` was chosen over `flow.modules["preman"]` because a node there
is drawn, connected and run like any other: the canvas, the compiler and the scheduler need no
second path. The fallback would hide preman nodes from Postman's canvas entirely and give preman two
places to read nodes from.

## Consequences

- A flow round-trips through preman with no change but the one made, and through Postman as far as
  Postman keeps what it does not know. If Postman drops `preman/` nodes on save, a team that edits
  the same flow in both loses preman's nodes; the move to `flow.modules["preman"]` then costs a
  migration of every file written before it.
- preman follows a format it does not own. A new Postman node version (`@4`) is an unknown type
  until a kind for it is added, and a run that reaches it fails rather than guessing.
- The splice writer has to keep up with JSON's whole grammar by hand, as `preman-yaml` does for
  YAML; a full rewrite would be simpler and is ruled out.
- The format's details rest on samples. When a real Postman export disagrees, the fixtures and this
  record change with it.
