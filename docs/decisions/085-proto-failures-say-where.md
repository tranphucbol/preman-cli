# 085: A `.proto` that does not load says where, and `run` says how to fix a missing one

Status: Accepted

## Decision

`failed to load <proto>: <cause>` keeps its shape. The cause, which is protox's text (065), now
leads with the place protox points at, as protobufjs's `(file, line N)` did in the TypeScript:
`line N, column M:` when protox stopped in `<proto>` itself, which the message has just named,
and `<file>:N:M:` when it stopped in an import, the file being the path it was read from so a
terminal or an editor can open it.

preman's own words change in three places, on purpose:

- `include dirs tried:` and the list under it follow a failure only when a file or an import was
  not found. Under a parse or check error they are gone: they answer a question nobody asked and
  push the line and column out of sight. The protos preman ships are listed as
  `(bundled google protos)`, never as the build or install path they happen to have.
- After that list, when an import was not found and a `.proto` under one of the roots looked at
  has the same file name or is at most two edits away, a last line says
  `did you mean "<that file>"?`, named the way the import would name it. A file that is the
  import itself reached from another root is not suggested: there the import is right and the
  include dir is what is missing.
- `no usable schema for <method>`, when `schema.location` names a file that is not on disk, adds
  after its two lines what a relative location is read from (`schema.location "<as written>" is
relative to the request's folder <dir>`) and `preman lint`'s hint for the same broken link
  (`correct the path, or run \`preman protos\` to see which links are missing`). A file that is on
disk but was not used (`--descriptor`) gets neither, so that case reads as before.

The place and the suggestion also travel as data: `PremanError` carries an optional
`location` (file, 1-based line and column) and `suggestion`, and the run's `response-failure`
event carries them as optional `location` and `suggestion` fields, absent when unknown, so the
protocol's JSON for every other failure stays byte for byte.

## Rationale

A `.proto` that does not parse was the one failure where the TypeScript told the user the line and
the port did not, and where the details preman added sent them to the include dirs instead. A
misspelled import got a list of roots and no clue that the file sat next door. And `run` called a
missing `schema.location` an unusable schema while `lint` already knew the fix. Each of these is a
change to preman's own text, which 065 holds byte for byte, so it is made here and named.

The alternative was to change only the CLI's rendering. It would have kept the engine's words, but
the window shows the engine's words too, and two front ends wording one failure differently is the
drift 065 exists to prevent.

## Consequences

The recordings are not re-recorded (066). Each changed outcome is a known difference beside them
that passes only with the new text: `crates/preman-grpc/tests/errors-known-diffs.jsonl` (two rows),
`crates/preman-api/tests/recorded/command.known-diffs.jsonl` (one scenario), and
`tests/cases/known-diffs/` for the CLI cases, which `tests/cases/replay.sh` lays over a copy of the
cases under `target/` before it replays them (one case). The existing known difference in
`crates/preman-grpc/known-diffs.jsonl`, whose warning quotes protox, now quotes it with its place.

Finding a suggestion walks the import roots, at most eight directories deep and five thousand
files per root, and only after an import was not found. The page does not draw the location yet;
the data is there for it.

Note, 2026-12-03: the page draws it now, and 093 opens the file at it in the user's editor.
