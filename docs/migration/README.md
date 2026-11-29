# The migration to Rust

Archived. This folder is the paperwork of preman's port from TypeScript to Rust, kept as it was
written. Nothing here is current guidance: the code is the Rust tree described in
[`AGENTS.md`](../../AGENTS.md), and the decisions still in force are records 064 to 082 in
[`docs/decisions/`](../decisions/README.md).

## What happened

preman started as three TypeScript packages: `@preman/core`, the `preman` CLI on Node, and an
Electron desktop app. The port replaced each of them unit by unit, recording what the TypeScript
did and replaying those recordings against the Rust until they agreed:

1. Phase A and waves 2 to 5 ported the engine into `crates/preman-*`, one module at a time, each proven by the
   `cases*.jsonl` the TypeScript recorded.
2. The CLI was lifted into `apps/cli`, a pure Rust binary, proven by the 741 recorded CLI cases in
   `tests/cases`.
3. The desktop was rebuilt as a Tauri shell (`apps/desktop`) around a Dioxus page (`apps/web`) with
   one CodeMirror island, proven by the WebdriverIO suites in `tests/e2e` and by side-by-side
   screenshots against Electron.
4. Phase E4 deleted the TypeScript (E4a) and rewrote the documentation for the Rust tree (E4b).

## What is in here

| File                           | What it is                                                                                                                              |
| ------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------- |
| [`MAP.md`](MAP.md)             | The plan: every TypeScript module, the crate it went to, and the phase that moved it                                                    |
| [`DECISIONS.md`](DECISIONS.md) | ADR-001 to ADR-077, the port's own decision log. Records 064 to 082 restate the ones that still bind; each cites the ADRs it comes from |
| [`GLOSSARY.md`](GLOSSARY.md)   | Each domain term, what it meant in the TypeScript and what it is called in Rust                                                         |
| [`RULES.md`](RULES.md)         | Behaviour the port had to keep, learned from corrections. The ones that still apply are in `AGENTS.md`                                  |
| [`handoff/`](handoff/)         | One file per phase or wave: what changed, what was measured, what was left open. Screenshots compare Electron with Tauri                |
| [`research/`](research/)       | The comparisons behind the larger choices: the desktop UI, gRPC and HTTP, the script engine, YAML                                       |

The handoffs and research name paths as they were on the day they were written, `packages/`,
`test/` and `rust/` included. They are not updated when the tree moves; read them as history.

## Reading an old decision

An ADR here and a record in `docs/decisions/` are numbered separately. `ADR-066` is this folder's
decision to use one Cargo workspace; record `066` in `docs/decisions/` is about recorded goldens.
The records always write the folder's numbers as `ADR-NNN` and link back here.
