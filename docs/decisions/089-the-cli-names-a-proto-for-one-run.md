# 089: The CLI names a proto for one run, compiles the declared ones, and lints the method

Status: Accepted

## Decision

The CLI gets the proto controls the window already had, without a second way to keep one:

- `preman run --proto <file> [--import-path <dir>]…` sends with that `.proto` for one run. It
  replaces the request's schema, the embedded descriptor included, so it is refused with
  `--descriptor`. A relative `--proto` is looked up from the current directory, then under each
  `--import-path`, as `grpcurl` does; the import paths come first among the include directories,
  ahead of those derived from the declared specs. Nothing is written: keeping a proto stays the
  picker's job, which writes `schema.location` and declares it (084).
- `preman import grpcurl` keeps `-import-path`. A relative `-proto` is looked up from the workspace
  root, then under each `-import-path`; the file found is planned and declared as any `-proto` on
  disk is, and becomes `schema.location`, so lint has nothing undeclared to warn about afterwards.
  `-import-path` is reported as dropped only when one of them located nothing.
- `preman protos --check` compiles each declared spec with the include directories a run would
  use and lists its methods. A failure prints 085's `file:line:column`, its cause and details, and
  a spec not on disk names the link to repair. Any failure exits `1`; `--json` prints the same as
  data.
- `preman lint` gains `grpc-method-unknown`, an error: a `methodPath` the request's compiled
  `schema.location` does not define, with the methods it does. It is on by default rather than
  under `--strict`: each distinct proto is compiled once per lint, and a proto that does not
  compile is left to `protos --check` rather than reported twice.
- `migrate` ends its report with how to give a migrated gRPC request a proto, and its help no longer
  says "by hand". The import warning for a paste with no `-proto` already quotes the run's error
  (086) and is left as it is.

## Rationale

The review of the proto workflow (item 10) found the CLI could name a proto in only one direction:
`preman copy` printed `-proto` and `-import-path`, but nothing read them back. `import grpcurl`
dropped `-import-path`, so a paste whose `-proto` was relative to it came in undeclared;
`preman protos` never compiled anything and exited `0` with a link missing; lint never parsed a
proto, so a misspelled method waited for a run to fail.

`protos` keeps its exit code and output: changing them would change recorded cases (066), so the
compile is behind `--check`. `--proto` is a run option rather than a write because the CLI has no
review step, and 084 already has one place that decides a request's proto.

The alternatives were a `preman protos add` that writes the declaration, which duplicates the
picker's reviewed plan without its review, and making `grpc-method-unknown` opt-in. The compile is
cached per path, and a debug build still lints the fixture workspace in tens of milliseconds, so
opt-in would hide the one finding most likely to be a typo.

## Consequences

New flags and the new rule change no recorded case. Two changes do, on purpose (065), and are kept
as known differences beside the recordings in `tests/cases/known-diffs/` (066, 085):

- the help text, which names the new flags: the seven recorded help cases;
- a paste whose `-proto` is found through `-import-path` is now declared on import, so the two
  recorded `import grpcurl` cases that carry one print a declared spec and write its location.

`apps/cli/tests/app_cases.rs` lays `tests/cases/known-diffs/` over a copy of the cases, as
`tests/cases/replay.sh` does, so the in-place trycmd run agrees with the replay.

`lint` now reads every proto a gRPC request names. A workspace with many large protos pays one
compile per distinct proto, the cost `protos --check` makes visible.
