# 123: Lint checks what the runner parses, and the editor asks the engine

Status: Accepted; amends 057 (lint now parses text, still never runs it)

## Decision

`preman lint` parses the text preman itself parses before a request goes out, with the parser
that request would meet, and the desktop editors show the same findings as you type:

| Rule                             | Level | Text                                                    |
| -------------------------------- | ----- | ------------------------------------------------------- |
| `message-json-invalid`           | error | a gRPC `message.content`, comments removed              |
| `body-graphql-variables-invalid` | error | `body.graphql.variables`, comments removed              |
| `body-json-invalid`              | warn  | a `body.type: json` body                                |
| `body-json-comment`              | warn  | a comment in a `body.type: json` body                   |
| `script-syntax`                  | error | a request's own script, wrapped as the sandbox wraps it |

Each check is one function, `preman_api::check_text(kind, text)`. Lint calls it for each field
and prints `<field> ... at line L, column C`; `--json` carries the place as `at: { line, column }`.
The editor asks it through one engine call, `check-text`, which answers `TextProblem[]` with UTF-16
ranges, on mount and on each idle commit (300 ms), and drops an answer that is older than its
newest ask. A text over the editor's 256 KiB masking limit is not asked about.

Before a JSON parse every `{{token}}` is replaced in place by a filler of its own length, `1`s
inside a string and a quoted `"1…"` outside one, so offsets are unchanged and a token never makes
a body invalid. An error whose position falls inside a token is dropped rather than reported:
the token's value is unknown at rest, and a finding there is a guess.

The levels follow what the runner does. A gRPC message and GraphQL variables are parsed, so a
parse failure stops the request: error. A `json` body is sent as written and never parsed, so an
invalid one or a comment reaches the server, which may accept it: warning. A script that does not
parse fails the run when it reaches that script: error. Collection and folder scripts stay out of
`preman lint`; the editors check them too.

In the editor a finding is drawn four ways, all from tokens: a wavy underline in
`--color-danger` or `--color-warn` with no background; the line number in that colour, since the
active line's tint would hide a line tint; a tooltip with the message and the remedy; and a row
under the editor (`--spacing-row`) naming the first finding's line and column and the count. The
row is a button: a click, or `F8` and `Shift-F8`, moves the caret to a finding. It is reserved as
a bottom panel whenever the editor checks, and is empty when the text is clean.

## Rationale

The alternative was checking in the island: `JSON.parse` and the JavaScript parser CodeMirror
already ships. It would answer without a round trip, and it would be wrong in the ways that
matter. V8's `JSON.parse` is not protobufjs's parse preman runs on a gRPC message, the island's
JavaScript grammar is not QuickJS (`await` at the top of a script is legal only because the
sandbox wraps it in an async function), and the token masking would exist twice. Asking the engine
costs one call per idle commit, measured under 50 ms at 256 KiB, and makes the editor and
`preman lint` say the same thing by construction.

A body error is a warning because ADR 057 holds that lint restates the runner. The runner sends a
`json` body verbatim; calling invalid JSON an error would fail CI for a request that works against
a lenient server.

The row and the line number are there because an underline alone is easy to miss on a long body
and impossible to find on a line scrolled out of view. A gutter of markers was refused: it costs
width in every editor for a state that is usually empty. An overlay was refused for the row: it
would cover the last line, which is where a trailing comma or an unclosed brace is reported, and
it would appear and vanish under the caret as you type.

## Consequences

- `preman-json` depends on `preman-vars` for the token pattern, and `preman-api` on `preman-json`.
- The runner's parsers gained located variants (`parse_located`, `parse_message_json`,
  `parse_graphql_variables`, `check_request_script`) that the run path now goes through, so lint
  and Send cannot drift apart.
- The reserved row takes 28 px from every checked editor, clean or not; the layout does not jump
  when a finding appears.
- The sample engine answers `check-text` with nothing, so the sample e2e suite sees no findings;
  the checks are proved in the live suite.
- Every checked editor asks the engine once per idle commit. A slow engine shows the previous
  answer, mapped through the edits since, until the new one lands.
