# 101: A request resolves once, after the pre-request scripts

Status: Accepted; supersedes 039

## Decision

A request is resolved once, after its pre-request scripts, the way Postman resolves it, for HTTP
and gRPC alike. The scripts see the request as it is authored: `pm.request.url`, its query, the
headers or metadata, the method path and the body still hold their `{{variables}}`, and no auth has
been applied yet. What they leave is resolved in one pass against the store they have written to,
the auth block is rendered last, and that is what goes on the wire.

For HTTP, `build_live_http_request` now only reads the file: the url as a template
(`Url::parse_template` keeps a url with no scheme as it is written), the request's own query params
appended to it as entries that follow the authored query string, the headers, and the raw or
urlencoded body. A structured body (form-data, file, graphql) is left empty for the scripts, as it
was before. `resolve_http_request` takes what the scripts left and does everything 039 did before
them: picks the target, resolves the url and its query params strictly, resolves each header, the
raw body and the urlencoded fields, renders the auth block, builds a structured body, and finalises
the wire request. `ResolveAgain` and its templates are gone.

For gRPC, the runner hands the scripts the authored url, method path, metadata and message, then
resolves each of them strictly, picks the target and renders the auth block into the metadata. An
empty url holds no variables, so the configured fallback is still known before the scripts run.
`Template::send`, `resolve_list_again` and the templates `resolve_list` kept for them are gone;
`preman copy` and the grpcurl copy still resolve in one pass with no scripts to wait for.

When the scripts left the url as authored, it is resolved exactly as before, so its warnings and its
target source do not change. When they changed it, the scripted url is resolved as text; the target
still names the request url or `--url` unless the script moved the request to another host or port,
when it names the pre-request script (HTTP) or the request url it now holds (gRPC).

The auth block replaces a header, query param or metadata entry of the same name, whether the file
or a script wrote it, as Postman's signers remove the old one before they add theirs. It warns that
it did so only when the value it replaced differs from the one it sends: a script that set the
header the block was about to render has not been overruled.

`preman copy` (044) builds the same HTTP request without running scripts, through the same two
steps, so a copied command and a sent request cannot drift apart.

## Rationale

039 fixed half of a bug and said which half. A value a script minted reached the headers and the
body, but not the url or its query params, so a request that carried a nonce in the query string
went out with the previous run's value. The report that reopened this was an API that signs a fresh
transaction id, a timestamp and a MAC into the query: every send after the first was rejected as a
duplicate, because the url still held the id the last run had written back to the environment.
The same collection works in Postman, and a collection that works in Postman is the contract.

The narrow fix was to add the url and the query to the second pass. It was refused because it would
have repeated 039's shape a third time: one more field that resolves twice, and the auth block and
the structured body still resolving before the scripts. Postman's runtime resolves the whole item
once, after the script phase, for both request types: its gRPC scripts are handed the raw item, the
variables plugin resolves in the phase that follows, and the auth plugins write the metadata after
that. Every difference from that order is one a user has to discover by a failed request, so the
order itself was moved instead of the list of exceptions growing. gRPC moved with HTTP because it
had the same faults, a url or method path only a script defines failed before the script ran, and a
token a script fetched never reached the bearer block, and leaving one request type on the old order
would have kept two rules for one question.

039 named this alternative and refused it on the size of the restructure: the url, the query and
the auth block were merged into one object before any script ran, and there was no authored string
left to resolve again. Keeping the authored request beside the one the scripts edit removes that
obstacle. The comparison with the authored url is what lets an untouched url keep every warning and
target source it had, which is why the recorded cases barely moved.

## Consequences

A script reads templates where it used to read values. `String(pm.request.url)` in a pre-request
script prints `{{http_url}}/echo?added=1` rather than the resolved url, which is what Postman
prints; `run-http-scripts-request-edits` keeps that difference as a known diff. A script that needs
a value calls `pm.variables.replaceIn`, as it would in Postman. A gRPC script that parses
`pm.request.body.raw` parses the authored message, whose templates sit inside JSON strings.

A pre-request script no longer sees the auth block's header, query param or metadata entry, because
it has not been rendered yet. In return a bearer token a script fetches is the one sent:
`Callback Login` used to warn that the token was empty and send without it, and now sends the token.
The three `run-http-callback-login` cases keep the missing warning as known diffs.

A header or metadata entry a script sets under the auth block's name gives way to the block, with a
warning when the values differ. Before this record the block was applied first and the script
overwrote it, so the script won; Postman's order is the other way round, and that is the one taken.

A value a script assigns is still interpolated strictly, as 039 decided, and so is everything the
file authored: one pass means one rule. A duplicated header or metadata key, which 039 resolved only
before the scripts, now sees what they set like any other, and so does an entry a script adds. An
undefined variable fails the run with the label it always had; it is only named after the scripts,
which may still define it, rather than before them, so a gRPC url or method path that names an
undefined variable now runs the pre-request scripts before it fails.

`docs/performance.md` gets no new row: the work moved from before the scripts to after them, and
there is less of it.
