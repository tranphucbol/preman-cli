# Handoff: wave 4, `packages/core/src/grpc/`

Branch `rust/wave-4-grpc`, from `b1cbcb6` (`rust-migration`). Nothing under `packages/` or `test/`
changed and nothing is enabled: the TypeScript still runs everywhere. One new bridged crate and
two new plain crates. No existing crate was edited.

| Commit | What |
| --- | --- |
| `9a18bb6` | `core-protobuf-rs`: protobufjs / proto-loader emulation on prost-reflect descriptors |
| `147d162` | `core-protobuf-rs`: 774 protobufjs conversions recorded from proto-loader, replayed |
| `cb5ac82` | `core-grpc-rs` (bridge, recording 282/282, gate passes) and `core-grpc-client-rs` (transport) |
| `e9db4cd` | `core-grpc-rs`: replay of 96 TS-written errors |
| `e2e8c6a` | `core-grpc-client-rs`: 39 grpc-js wire recordings replayed from an h2 server |
| `e324b28` | `core-grpc-rs`: e2e against an in-process tonic server |

## State

| Check | Result |
| --- | --- |
| `rust-anything gate rust/core-grpc-rs` | passed: size 1.9x (913 / 476), coverage 518/518 lines, 11 exports, 3 generated `unsafe` with SAFETY |
| `rust-anything diff rust/core-grpc-rs` | 282/282, 1 by `known-diffs.jsonl` (ADR-003, protox parse text inside a warning) |
| `cargo test` in `core-grpc-rs` | unit 3, e2e 4 (tonic server), errors 1 (96 rows) |
| `cargo test` in `core-grpc-client-rs` | unit 6, wire 1 (39 grpc-js cases, stable over repeated runs, ~3 s) |
| `cargo test` in `core-protobuf-rs` | unit 14, converter 1 (774 cases: 125 encode, 649 decode) |
| fmt / clippy `-D warnings` | clean in all three; `core-grpc-rs` builds with `--no-default-features` |
| repo `typecheck`, `lint`, `format:check` | clean. Vitest not run: nothing under `packages/` or `test/` changed |

## Bench

`rust-anything bench rust/core-grpc-rs`: 2.5x slower overall (geometric mean), 4 of 11 faster:
`resolveMethod` 1.8x, `readLocalGrpcPort` 2.1x, `parseMessageBody` 1.5x, `resolveTarget` 1.2x.
Small helpers (`parseAuthority`, `listMethods`, `isServiceDefinition`) are 11-15x slower: 20-170 ns
of JS against ~1-2 us of crossing. `resolveGrpcCall` reads 11x slower (17 us TS vs 192 us Rust),
which does not square with `resolveMethod` costing 301 us in TS for the same proto load; I did not
chase it (likely how bench times the adapter). Either way: do not enable; this is a library for
the runner port (wave 5), where nothing crosses napi and the call is network-bound.

## Layout

- `rust/core-grpc-rs` (bridged, napi behind the default `napi` feature, re-applied by
  `record/napi-feature.py` after `refresh`): `src/port/{target,auth,message,schema,call,engine}.rs`,
  `src/port.rs` the bridge surface with adapters. `invokeUnary` is `js_only` (a network call,
  proven by cargo tests, ADR-028). `port::client` re-exports `core-grpc-client-rs`.
- `rust/core-grpc-client-rs` (plain): `transport.rs` (DNS, `grpc_proxy`/`https_proxy`/`http_proxy`
  CONNECT tunnel with `no_grpc_proxy`/`no_proxy`, tokio-rustls from `core_tls_rustls_rs::config::client_config(certs, [h2])`,
  hyper HTTP/2 handshake), `invoke.rs` (one unary call settled as grpc-js settles it), `status.rs`
  (codes, names, metadata from headers, trailers, HTTP status mapping, `decodeURI`), `cache.rs`.
