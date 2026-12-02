# 091: `preman copy` says why an `onMessage` script is left out

Status: Accepted

## Decision

`preman copy` and the app's Copy as grpcurl list every script the command leaves out. An
`onMessage` script is now listed with its own reason,
`not run; a command prints the response and runs no script on its messages`. Every other script
keeps `not run; a script that sets a header is not in this command`.

## Rationale

The proto UX review (item 11) found `onMessage` listed with the pre-request reason. An `onMessage`
script runs on each response message; it cannot set a header, so the reason pointed the reader at
a cause that does not apply. This is preman's own text, which 065 holds byte for byte, so the
change is made here and named, as 085 and 086 did.

The alternatives were a reason per script event, which would also reword the post-response
scripts that 19 recordings pin and that the review did not raise, or leaving the text, which
plan A (086's PR) did to keep its sweep free of recorded output. The narrow change fixes the one
reason that is wrong for its event.

## Consequences

The recordings are not re-recorded (066). The new text is kept as known differences beside them:
`crates/preman-api/tests/recorded/command.known-diffs.jsonl` (the four scenarios with an
`onMessage` script) and `tests/cases/known-diffs/` (`copy-grpc`, `copy-grpc-tls`,
`copy-grpc-json`). Two of the command recordings share the name `tls override on`, one per fixture,
so a known-difference row may now carry `"fixture"` to name only the one recorded on that fixture.
`crates/preman-api/tests/copy.rs` asserts both reasons.
