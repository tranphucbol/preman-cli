# Handoff: wave 3c, `packages/core/src/http/` (and the TLS glue left from wave 1)

Branch `rust/wave-3c-http`, from `44f9ce2`. Nothing under `packages/` changed and nothing is
enabled: the TypeScript still runs everywhere. One new bridged crate, one new plain crate, hand
edits to five existing ones.

| Commit | What |
| --- | --- |
| `7554757` | `core-http-rs` pure modules; rustls config (later moved); `core-json-rs` napi behind a default feature |
| `fa644bd` | transport, invoke, request, `HttpEngine` (pm.sendRequest); Node wire fixtures |
| `efaab1d` | bridge surface, recording 969/969, napi behind a default feature; `core-scripts-rs` stops linking `core-vars-rs` bindings |
| `1a32e8c` | error replay (89 TS-written failures) |
| `e29584f` | ADR-037 in `core-workspace-rs`, its 3 known diffs dropped |
| `d4622ae`, `83717a1`, `b8a15c0` | TLS, sse/stream/cancel, http/body suites as cargo tests (ADR-028) |
| `feab1ad` | one `TlsCertInput`, one `ScriptOrigin` |
| `6e9afe8` | `core-tls-rustls-rs` split out; `core-tls-rs` gate passes again |
| `c8f0f7f` | round-trip timing example |

## State

| Check | Result |
| --- | --- |
| `rust-anything gate rust/core-http-rs` | passed: 129 tests / 269 assertions, size 2.9x (3583 / 1252), coverage 85%, 17 exports |
| `rust-anything diff rust/core-http-rs` | 969/969, no known diffs |
| `rust-anything gate rust/core-tls-rs` | passed again: 710/710, size 623 lines = exactly the 3x+50 limit, coverage 93% |
| `cargo test` in `core-http-rs` | 145 passed: unit 9, body 23, errors 1 (89 rows), http 60, send 3, sse 25, stream 12, tls 11, wire 1 (57 Node cases) |
| `core-tls-rustls-rs` (plain) | 7 tests, fmt, clippy `-D warnings` |
| `core-scripts-rs` | 119 tests pass after the `ScriptOrigin` change |
| `core-workspace-rs` | suites 73 pass; diff 1535/1538 here (see Risks) |
| fmt / clippy `-D warnings` | clean in every crate touched; `--no-default-features` builds for core-http-rs, core-tls-rs, core-json-rs, core-workspace-rs |
| repo `typecheck`, `lint`, `format:check` | clean. Full Vitest not re-run: nothing under `packages/` or `test/` changed |

## Bench

`rust-anything bench rust/core-http-rs`: 6.6x slower overall (geometric mean), as expected for
helpers that do less work than one napi crossing. Faster: `normalizeKeyValues` 1.4x, `CookieJar`
1.1x. Header helpers 17-162x slower (40-110 ns of JS against ~1.5-9.6 us of crossing),
`applyAuth`/`renderBody`/`resolveHttpUrl` ~1.7-1.9x slower. Do not enable: this crate is a
library for the runner port, where nothing crosses napi.

Round trips (`PREMAN_NATIVE=off node --import ./rust/ts-source.mjs rust/core-http-rs/record/roundtrip.mjs 2000`,
2000 sequential GETs to a local Node server): Node `invokeHttp` ~128 us each, Rust `invoke_http`
~390 us each. The whole gap is connection reuse: Node's global agent keeps the socket alive,
the Rust transport dials every hop (see Deviations, 2).

## Layout

`rust/core-http-rs`: `src/port/` is the Rust API, `src/port.rs` only the bridge surface (Value
in, Value out), `src/port/values.rs` the bridge helpers.

| TS | Rust |
| --- | --- |
| `headers.ts` | `port::headers` (`KeyValue` = `core_vars_rs::port::template::Entry`, V8 TypeError texts, JS key order) |
| `query.ts` | `port::query` |
| `target.ts` | `port::target` |
| `auth.ts` | `port::auth` (over `core_auth_rs::port::credentials::render_auth`) |
| `body.ts` | `port::body` (`build_body` incl. multipart, file, graphql) + `port::json` (JSON.stringify) |
| `cookies.ts` | `port::cookies` + `port::date` (V8 `Date.parse` subset) |
| `sse.ts` | `port::sse` (`Utf8Decoder` = Node StringDecoder, `SseParser`, `push_text`) |
| `request.ts` | `port::request` (`build_live_http_request`, `finalise_http_request`, `build_http_request`, `ResolveAgain`) |
| `invoke.ts` | `port::invoke` (`invoke_http` async, `invoke_http_blocking`) + `port::transport` (HTTP/1.1 on tokio + tokio-rustls + httparse) |
| `scripts/send-request.ts` port side | `port::engine::HttpEngine` implements `core_scripts_rs::send::HttpPort` |