- `rust/core-protobuf-rs` (plain): `schema.rs` (protox load with the include-dir resolver and
  protobufjs's bundled google set; FileDescriptorSet load with inferred dependencies), `encode.rs`
  (`fromObject` + protobufjs writer), `decode.rs` (reader.js/decoder.js + `toObject` with
  `LOAD_OPTIONS`), `lookup.rs` (Any `@type` lookup), `json.rs` (V8 `JSON.parse` with V8's error
  messages; `JSON.stringify`), `long.rs`, `base64.rs`, `jsval.rs` (JS coercions).

### API for the runner (wave 5)

```rust
use core_grpc_rs::port::call::{resolve_grpc_call, ResolveGrpcCallOptions, ResolvedGrpcCall};
use core_grpc_rs::port::engine::GrpcEngine;            // Default = FreshChannels (dial per call, as invoke.ts)
use core_grpc_rs::port::client::{SharedChannels, ChannelCache, InvokeOptions, InvokeResult};

let call = resolve_grpc_call(ResolveGrpcCallOptions { entry, request, store, workspace_root,
    url_override, tls_override, include_dirs_for, prefer_descriptor, dynamic })?;   // PremanError
let engine = GrpcEngine::new(Arc::new(SharedChannels::default()));               // or ::default()
let result: InvokeResult = engine.send(&call, timeout_ms, &tls_certs, Some(&signal)).await?;
```

`InvokeResult { ok, code, code_name, message, response, duration_ms, metadata, trailers, warnings }`
is `invoke.ts`'s result. `Err(String)` is only what rejects the TS promise (grpc-js metadata
validation: `Metadata key "K" contains illegal characters`, `keys that end with '-bin' must have
Buffer values`, `Metadata string value "V" contains illegal characters`). Cancellation is
`core_http_rs::port::transport::AbortSignal` (`CANCELLED`, `Cancelled on client`); the deadline is
`DEADLINE_EXCEEDED`. `extractReturnCode`/`isBusinessSuccess` and exit codes 2/3/4 live in
`runner.ts` and belong to wave 5: `!ok` -> 2, `return_code`/`returnCode` not `"OK"`/`"1"` -> 3. The
status codes and names they read are recorded and match (wire fixture).

## Rebuild, re-record, measure

From the repo root (`PATH=$HOME/.cargo/bin:$PATH`):

```sh
# core-grpc-rs: inputs, recording, errors
PREMAN_NATIVE=off node --import ./rust/ts-source.mjs rust/core-grpc-rs/record/inputs.mjs
(cd rust/core-grpc-rs && PREMAN_NATIVE=off rust-anything record . --count 0 \
  --inputs $PWD/record/inputs.jsonl --module $PWD/record/original.mjs \
  --node-arg=--import=$(git rev-parse --show-toplevel)/rust/ts-source.mjs)
PREMAN_NATIVE=off node --import ./rust/ts-source.mjs rust/core-grpc-rs/record/errors.mjs
rust-anything refresh rust/core-grpc-rs && python3 rust/core-grpc-rs/record/napi-feature.py   # only after a signature change
rust-anything gate rust/core-grpc-rs && rust-anything bench rust/core-grpc-rs

# core-grpc-client-rs: grpc-js wire recording (binds 127.0.0.1:0 only)
PREMAN_NATIVE=off node --import ./rust/ts-source.mjs rust/core-grpc-client-rs/record/wire.mjs

# core-protobuf-rs: protobufjs conversions
PREMAN_NATIVE=off node --import ./rust/ts-source.mjs rust/core-protobuf-rs/record/converter.mjs
```

`inputs.jsonl`, `cases.jsonl`, `known-diffs.jsonl` and `tests/errors.jsonl` hold absolute paths
of this worktree: after re-rooting, run the four `core-grpc-rs` commands above again (the one known
diff must then be re-copied from `diff --json`, its `args` carry the paths).

## Deviations

1. **Transport is hyper's HTTP/2 client, not a tonic `Channel`** (ADR-011 names tonic). A tonic
   client writes its own `user-agent` next to ours, folds trailers into one map, and words
   failures in its own `Status` texts; matching grpc-js's header order, trailers-only handling and
   status texts needed the frames. `invoke.rs` is ~470 lines. tonic is a dev-dependency only (the
   e2e server). Open question 1.
2. **prost-reflect only for descriptors**; `fromObject`, the writer, the reader and `toObject` are
   hand ports of protobufjs 7.6.5 so the bytes match (explicit zeros written, unknown enum numbers
   kept, reader quirks such as reading past the end as zeros, `invalid wire type W at offset P`,
   `index out of range` texts). 774 recorded conversions prove it.
3. **Library text (ADR-003)**: protox parse errors vs protobufjs (`expected an identifier, but found '{'`
   vs `illegal type name '{' (path, line 3)`), in `failed to load <path>: ...` and in the fallback
   warning (the one known diff); prost decode errors vs protobufjs reader texts in
   `failed to load embedded methodDescriptor: ...` (errors replay compares up to the first `: `);
   TLS failures through `NodeTlsError` (the recorded `unable to verify the first certificate` and
   `ERR_TLS_CERT_ALTNAME_INVALID` texts match; OpenSSL texts such as alerts and wrong version
   number do not, ADR-012); hyper handshake failures read `Error: <hyper text>`.
