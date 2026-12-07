# 108: A branch not taken sends a skip

Status: Accepted

## Decision

When a block that chooses (a router: If, Condition, Validate, a request) finishes without sending on
one of its wired outputs, the scheduler sends a skip token down that output in place of a packet.
A skip travels like a packet and never carries a value.

- **A block that needs all its inputs is skipped** as soon as any connected input brings a skip for
  its pass, whether or not that input is required: a request's `@` trigger is optional and must
  still gate the branch it sits on. A skipped block does not fire, does not count as a firing, and
  passes a skip on every wired output, keeping the first cause.
- **A block that needs any input** (OR, `fire: any`) fires on the first packet of a pass; a later
  packet in the same pass is dropped with a note, and a pass of skips alone is skipped.
- **A request's Failure output is a branch.** A request that succeeds with Failure wired skips what
  hangs off Failure, so the run completes instead of stopping stuck on a block that would never
  fire.
- **Stuck means a real wait.** The stop reason names a block that still holds a packet and lacks
  another, never a block that holds only skips, and an Output that was skipped is not one that
  never fired.
- **On the wire**, `FlowEvent::Skipped { node, frame, because }` records each skip, `because`
  naming the block and port not taken. The `frame` fields on `firing-start`, `emit` and `skipped`
  are left out when empty, so a flow without loops writes the log it wrote before.
- **A skip does not travel around a cycle.** Skips are not sent along wires inside a strongly
  connected component; one that leaves the component is.

## Rationale

Without skips the only way to see that a branch was not taken is the absence of a packet, which a
scheduler can only learn at the very end, by finding that nothing else will happen. Every flow with
an If ended either stuck or idle, and the stop reason had to guess which waits were real. Workflow
engines call the answer dead-path elimination: the branch not taken is told so, and the run ends
when the work is done.

Gating on any connected input, not only required ones, was chosen over the plan's "required
inputs" because a request's `@` is never required and is exactly the wire a branch feeds. Keeping
skips off cyclic wires was chosen after a polling cycle skipped itself forever: the back edge of a
loop is the one wire whose skip means nothing.

## Consequences

- A flow that wired a request's Failure output used to stop `Stuck` (exit `1`) when the request
  succeeded; it now completes (exit `0`) with that path skipped. This is a change in behaviour for
  existing files, taken on purpose; `tests/run.rs` changed the one test that asserted the old stop.
- A skipped card reads `skipped` and says which branch was not taken, from the skip's cause.
- The phase-1 recording (`crates/preman-flow/tests/recordings/`) holds the four fixture flows'
  event logs from before skips, and they still match byte for byte after normalising timings.
- A block that would have liked to run on a not-taken branch (a cleanup step, say) cannot; it has
  to hang off a branch that is taken, or off OR.
