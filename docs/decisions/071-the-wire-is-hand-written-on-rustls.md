# 071: The wire is hand-written: HTTP/1.1 on tokio, gRPC on hyper's HTTP/2, TLS on rustls

Status: Accepted

Condenses ADR-011 (with its amendments) and ADR-012 of the migration
([docs/migration/DECISIONS.md](../migration/DECISIONS.md)).

## Decision

- **HTTP** (`crates/preman-http`) is a hand-written HTTP/1.1 client on tokio, tokio-rustls and
  httparse, with redirects, cookies, decompression, charsets, header merging, multipart and
  `text/event-stream` ported from the TypeScript. A run owns a keep-alive `ConnectionPool` on its
  run thread's runtime (068); `pm.sendRequest` runs on its own thread and does not pool.
- **gRPC** (`crates/preman-grpc`) is a unary client written against hyper's HTTP/2 client, one
  connection per target per run (`SharedChannels`). `.proto` files compile at run time with protox
  and a custom resolver (the bundled google protos last, 045); prost-reflect only reads descriptors.
  Encoding, decoding and protobuf JSON in both directions are a hand port of protobufjs 7.6.5 and
  proto-loader's options (`crates/preman-protobuf`). tonic is used for the in-process test server
  only.
- **TLS** for both is rustls on `webpki-roots`, with a custom verifier for `-k`, built once from
  the `--ssl-*` options (`preman_tls::config::client_config`).

## Rationale

hyper's HTTP/1 client cannot send the header casing and order the user wrote, nor Node's own
`Host`, `Connection` and `Content-Length: 0`; it does not keep the raw reason phrase or latin1
header bytes, and it does not report a cut-off body as `aborted`. tonic adds its own user-agent,
merges trailers into one map and words its own errors, so matching grpc-js needs the raw frames.
The libraries' own protobuf JSON mapping differs from protobufjs's in enum aliases, defaults and
field names. Each of those would have been a change users could see (065).

## Consequences

A lot of hand-written code, checked by wire tests that replay the bytes Node 22 and grpc-js sent and
by the recorded cases (066). Connection, deadline and TLS error text differ from Node's, and protox
rejects some malformed `.proto` files that protobufjs loaded. The google protos come from protox's
embedded copies for loading and from `crates/preman-workspace/vendor` for imports, so the bundled
`type.proto`, `api.proto` and `descriptor.proto` follow protox's protobuf release.
