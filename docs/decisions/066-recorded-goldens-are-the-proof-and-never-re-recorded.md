# 066: Recordings of the TypeScript are the proof, and are never re-recorded

Status: Accepted

Condenses ADR-028, ADR-043, ADR-047, ADR-069, ADR-070, ADR-074 and ADR-076 of the migration
([docs/migration/DECISIONS.md](../migration/DECISIONS.md)).

## Decision

Every library port was recorded from the TypeScript before it replaced it, and those recordings stay
in the repository as cargo tests:

- each crate's `cases*.jsonl` (about ten thousand calls and their results) replays through
  `crates/preman-golden` from the crate's `tests/golden.rs`, a dispatch table from the recorded
  function name to the Rust call (the adapters live in `tests/bridge/`). A thrown error matches any
  thrown error, a Rust panic always fails, values compare as canonical JSON, and a case in
  `known-diffs.jsonl` passes only with its recorded actual;
- preman's error wording is proven by the `errors.jsonl` files the TypeScript wrote and the tests
  that replay them;
- the CLI's 741 recorded invocations live in `tests/cases` and replay against a release binary with
  `tests/cases/replay.sh` (`cargo xtask cases`), comparing stdout, stderr, exit code and files.
  They are replayed on macOS, where they were recorded; seven depend on the platform, not the port;
- a test that once compared against TypeScript source compares against a result recorded once into
  a committed file beside it (`crates/preman-appearance/tests/golden/themes.json`, `CORE_SCHEMES` in
  `apps/web/src/model/auth.rs`);
- the unit tests that came over with each unit keep running beside them, and the wire tests (the
  bytes Node 22 sent for HTTP, the grpc-js scenarios against an in-process server) assert what
  reached the socket.

A recording is never re-recorded from Rust and a recorded value is never changed. A location in a
recording is a token (`$ROOT`, `$USER_HOME`, `$ROOT_ANCESTORS`, `$SHA8{path}`,
`$RELATIVE{from}{to}`) resolved at replay; rewriting a path into a token is a mechanical edit in a
commit of its own. A change to behaviour a recording pins adds a Rust test beside it instead.

## Rationale

With the TypeScript gone there is nothing left to diff against, and these files are the only proof
that the Rust does what the TypeScript did. Re-recording from Rust would turn them into a snapshot of
whatever the Rust does today, which proves nothing. Keeping a Node-API build only to run the old
`rust-anything gate` would mean a second build of every crate.

## Consequences

The dispatch tables are maintained by hand: a new Rust function reachable from a recorded name needs
a line in `tests/golden.rs`. A reader sees tokens rather than real paths, and the `repoRootFor`
cases need the checkout to be a git repository. A platform-only bug (path case, config directories)
can ship unseen until someone replays on that platform. Progress and counters that depend on task
interleaving are compared as phase order and count, never by value. Where the TypeScript depended on
an accident of a shared feature, the Rust says so in code (`preman-data` reads an out-of-range JSON
number as ±Infinity with its own small reader, as `JSON.parse` does).