`rust/core-tls-rustls-rs` (new plain crate, ADR-028): `certs` (typed `TlsCertLayer`,
`TlsCertOptions`, `resolve_tls_certs`, `empty_tls_certs`, `client_identity`) and `config`
(`client_config(&TlsCertOptions, alpn)`: ring provider, webpki-roots + `--ssl-extra-ca-certs`
appended, client identity, `-k` verifier that skips the chain but still checks handshake
signatures, `NodeTlsError` mapping rustls errors to Node's codes and messages, `failure_hints`).
This is `secureContextOptions` + `httpsRequestOptions`; gRPC (wave 4) calls `client_config` with
`alpn = [b"h2"]` for `grpcChannelCredentials`. It is its own crate because `core-tls-rs`'s gate
counts every src line against the 191 TS lines.

Settled copies (MAP line 142): `TlsCertInput` lives in `core_tls_rs::certs` (re-exported by
`core-workspace-rs` `discover.rs` and `core-tls-rustls-rs`); `ScriptLevel`/`ScriptOrigin` live in
`core_workspace_rs::port::files` (typed level, Serialize lowercase) and `core-scripts-rs`
re-exports them; `ScriptGroup.kind` is now `GroupKind`, not a string.

js_only in the bridge (proven by cargo tests instead): `buildBody`, `invokeHttp`,
`buildLiveHttpRequest`, `buildHttpRequest`, `finaliseHttpRequest` (takes a live request, ADR-032),
`normalizeProperties` (only reachable through `normalizeKeyValues`).

## Rebuild, re-record, measure

All from the repo root with `PATH=$HOME/.cargo/bin:$PATH`.

- Bridge refresh: `rust-anything refresh rust/core-http-rs`, then
  `python3 rust/core-http-rs/record/napi-feature.py` and `cargo fmt` (puts the bindings back
  behind the `napi` feature). Same script per crate for core-tls-rs and core-json-rs.
- Record: `node rust/core-http-rs/record/inputs.mjs` (writes `record/inputs.jsonl`), then in
  `rust/core-http-rs`: `PREMAN_NATIVE=off rust-anything record . --count 0 --inputs $PWD/record/inputs.jsonl --module $PWD/record/original.mjs --node-arg=--import=<repo>/rust/ts-source.mjs`.
  `original.mjs` adapts the mutating functions (returns mutated args) and takes URLs as hrefs.
- Error replay: `PREMAN_NATIVE=off node --import ./rust/ts-source.mjs rust/core-http-rs/record/errors.mjs`
  writes `tests/errors.jsonl`; `tests/errors.rs` replays message, details and exit code.
- Wire fixtures: `PREMAN_NATIVE=off node --import ./rust/ts-source.mjs rust/core-http-rs/record/wire.mjs`
  writes `tests/fixtures/wire.json` (57 cases: request bytes Node sent per connection, the
  `HttpInvokeResult`, the jar), replayed by `tests/wire.rs` against a raw tokio server. Re-run it
  after any `invoke.ts` change or Node upgrade.
- Timing: `record/roundtrip.mjs` (above).
- Re-root: no case holds a checkout path; fixing `rust-anything.json` `root` is enough.

## Deviations

1. **Transport is hand-rolled, not hyper's client** (amends ADR-011). Node writes authored header
   casing and order, adds `Host`, `Connection: keep-alive` and `Content-Length: 0` by its own
   rules, keeps the raw reason phrase and latin1 header bytes, and reports truncated bodies as
   `aborted`; hyper can do none of these exactly (trap 14). The transport is ~560 lines on tokio,
   tokio-rustls and httparse, and `tests/wire.rs` proves the bytes against Node's.
2. **No connection reuse.** Each hop dials a fresh connection (and TLS handshake), though the
   request still says `Connection: keep-alive` as Node's does. Same bytes, different socket count;
   3x slower per localhost round trip, worse over TLS. A per-run pool belongs with whoever owns the
   run's lifetime (runner, wave 5): open question 1.
3. `Date.parse` for an ISO date-time with no offset reads it as UTC (V8: local time). Only cookie
   `Expires` uses it, and those are RFC 1123 with `GMT`.
4. `localhost` refused on every address: Node 22 reports an `AggregateError` with an empty
   message, Rust the first address's `connect ECONNREFUSED ...` (ADR-012 connection text).
5. A redirect `Location` that does not join: TS throws out of `invokeHttp`, Rust returns a
   finished result with message `Invalid URL`.
6. `utf16le` charset with lone surrogates decodes lossily (Rust `String`).
7. GraphQL variables JSON parse errors carry serde_json's text and its line (ADR-003), not V8's.
8. mTLS refusal text is rustls's, not OpenSSL's `tlsv13 alert certificate required` (ADR-003/012);
   the untrusted-chain, self-signed and hostname messages and hints match Node's byte for byte.
9. ADR-037 (orchestrator ask): a broken environment YAML loads as `{name: stem, values: {}}`. TS
   keeps whatever `yaml` recovered before the break; Rust drops the whole document.
10. The prepared multipart body is reused when `!live.body.changed()`, standing for TS's identity
    check (a Rust script cannot replace the body object, only edit it).
11. `HttpEngine::invoke` runs each `pm.sendRequest` on its own OS thread with a current-thread
    tokio runtime; the completion may come from that thread (the `HttpPort` contract).

## Risks

- `core-workspace-rs` diff is 1535/1538 here: the 3 `bundledProtoRoot`/`withBundledProtoRoot`
  cases were recorded in the main checkout and pass after re-root. Its lib test
  `given_recorded_failures_when_replayed...` fails in this worktree with and without my changes
  (personal-env hash depends on the checkout path).
- Header casing and order are proven against Node 22's bytes; a Node upgrade that changes them
  needs `wire.mjs` again.
- Cookies: zone-less dates (3), and expired cookies are filtered at read time, not removed, as TS.
- `core-json-rs` was not on my list of crates; its bindings moved behind a default `napi` feature
  so `core-http-rs` does not link its exports (the cause of "wire buffers are not registered").
- `core-tls-rs` sits exactly at its size limit: any growth there goes to `core-tls-rustls-rs`.
- Coverage 85%: `body.ts` `buildBody` lines are js_only; the cargo `body` suite (23) covers them.
