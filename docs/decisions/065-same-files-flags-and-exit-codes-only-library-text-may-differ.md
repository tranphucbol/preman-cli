# 065: Same files, flags and exit codes; only error text from a library may differ

Status: Accepted

Condenses ADR-003, ADR-004, ADR-012, ADR-037, ADR-038, ADR-040 and ADR-041 of the migration
([docs/migration/DECISIONS.md](../migration/DECISIONS.md)).

## Decision

The Rust preman keeps every contract the TypeScript one had. It reads and writes the same workspace
files (`.postman/`, `postman/`), takes the same flags and `PREMAN_*` variables, keeps exit codes 0-4
and their worst-outcome rule, writes the same JSON and JUnit reports, and reads and writes the
desktop's saved app data (074). Stdout, exit codes, reports and every file the app writes are byte
for byte what the TypeScript produced, with one exception for YAML edits (069).

preman's own words — `PremanError` messages, `details[]`, hints, warnings — are byte for byte too.
Only text that a library produces may differ: YAML syntax errors, schema messages, `.proto` parse
errors, TLS and connection errors, gRPC status details, JavaScript engine errors and stacks. Each
such difference was listed as it was found.

On the wire, the details preman controls stay: gRPC sends `grpc-node-js/1.14.4` as its user-agent,
`grpc_proxy` is honoured, and grpc-js's quirks are kept (`trailers: {}` on success, a second
response message waits for the deadline, a refused stream is retried once, `grpc-message` goes
through `decodeURI`).

Behaviour the TypeScript had by accident is kept unless a record says otherwise: an environment
file whose YAML does not parse still loads with no values and no warning. Two places were left
better instead, on purpose: a refused Postman Desktop upgrade is a transport error ("could not
attach to Postman Desktop at …") where Node overflowed its stack, and the script sandbox's two
`node:vm` bugs are fixed (070).

## Rationale

A port that changes formats or exit codes breaks scripts and CI jobs that never asked for a new
program. No Rust YAML parser, schema checker or TLS stack words its errors like `yaml`, `zod` or
OpenSSL, and copying their wording by hand would be a second product to maintain for no user. So
the line is drawn at authorship: what preman says is preman's and stays; what a library says may
change with the library.

## Consequences

The CLI's 741 recorded cases (066) compare stdout, stderr, exit code and files byte for byte; eleven
cases that differ only by library text mask that text with named, anchored patterns, so a change in
preman's own words next to a masked span still fails. The interactive request picker is drawn by
`inquire`: same prompt text, filter and keys, a slightly different look, and no replay case reaches
it. A broken environment file still gives the user no hint; a clearer error is possible later as a
deliberate change. The cost is that a few error messages read differently from the ones users knew.
