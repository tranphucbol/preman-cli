# 086: A grpcurl import with no `-proto` quotes the error a send raises

Status: Superseded by 129

## Decision

When a pasted grpcurl command names no `-proto`, `preman import` and the Import pane still warn
that sending the request will fail, and the warning now quotes the error the runner raises:
`no .proto was named, so sending this will fail with "no usable schema for <method>"`. The line
after it, which says how to declare a proto, is unchanged.

## Rationale

The TypeScript predicted `no declared spec defines <method>`, which is the Protos pane's message
for a method no declared spec contains. A request with neither `schema.location` nor
`methodDescriptor` never reaches that check: the runner stops at `no usable schema for <method>`.
A warning that quotes an error the user will not see sends them looking for the wrong one. This is
preman's own text, which 065 holds byte for byte, so the change is made here and named, as 085
did for the proto failures.

The alternative was to leave the warning and fix the runner to say `no declared spec defines`.
That would trade a correct error for a wrong one in every run, to match one import warning.

## Consequences

The recordings are not re-recorded (066). The new text is kept as known differences beside them,
the way 085 keeps its own: `crates/preman-api/tests/recorded/import.known-diffs.jsonl` (the 31
grpcurl scenarios whose plan carries the warning) and
`tests/cases/known-diffs/import-from-file-grpcurl-reflection.stdout`. A Rust test beside the
recordings resolves the imported request and asserts the warning ends with the message the
runner raises, so the two cannot drift apart again.