4. **No `emitWarning`** for an import found in no include dir: protobufjs prints
   `X not found in any of the include paths ...` to stderr, then fails or falls back; Rust only
   fails or falls back.
5. **Deadline text** stops at `Deadline exceeded after 0.302s`; grpc-js appends resolver and
   LB-pick details (app-cases already normalize them).
6. **A message that cannot be serialized never reaches the server**: grpc-js opens the stream and
   resets it; the Rust client serializes first. The result is the same.
7. Faithful quirks kept on purpose (the TS shows them today): a successful call reports
   `trailers: {}` (invoke.ts reads trailers from the `status` event, emitted after the unary
   callback settled); a second response message leaves the call waiting for its deadline (grpc-js
   holds the status until every message is read); `REFUSED_STREAM` is retried once
   (transparent retry, two requests on the wire); `grpc-message` goes through `decodeURI`
   (`%3A` stays); a compressed flag on an identity stream settles `UNKNOWN` with
   `undefined undefined: undefined`; no `content-length` request header.

## Risks

- Proxy (`grpc_proxy` CONNECT, `no_proxy` CIDR/suffix, Basic credentials) is unit-tested only; no
  recording drives a proxy. mTLS through gRPC is not wire-tested (the config comes from
  `core-tls-rustls-rs`, tested in wave 3c).
- `fromObject` ignores prototype properties (`{"constructor": ...}` is a plain key in Rust, an
  inherited function in JS only when absent). proto2 `required` is not checked on encode
  (protobufjs writes it unconditionally and throws on undefined); decode's `missing required`
  keeps the proto name.
- Descriptor sets: protobufjs ignores `dependency` and resolves relative names by deep lookup; the
  Rust loader infers dependencies and qualifies names (`with_inferred_dependencies`). A descriptor
  prost-reflect finds invalid (e.g. a proto2 enum whose first value is not 0, written as proto3 by
  proto-loader's `toDescriptor`) fails with library text where protobufjs loads it.
- protox's bundled `google/protobuf/*.proto` versions may differ from protobufjs's JSON copies
  (field sets of `descriptor.proto` especially). Fields of bundled files are camelCased
  (`stringValue`) except `type_url`, as protobufjs's bundled definitions are.
- Address order: Rust dials resolved addresses in resolver order and reports the last error, as
  grpc-js's pick-first does, but without happy-eyeballs interleaving.
- Bridge artifact for every crate: the generated `index.cjs` wire decoder builds objects with
  `o[k] = v`, so a `__proto__` key never reaches Rust (the recording uses `constructor` instead).

## Open questions

1. Amend ADR-011: gRPC client on hyper HTTP/2 + hand codec (tonic only as a test server),
   prost-reflect for descriptors only? Closing no door: swapping in a tonic `Grpc<Channel>` later
   only replaces `transport.rs`/`exchange`.
2. Bundled google protos: Rust uses protox's embedded copies for protobufjs's bundled set (any,
   duration, timestamp, empty, struct, wrappers, field_mask, api, descriptor, source_context,
   type), so nothing is read from disk. MAP's Phase D question on their location can close on
   that, or keep a disk copy for `core_workspace_rs::port::atomic::bundled_proto_root()` users.
3. Should the Rust runner default to `SharedChannels` (one HTTP/2 connection per target/certs)?
   TS dials per call; `GrpcEngine::default()` keeps that.
4. Keep the "no trailers on success" quirk, or fix it as an ADR-013-style intended diff?

## Proposed doc edits

- MAP: wave 4 grpc done: `core-grpc-rs` (bridged, `packages/core/src/grpc/`), plus plain
  `core-grpc-client-rs` and `core-protobuf-rs`; Phase A's gRPC app-cases are the next check once
  the runner (wave 5) calls `GrpcEngine`.
- DECISIONS: ADR-038 "gRPC on hyper HTTP/2 with a protobufjs-faithful codec" (deviation 1 and 2,
  cost: ~470 lines of call handling and ~2700 lines of protobuf emulation we own; gain: byte and
  status parity proven by recordings), or an amendment to ADR-011.
- GLOSSARY: *trailers-only* (a response whose header block carries `grpc-status` and ends the
  stream; grpc-js emits no metadata for it); *proto-file schema vs descriptor schema* (enum alias
  names: first alias for a `.proto`, last for a descriptor; camelCased bundled fields only for a
  `.proto`).
- RULES: "gRPC wire behaviour is proven by replaying `core-grpc-client-rs/record/wire.mjs`;
  re-record it when `@grpc/grpc-js` changes" and "a change to `core-protobuf-rs` adds a case to
  `record/converter.mjs`, recorded from proto-loader".
