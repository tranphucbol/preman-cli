# 067: The engine never depends on a front end

Status: Accepted; supersedes 002 with 068

Condenses ADR-030, ADR-071 and ADR-072 of the migration
([docs/migration/DECISIONS.md](../migration/DECISIONS.md)).

## Decision

Nothing under `crates/` depends on `preman-protocol` or on anything under `apps/`.
`crates/preman-golden/tests/layering.rs` fails the build when one does. The engine does not know
whether a terminal or a window is in front of it: prompts, colours, dialogs and progress are
arguments (`SelectionPort`, `RunEventSink`, `RunPorts`).

The run event types belong to the engine, in `preman_runner::wire`. `preman-protocol`, the front
ends' contract, re-exports them, so `protocol::run::X` paths keep working; the runner's engine code
sits behind its default `engine` feature and `preman-protocol` depends on it with
`default-features = false`, so the wasm page gets the types without the engine.

The page never calls the engine in process. It compiles to wasm and reaches the engine only through
the shell's Tauri commands: `intent` for actions (run, save, rename, move, import…), which may answer
with the result or an `EngineError`, `engine` for lookups (read a request, list methods, a message
skeleton, a body window), and `engine-push` events for what a run streams back. Intents are queued
in the page (`apps/web/src/bridge.rs`) so they keep their order; lookups run concurrently.

## Rationale

002's one rule — if the renderer can `import { runRequest }`, the app becomes Postman — still holds,
and in Rust it is enforced twice: the page is a separate wasm build that cannot link the engine, and
the layering test stops the engine from reaching back. The run events were once a desktop type the
runner imported, which made a protocol change rebuild the runner and put a front end under the
engine; moving them is what lets the fence be a test rather than a habit.

A separate `preman-events` crate was considered for the run events and not made: the feature split
works, and moving the module later changes no caller.

## Consequences

The fence costs only the test. The `engine` feature has to stay honest: a protocol build without
`default-features = false` would pull the engine into the page. A new action the page needs is a new
`Intent` or `EngineRequest` variant in `preman-protocol`, not a function call.
