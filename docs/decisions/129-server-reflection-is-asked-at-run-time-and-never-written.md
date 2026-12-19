# 129: Server reflection is asked at run time and never written

Status: Proposed; supersedes 086, amends 043 (a grpcurl paste with no `-proto`)

## Decision

A gRPC request may take its schema from the server it calls, by server reflection.

- **In the file** it is `schema: {source: reflection}`. `schema.location` and `methodDescriptor`
  are left as they were and are not read while the source is `reflection`.
- **For one run** `preman run --reflect` asks the server whatever the file declares. It cannot be
  combined with `--proto` or `--descriptor`.
- **The question** goes to `grpc.reflection.v1`, and to `v1alpha` when the server answers v1 with
  `UNIMPLEMENTED`. preman asks for the file that holds the service, then for each import it does
  not have yet, one half-closed HTTP/2 stream per question. `google/protobuf/*` imports the server
  does not send come from the copies every build ships.
- **The reflection call carries the request's metadata and auth**, resolved as the call itself
  would send them, so a server that guards reflection behind a token answers.
- **Nothing is written.** The reflected schema lives in memory: one cache per CLI run, one per
  engine process in the window, keyed by target, TLS, certificates and metadata. A failure is not
  cached. The method picker's **Ask the server again** drops the cache for that target.
- **A failure says which.** A server that cannot be reached or answers reflection with an error
  exits 2 with `server reflection failed: 12 UNIMPLEMENTED` and the hint
  `the server may not serve reflection; declare a .proto instead`. A service the server does not
  serve exits 1 and lists the services it does.
- **Around it:** lint warns `grpc-schema-reflection` and skips `grpc-method-unknown` for such a
  request; a grpcurl paste with no `-proto` imports as a reflected request, with `-reflect-header`
  joining the metadata; `preman copy` of one writes no `-proto`; the proto chip's popover offers
  **Use server reflection**, and choosing a `.proto` there takes it away; the JSON report's
  `schemaSource` reads `reflection`; MCP's `describe_grpc` answers from the reflected schema.

## Rationale

Before this, a grpcurl command with no `-proto` — the usual way grpcurl is used — imported as a
request that named its own failure (043, 086). A server that serves reflection already holds the
schema the user would otherwise have to find, check out and link.

`source: reflection` is preman's guess at how Postman would spell it; Postman's local view format
does not write the case down. The alternatives were a preman-only field beside `schema`, which a
Postman round trip would drop silently, or keeping reflection a run flag only, which would leave
the imported request unrunnable without it. A value in the field Postman already uses for "where
the schema comes from" is the one most likely to match, and the one lint can name.

Writing the reflected schema into the file, as a `methodDescriptor` or a `.proto` on disk, was
refused: it is the descriptor 006 refuses to invent, built from another source. A descriptor
written once would be a snapshot that goes stale as the server changes, in a request that looks
pinned. Asking at run time costs one round trip per target per run, and the cache keeps that to one
per window session.

The metadata goes with the question because servers that guard their methods guard reflection the
same way, and a second place to declare credentials would be one more thing to keep in sync.

## Consequences

**006 stands.** A reflected schema is never written, so the descriptor stays what Postman produced
or nothing.

**086 is superseded.** Its warning quoted the error a send raised for a grpcurl paste with no
`-proto`; such a paste now imports runnable, with no warning. 043's fence is unchanged; only its
paragraph on that paste no longer holds. The changed import recordings are known diffs (066).

**The spelling is a guess.** If Postman writes reflection some other way, a file preman wrote will
not read as reflected in Postman, and a file from Postman will not read as reflected in preman,
until this record is revisited.

**The cache can be stale.** A window that keeps its engine across a server deploy reflects the old
schema until the picker's **Ask the server again**; the CLI asks once per run and is never stale.

**Lint cannot check the method.** The schema exists only when the server answers, so a reflected
request's `methodPath` is checked when it runs, not when it is linted.
