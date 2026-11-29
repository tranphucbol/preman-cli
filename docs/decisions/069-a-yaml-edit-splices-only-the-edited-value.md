# 069: A YAML edit splices only the edited value

Status: Accepted; supersedes 005

Condenses ADR-013 and ADR-037 of the migration
([docs/migration/DECISIONS.md](../migration/DECISIONS.md)).

## Decision

An edit to an existing workspace file — a saved request, an environment value, a rename, a reorder
— replaces the bytes of the edited value and leaves the rest of the file exactly as it was written:
comments, quoting, blank lines, line endings, indentation. Writes stay atomic: a temp file in the
same directory, then a rename (`crates/preman-workspace/src/atomic.rs`).

`crates/preman-yaml` is the one home of preman's YAML: strict and lenient parsing with the `yaml`
package's error positions, a hand-written emitter for new files (import, convert, migrate) that is
byte-identical to `YAML.stringify` at line width 0 (the only width preman uses), the splice edits,
and a hand-written checker that keeps zod's messages.

## Rationale

005 already refused to reserialise a file that existed, but the TypeScript's Document API still
re-printed the whole file on every edit: 2-space indent, CRLF to LF, blank lines collapsed, long
strings folded at 80 columns. Splicing is what 005 was reaching for, and it is the only edit that
makes a one-value change a one-line diff in someone's repository. It is the one deliberate exception
to 065's byte-for-byte rule.

## Consequences

Tests of an edit compare the parsed result, not the bytes, because the TypeScript's bytes were the
re-printed ones. A replaced value loses an explicit tag (`!!int`), and a folded string is saved as a
literal block; both parse to the same value. The emitter matches `YAML.stringify` only at width 0.
An environment file whose YAML does not parse loads with no values; where the TypeScript kept what
`yaml` recovered before the break, the Rust drops the whole document, which gives the same result on
the usual break (an unclosed `values: [`).
