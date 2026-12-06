# 103: A form body lives in `body.content`

Status: Accepted, amends 057

## Decision

A `urlencoded` or `formdata` body is read from `body.content`, the one key the
[Postman collection format](https://github.com/postmanlabs/postman-plugin/blob/main/skills/collection-schema-v3/reference/http.md#request-body)
gives a body beside its `type`. A `urlencoded` body's `content` is a list of `{ key, value }` fields
or a map of key to value, as before. A `formdata` body's `content` is a list of parts, each
`{ key, type: text, value }` or `{ key, type: file, src }`, where `src` may also be a list of paths
that sends one part per file under the same key.

preman's own keys, `body.urlencoded` and `body.formdata`, keep working and still win over
`content`, with the warning the runner already gave for `urlencoded`. `preman lint` warns on each
with `body-parts-legacy` and asks to rename it to `body.content`; the error that told a user to
rename `body.content` to `body.formdata` is gone. A pasted curl form is written under `content`.

Every reader follows: the runner, `preman copy`, lint, the app's Body tab, which edits the fields
of `content` unless a legacy key is present, and the scripts. `pm.request.body.formdata` is a
property list like `pm.request.body.urlencoded`, always present, whose entries carry their part's
`type`, `src` and `contentType`. A script that edits it rebuilds the multipart body from the edited
parts; one that does not leaves the body to be built from the file exactly as before.

## Rationale

preman read multipart parts only from `body.formdata`, a key the format does not have. A request
written to the format was refused: lint called it an error, a run failed with "body.content ... must
be text unless body.type is urlencoded", and the Body tab painted no fields. The same tab showed no
fields for a `urlencoded` body under `content` either, though the runner sent it. A file written
the other way round, under `body.formdata`, ran in preman and sent no body from Postman, which drops
keys it does not know. The file is shared with Postman, so Postman's reading is the one that holds.

057 came from a request whose parts were under `body.content`, and pointed lint at `body.formdata`
as the fix. That was preman's reading of the file, not the format's. Its rule stands, lint restates
the runner; the runner's answer changed.

Dropping the legacy keys would break every collection preman has written, and preman wrote them
itself, from curl imports and the Body tab. Keeping them, with a warning that names the move,
lets a workspace move when it is ready.

## Consequences

The recorded lint and import scenarios that read or wrote the legacy keys answer differently;
`lint.known-diffs.jsonl`, `import.known-diffs.jsonl` and two CLI import cases under
`tests/cases/known-diffs/` hold the new answers. The request schema reads a `content` row as a
field or a part, so an imported part keeps its `key, type, value` order. A form body with both
keys still sends the legacy one, so a half-migrated file sends what it sent before.

The grid in the Body tab shows a part's key and value; a file part keeps its `type`, `src` and
`contentType` in the file but is not edited as a file there yet.
