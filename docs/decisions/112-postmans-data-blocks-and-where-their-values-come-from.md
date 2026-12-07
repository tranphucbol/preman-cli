# 112: Postman's data blocks, and where their values come from

Status: Accepted

## Decision

preman runs the fourteen blocks of Postman's Data group, in Postman's palette order, each one file
under `crates/preman-flow/src/nodes/`.

- **`value/reference@2` is Select, not a constant.** Postman's own files use the id for a block with
  an `in` input, an `out` output and its path in `config.value`; preman's earlier Value block had
  taken the id for a constant. Select now owns it, and a constant is a String, Number, Bool, Null,
  List or Record. String (`TYPE_STRING`), Number (`TYPE_NUMBER`) and Get Configuration
  (`portal/config@1`) are written under Postman's ids, read from the public samples; the other ten
  are `preman/<name>@1` for now and are in record 107's one list of ids still owed.
- **A Get Variable is wired to its Create Variable by the engine.** Get names the Create by node id
  in a field (`FieldKind::NodeRef`); compiling adds a hidden wire from Create to Get. The scheduler
  then gives a variable everything a wire has: Get never runs before Create, is skipped with it,
  pairs by pass inside a loop, and outside a loop is read once and reused on every pass (record
  109's held input).
- **Dates are milliseconds since 1970, read as UTC.** Now, Date and Date & Time send numbers, as
  Postman's documentation says, not ISO text. A date or a time in the file is UTC.
- **A configuration is the flow's, its `{{variables}}` the run's.** Definitions stay under
  `flow.config.definitions` and values in the file's `lockbox`, where Postman writes them. A value's
  `{{name}}` is filled from `--var`, then the environment the run chose. Get Configuration and an
  inline `@global/<id>` variable read the same value. The page edits configurations with a new
  `FlowEditOp::SetConfiguration`.
- **Template is Mustache without HTML escaping**: names, dotted paths, sections and inverted
  sections, in a parser of its own. JSON mode parses what it wrote.

## Rationale

A Value constant under `value/reference@2` would have opened every Postman file with a Select in it
as a constant holding a path string, which is wrong data with no error. The flows branch has not
been released, so the only files with the old Value are preman's own tests, and those moved to the
blocks Postman has for constants.

A run-wide variable table was the other way to build variables: Create writes, Get reads. It loses
the order (a Get may run before its Create), it has no answer for a loop (which pass's value?), and
it would need a second rule for skips. A hidden wire reuses all three answers the scheduler already
gives, at the cost of a Get having an input the canvas does not draw.

ISO text was asked for the date blocks; Postman's documentation sends milliseconds, and FQL's date
functions take milliseconds, so a flow written in Postman means the same in preman only with
numbers. The card shows the date as text, marked UTC.

A configuration's `{{variable}}` could have been read from the flow's own variables only. Postman
fills it from the environment and the vault; preman has environments and `--var`, so it uses the two
in the order a request does.

## Consequences

- A flow with a constant Value block written by an earlier preman build now reads it as Select with
  no `in` wired, which does not compile. No release ever wrote one.
- Get Variable's hidden wire is not a port: `flow inspect` and the canvas show no handle for it, and
  a run's log shows Get firing after Create with no wire between them.
- A secret configuration's value is in the flow file and in the run's packets, as it is in Postman's
  lockbox; preman does not mask it.
- Mustache partials, lambdas and delimiter changes are not supported.
