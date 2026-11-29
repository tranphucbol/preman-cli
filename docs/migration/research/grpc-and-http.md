# gRPC and HTTP transport: what preman uses, and what Rust offers

Research for porting `packages/core/src/grpc/`, `packages/core/src/http/`, `packages/core/src/tls/certs.ts`
and the proto include-dir logic to Rust. Part 1 lists what the TypeScript actually uses, read from
the repo. Part 2 checks the Rust options against primary sources (docs.rs pages and crate source).
Part 3 gives a recommendation, the traps that would change output, and the code that has to be
written by hand.

Versions checked (Nov 2026): `@grpc/grpc-js` 1.14.4, `@grpc/proto-loader` 0.7.15, `protobufjs`
7.6.5 (from `node_modules/.bun`); `protox` 0.10.0, `prost-reflect` 0.16.5, `tonic` 0.14.9,
`reqwest` 0.13.5, `hyper` 1.13.0, `eventsource-stream` 0.2.3, `pkcs8` 0.11.0 (docs.rs).

---

## 1. What the TypeScript uses

### 1.1 Schema loading (`packages/core/src/grpc/schema.ts`)

- Runtime `.proto` loading only. No generated code and no gRPC server reflection. The loader is
  `protoLoader.loadSync(protoPath, { ...LOAD_OPTIONS, includeDirs })`, with
  `LOAD_OPTIONS = { keepCase: true, longs: String, enums: String, bytes: String, defaults: false, oneofs: true }`.
  No `arrays`, `objects` or `json` option is set.
- Fallback: `protoLoader.loadFileDescriptorSetFromBuffer(Buffer.from(base64), LOAD_OPTIONS)` from the
  request's `methodDescriptor`, a base64 `FileDescriptorSet` that is often truncated (ADR 033). Error
  texts: `methodDescriptor decoded to zero bytes`, `failed to load embedded methodDescriptor: …`.
- Lookup: `pkg.Svc.Method` or `/pkg.Svc/Method`. Errors: `failed to load <path>: <cause.message>`
  (details list the include dirs), `service "X" not found in the loaded schema` (plus the sorted
  available methods), `method "M" not found on S`, and `… is a streaming method, which preman does
  not support yet`. Only unary calls are supported.
- Import resolution in proto-loader (`build/src/util.js`, `addIncludePathResolver`): an absolute
  target is used as given. Otherwise the first include dir where `fs.accessSync(join(dir, target), R_OK)`
  succeeds wins. If none does, it emits a warning
  (`<target> not found in any of the include paths …`) and protobufjs falls back to resolving
  relative to the importing file. protobufjs answers `google/protobuf/{any,duration,timestamp,empty,struct,wrappers,field_mask}`
  (plus descriptor/api/type/source_context) from its bundled copies before it looks at any include
  dir (ADR 045). `workspace/bundled.ts` appends `vendor/google-protos` (`google/api/**`, and never
  `google/protobuf`) as the last include dir.
- Include dirs (`workspace/resources.ts` `includeDirsFor` / `deriveIncludeDirs`, `workspace/links.ts`
  `linkRootFor`): every ancestor of the spec up to a boundary (workspace root, else repo root, else
  shared link root, else the spec's own dir). Dirs named `proto`/`protos` sort first, then shallower
  dirs, then `localeCompare`. The result is deduped with the pooled dirs and gets the bundled root
  last. This is plain path logic and ports one-to-one; it does not depend on a library.
- `api/protos.ts` (proto index) and `api/specs.ts` (load-check) also consume proto-loader's output,
  including the `type` DescriptorProto shapes, with 64-bit values as strings.

### 1.2 JSON ↔ protobuf (proto-loader → protobufjs `converter.js`, `encoder.js`)

- Request: `maskComments` + `JSON.parse` (`grpc/message.ts`). An empty or comment-only body becomes
  `{}`. Then `cls.encode(cls.fromObject(obj))`. Because of `JSON.parse`, 64-bit numbers written as
  JSON numbers are already rounded to doubles at this point.
- `fromObject` is lenient:
  - It ignores unknown keys. It matches keys by the proto field name as written (keepCase), so a
    lowerCamel `json_name` key is silently ignored.
  - It skips `null`.
  - It coerces scalars: `Number(x)` for float and double, `x|0` for int32, `x>>>0` for uint32,
    `Long.fromValue` for 64-bit, `Boolean(x)` for bool (so `"false"` becomes `true`), `String(x)`
    for string, base64 or an array for bytes.
  - An enum takes a name or a number. An unknown number passes through. An unknown name leaves a
    singular field unset and gives a repeated element 0.
  - An Any with `@type` is packed.
  - Errors: `<fullName>: object expected`, `<fullName>: array expected`.
- The encoder writes every own, non-null property, including explicit proto3 defaults (`0`, `""`,
  `false`), in field-number order.
- Response: `cls.toObject(cls.decode(buf), LOAD_OPTIONS)`, then `JSON.stringify(response, null, 2)`
  (`runner.ts:720`).
  - Keys come in field-number order. A field is present only if it was on the wire. Empty
    repeated and map fields are omitted. `oneofs: true` adds a virtual key
    `"<oneofName>": "<setField>"`.
  - Enums become names, or the number if unknown. 64-bit values become decimal strings. Bytes become
    standard base64.
  - float is widened to double (`0.1f` → `0.10000000149011612`). NaN and ±Infinity become `null`
    through `JSON.stringify`.
  - Well-known types are not special-cased because `json` is unset: Timestamp/Duration →
    `{seconds:"…", nanos:n}`, Any → `{type_url, value:"<base64>"}`, Struct → `{fields:{k:{stringValue:…}}}`,
    wrappers → `{value:…}`, Empty → `{}`.

### 1.3 Unary call (`grpc/invoke.ts`, `grpc/call.ts`, `grpc/target.ts`)

- The call: `new grpc.Client(authority, creds).makeUnaryRequest(path, ser, de, msg, metadata, { deadline }, cb)`.
  The deadline is `Date.now() + timeoutMs`, which grpc-js sends as a `grpc-timeout` header.
  Cancelling uses `call.cancel()` and yields `CANCELLED`.
- Outgoing metadata is ASCII strings only. It is written with `md.add(key.toLowerCase(), value)`
  and empty keys are skipped. Auth is rendered into metadata.
- The result is `{ code, codeName: grpc.status[code]` (`UNAVAILABLE` style), `message: error.details || error.message,
  response, metadata, trailers, durationMs, warnings: tlsFailureHints(error) }`.
- Metadata and trailers are flattened with `Metadata.getMap()`, which keeps only the first value per
  key. `fromHttp2Headers` already split comma-joined values. `-bin` values go through `String(buffer)`.
- grpc-js removes `grpc-status`, `grpc-message`, `grpc-encoding` and `grpc-accept-encoding` from what
  it hands back. On error, `trailers = error.metadata`.
- grpc-js behaviour preman inherits without asking for it:
  - user-agent `grpc-node-js/1.14.4`
  - a 4 MiB receive limit
  - an HTTP CONNECT proxy taken from `grpc_proxy` / `https_proxy` / `http_proxy`, honouring `no_proxy`
  - client-side error texts such as `No connection established. Last error: …` and
    `Deadline exceeded after …`
- Target (`target.ts`): TLS is chosen for `grpcs`/`https`, port 443, or a host ending in
  `.zalopay.vn`. The default port comes from `config/application-local.yml` `grpc.port`, else 9090.
  `--url`, `--tls` and `--plaintext` override. Pure logic.

### 1.4 TLS (`packages/core/src/tls/certs.ts`)

- Flags:
  - `--ssl-extra-ca-certs` (PEM, appended to Node's bundled `tls.rootCertificates`, not the OS store)
  - `--ssl-client-cert` (cert, or cert+key in one PEM)
  - `--ssl-client-key`
  - `--ssl-client-passphrase` (an encrypted key)
  - `-k/--insecure` (`rejectUnauthorized: false`)
- There is no servername/SNI override flag.
- gRPC credentials: `createInsecure()` for plaintext. TLS without material uses `createSsl()`, which
  reads `GRPC_DEFAULT_SSL_ROOTS_FILE_PATH` and `GRPC_SSL_CIPHER_SUITES`. TLS with material uses
  `createFromSecureContext(ctx, { rejectUnauthorized })`.
- HTTP passes the same secure-context options into `https.request` on every redirect hop.
- Validation happens up front with `tls.createSecureContext`. Errors:
  - `cannot use the supplied certificate material` (reason = OpenSSL text)
  - `cannot read <flag> file`
  - `--ssl-client-key needs --ssl-client-cert`
- `tlsFailureHints` matches Node/OpenSSL codes and texts: `DEPTH_ZERO_SELF_SIGNED_CERT`,
  `SELF_SIGNED_CERT_IN_CHAIN`, `UNABLE_TO_VERIFY_LEAF_SIGNATURE`, `UNABLE_TO_GET_ISSUER_CERT_LOCALLY`,
  `CERT_UNTRUSTED`, `ERR_TLS_CERT_ALTNAME_INVALID`, "unable to verify the first certificate", and
  "self signed certificate".

### 1.5 HTTP (`packages/core/src/http/`)

- Transport: `node:http` / `node:https`, HTTP/1.1 only. No HTTP/2, no proxy, and no
  Accept-Encoding added automatically. A body on GET is allowed, which is why it is not `fetch`.
- Redirects are hand-written (`invoke.ts`):
  - It follows 301/302/303/307/308, up to 5 by default, then warns `stopped after N redirects` and
    returns the 3xx.
  - 307 and 308 keep the method and body. 303 becomes GET (HEAD stays HEAD). 301 and 302 change a
    non-GET/HEAD request to GET. Dropping the body also drops `content-type`.
  - A cross-origin hop strips `authorization` and `cookie`. The next URL is `new URL(location, url)`.
    The hop chain is reported as `{status, from, to}`.
  - Every hop re-adds jar cookies (unless the request authored a `Cookie`) and a lowercase
    `content-length`.
- Timeouts: one deadline across all hops (`timed out after <n>ms`). Other errors:
  `the request was cancelled`, `the response ended before it was complete`,
  `the server closed the connection`. A transport failure gives status 0 and the raw Node message
  (`connect ECONNREFUSED 127.0.0.1:80`) plus TLS hints.
- Decompression is manual:
  - gzip and x-gzip, br, and deflate (zlib, falling back to raw), plus identity.
  - No zstd. An unknown encoding warns `unknown content-encoding "x"; body left as received`.
  - A decode failure gives `could not decode the X response body: …`.
- The body charset comes from content-type if it is a Node `Buffer` encoding, else utf8.
- Response headers are Node's `res.headers`: lowercase keys, duplicates joined with `, `,
  `set-cookie` always an array, and duplicates of `age, authorization, content-length, content-type,
  etag, expires, from, host, if-modified-since, if-unmodified-since, last-modified, location,
  max-forwards, proxy-authorization, referer, retry-after, server, user-agent` discarded
  ([Node http docs](https://nodejs.org/api/http.html#messageheaders)). `statusMessage` is the
  server's own reason phrase.
- Request headers keep their authored casing (`headers.ts`). Names are grouped case-insensitively,
  the first spelling wins, and repeats become an array.
- Bodies (`body.ts`): raw/json/text/xml/html/javascript/graphql, urlencoded (via `URLSearchParams`,
  space → `+`), file, and a hand-built multipart. The multipart boundary is `-`×26 plus 24 hex chars,
  with escaped quotes in Content-Disposition, a part Content-Type from the file extension, and CRLF
  framing.
- URL (`request.ts`, `target.ts`): WHATWG `URL`. Query params are appended with
  `searchParams.append`, which re-serialises the whole query. The API key goes in with
  `searchParams.set`. Only http and https are allowed. `--url` swaps the origin and a missing scheme
  becomes `http://`.
- Cookies (`cookies.ts`): a hand-written in-memory jar, also exposed to scripts as `pm.cookies`.
  There is no public-suffix check and Secure/SameSite are not enforced. Max-Age beats Expires.
  Cookies are ordered by longest path, then insertion order.
- Auth (`auth/credentials.ts`): only `noauth`, `bearer`, `basic` and `apikey` (header or query). No
  digest, AWS SigV4, OAuth, Hawk or NTLM.
- SSE (`sse.ts`, ADR 051/052): a hand-written parser.
  - utf8 via `StringDecoder`, with the BOM stripped.
  - Lines end in CR, LF or CRLF, and a trailing CR is held back.
  - `:` comments are skipped. It handles `event`, `data` and `id` (an id containing NUL is
    ignored), and drops `retry`.
  - It dispatches on a blank line if data is non-empty. `event` resets after each dispatch, `id` is
    sticky, `seq` counts from 1, and `end()` flushes an unterminated block.
  - It runs only with a sink, a `text/event-stream` response, identity encoding and no redirect.
    The CLI passes no sink.

---

## 2. Rust options against primary sources

### 2.1 Compiling `.proto` at runtime: `protox`

- protox is "a rust implementation of the protobuf compiler" and needs no `protoc` binary.
  `Compiler::new(includes)`, `open_file`, `file_descriptor_set()` and `descriptor_pool()` return a
  `prost_reflect::DescriptorPool`. [docs.rs/protox](https://docs.rs/protox/0.10.0/protox/),
  [Compiler](https://docs.rs/protox/0.10.0/protox/struct.Compiler.html)
- `Compiler::new` puts every `IncludeFileResolver` first and `GoogleFileResolver` (well-known
  imports such as `google/protobuf/descriptor.proto`) last
  ([source](https://github.com/andrewhickman/protox/blob/main/protox/src/compile/mod.rs)).
  `Compiler::with_file_resolver` accepts any `FileResolver`, and `ChainFileResolver` composes them
  ([file module](https://docs.rs/protox/0.10.0/protox/file/index.html),
  [FileResolver](https://docs.rs/protox/0.10.0/protox/file/trait.FileResolver.html),
  [GoogleFileResolver](https://docs.rs/protox/0.10.0/protox/file/struct.GoogleFileResolver.html)).
  So protobufjs's order (bundled `google/protobuf` before the include dirs) can be reproduced by
  chaining `GoogleFileResolver` first. The relative-to-importer fallback can be reproduced with a
  custom `FileResolver`.
- `open_file` with an absolute path "must reside under one of the include paths"
  ([Compiler](https://docs.rs/protox/0.10.0/protox/struct.Compiler.html)). That holds for
  preman, because every ancestor of the spec is an include dir, but symlinked shared roots
  (ADR 038/042) need a test.
- protox does full semantic checks and reports miette errors such as `name 'Bar' is not defined`
  ([docs.rs/protox](https://docs.rs/protox/0.10.0/protox/)). protobufjs resolves types lazily.
- `protobuf-parse` (the rust-protobuf project) is the other pure-Rust parser. It targets the
  `protobuf` crate's descriptors, not prost-reflect, so it would not reach tonic without
  re-encoding. I did not open its docs for this note; protox is the one that plugs into
  prost-reflect directly.

### 2.2 Dynamic messages and JSON: `prost-reflect`

- `DescriptorPool` has `decode_file_descriptor_set`, `add_file_descriptor_set`,
  `get_service_by_name` and `get_message_by_name`
  ([DescriptorPool](https://docs.rs/prost-reflect/0.16.5/prost_reflect/struct.DescriptorPool.html)).
  This covers the `methodDescriptor` fallback. `MethodDescriptor` has `input`, `output`,
  `is_client_streaming` and `is_server_streaming`
  ([MethodDescriptor](https://docs.rs/prost-reflect/0.16.5/prost_reflect/struct.MethodDescriptor.html)).
- `DynamicMessage` implements `prost::Message` (`encode`, `decode`), plus `serialize_with_options`
  and `deserialize_with_options` behind the `serde` feature
  ([DynamicMessage](https://docs.rs/prost-reflect/0.16.5/prost_reflect/struct.DynamicMessage.html)).
- `SerializeOptions` has four options
  ([SerializeOptions](https://docs.rs/prost-reflect/0.16.5/prost_reflect/struct.SerializeOptions.html)):
  - `stringify_64_bit_integers` (default true)
  - `use_enum_numbers` (default false, so names)
  - `use_proto_field_name` (default false, so lowerCamel)
  - `skip_default_fields` (default true)
  That is the full list. There is no oneof option and no switch for well-known-type handling.
- Well-known types are always serialized canonically. `get_well_known_type_serializer` hardcodes
  Any (`@type` + unpacked fields), Timestamp/Duration (string form), Struct/Value/ListValue (plain
  JSON), the wrappers (bare value), FieldMask and Empty
  ([ser/wkt.rs](https://github.com/andrewhickman/prost-reflect/blob/main/prost-reflect/src/dynamic/serde/ser/wkt.rs)).
- Scalar output ([ser/mod.rs](https://github.com/andrewhickman/prost-reflect/blob/main/prost-reflect/src/dynamic/serde/ser/mod.rs)):
  - f32 is written with `serialize_f32`, not widened. NaN/±Infinity become the strings `"NaN"`,
    `"Infinity"`, `"-Infinity"`.
  - Bytes are standard base64. An unknown enum number is written as a number.
  - `google.protobuf.NullValue` is written as `null`.
- Field iteration is in field-number order. The field set is a `BTreeMap<u32, …>`, and `iter(…, index_order=false)`
  walks "in field number order"
  ([fields.rs](https://github.com/andrewhickman/prost-reflect/blob/main/prost-reflect/src/dynamic/fields.rs)).
  `has_field` is false for an implicit-presence scalar equal to its default, and "if this method
  returns false, then the field will not be included in the encoded bytes"
  ([DynamicMessage::has_field](https://docs.rs/prost-reflect/0.16.5/prost_reflect/struct.DynamicMessage.html)).
- Deserialization is strict, following the canonical JSON mapping
  ([de/kind.rs](https://github.com/andrewhickman/prost-reflect/blob/main/prost-reflect/src/dynamic/serde/de/kind.rs)):
  - A key is matched by `get_field_by_json_name`, then by `get_field_by_name`.
  - `deny_unknown_fields` defaults to true. It covers both unknown keys
    (`unrecognized field name '…'`) and unknown enum names (`unrecognized enum value '…'`)
    ([DeserializeOptions](https://docs.rs/prost-reflect/0.16.5/prost_reflect/struct.DeserializeOptions.html)).
  - Two members of one oneof give `multiple fields provided for oneof '…'`.
  - bool accepts only a JSON bool. int32 accepts a decimal string, and rejects a fractional float
    (`expected integer value`) or an out-of-range one (`float value out of range`).
  - Map values deserialize into a `HashMap`.

### 2.3 Dynamic unary calls: `tonic`

- `tonic::client::Grpc::unary(request, PathAndQuery, codec)` and `Grpc::streaming(...)` take any
  `C: Codec<Encode = M1, Decode = M2>`
  ([Grpc](https://docs.rs/tonic/0.14.9/tonic/client/struct.Grpc.html)). `Codec` is two associated
  types plus `encoder()`/`decoder()`, and `Decoder::decode` receives "exactly the bytes of a full
  message" ([Codec](https://docs.rs/tonic/0.14.9/tonic/codec/trait.Codec.html),
  [Decoder](https://docs.rs/tonic/0.14.9/tonic/codec/trait.Decoder.html)). A ~40-line codec that
  holds the output `MessageDescriptor` and calls `DynamicMessage::decode` is enough.
- `Grpc::unary` merges the trailers into the response metadata (`parts.merge(trailers)`), and on
  error merges the headers into `status.metadata`
  ([client/grpc.rs](https://github.com/hyperium/tonic/blob/master/tonic/src/client/grpc.rs)). To
  keep headers and trailers separate, call `streaming()` and read `Streaming::message()` and then
  `Streaming::trailers()`
  ([codec/decode.rs](https://github.com/hyperium/tonic/blob/master/tonic/src/codec/decode.rs)).
- `MetadataMap::from_headers` takes the header map as-is. The reserved-header list is used only by
  `into_sanitized_headers` on the way out
  ([metadata/map.rs](https://github.com/hyperium/tonic/blob/master/tonic/src/metadata/map.rs)).
  So `grpc-status` and `grpc-message` stay in the trailers unless stripped. `get_all` returns every
  value of a key ([MetadataMap](https://docs.rs/tonic/0.14.9/tonic/metadata/struct.MetadataMap.html)).
- `Status` exposes `code()`, `message()`, `details()` and `metadata()`. `grpc-message` is
  percent-decoded. Transport and h2 failures become statuses with tonic's own wording, e.g.
  `h2 protocol error: …`. `Display` is `code: '…', message: "…"`
  ([Status](https://docs.rs/tonic/0.14.9/tonic/struct.Status.html),
  [status.rs](https://github.com/hyperium/tonic/blob/master/tonic/src/status.rs)).
  `Code::description()` returns a human sentence, not the `UNAVAILABLE` style name
  ([Code](https://docs.rs/tonic/0.14.9/tonic/enum.Code.html)).
- `Endpoint` (connection settings) ([Endpoint](https://docs.rs/tonic/0.14.9/tonic/transport/channel/struct.Endpoint.html)):
  - `timeout` "does not set the timeout metadata (grpc-timeout header) … use
    Request::set_timeout"
  - `connect_timeout` defaults to no timeout
  - `user_agent` is prepended to `tonic/x.x.x`
  - `tls_config_with_verifier` swaps in a custom rustls `ServerCertVerifier`
  - `connect_with_connector` takes a custom transport
- `max_decoding_message_size` defaults to 4 MB, the same as grpc-js
  ([Grpc](https://docs.rs/tonic/0.14.9/tonic/client/struct.Grpc.html)).
- Proxy: tonic 0.14.9 has no proxy setting. Its transport dependencies are hyper, hyper-util,
  tokio-rustls, rustls-native-certs and webpki-roots
  ([crate page](https://docs.rs/tonic/0.14.9/tonic/codec/trait.Codec.html)). An HTTP CONNECT
  proxy would be a hand-written connector passed to `connect_with_connector`.

### 2.4 TLS: rustls (tonic is rustls-only)

- tonic's `ClientTlsConfig` offers `ca_certificate(s)`, `identity` (client cert and key),
  `domain_name` (verification/SNI override), `with_native_roots`, `with_webpki_roots`,
  `assume_http2` and a handshake `timeout`
  ([ClientTlsConfig](https://docs.rs/tonic/0.14.9/tonic/transport/channel/struct.ClientTlsConfig.html)).
  The TLS dependency is `tokio-rustls`, with no `native-tls` (crate page above). So for gRPC the
  choice of rustls is already made.
- Insecure mode: rustls has no flag for it. You write a `ServerCertVerifier` that accepts
  everything ([ServerCertVerifier](https://docs.rs/rustls/latest/rustls/client/danger/trait.ServerCertVerifier.html))
  and pass it through `Endpoint::tls_config_with_verifier`. reqwest has
  `tls_danger_accept_invalid_certs`
  ([ClientBuilder](https://docs.rs/reqwest/0.13.5/reqwest/struct.ClientBuilder.html)).
- Extra CA appended to the defaults: reqwest has `tls_certs_merge` ("attempts to merge with any
  native or built-in roots") ([ClientBuilder](https://docs.rs/reqwest/0.13.5/reqwest/struct.ClientBuilder.html)).
  tonic uses `with_webpki_roots()` plus `ca_certificate`. Node's default store is its bundled
  Mozilla list (`tls.rootCertificates`, [Node tls docs](https://nodejs.org/api/tls.html)), so
  `webpki-roots` (Mozilla) is closer than `with_native_roots` (the OS store).
- Encrypted client key: `rustls_pki_types::pem::PemObject` decodes PEM sections with no passphrase
  parameter ([PemObject](https://docs.rs/rustls-pki-types/latest/rustls_pki_types/pem/trait.PemObject.html)).
  `pkcs8::EncryptedPrivateKeyInfo::decrypt(password)` (feature `encryption`) handles PKCS#8
  `ENCRYPTED PRIVATE KEY` ([pkcs8](https://docs.rs/pkcs8/0.11.0/pkcs8/struct.EncryptedPrivateKeyInfo.html)).
  Legacy OpenSSL `Proc-Type: 4,ENCRYPTED` RSA keys, which OpenSSL in Node accepts, are a PKCS#1
  format outside that type. They would need hand-written handling or a clear rejection.
- Errors: rustls reports `CertificateError::{UnknownIssuer, NotValidForName, Expired, BadSignature, …}`
  ([CertificateError](https://docs.rs/rustls/latest/rustls/enum.CertificateError.html)), not
  OpenSSL codes. `tlsFailureHints` has to be re-keyed on these variants.
- native-tls: reqwest can use it (`tls_backend_preconfigured` or the `native-tls` feature,
  [ClientBuilder](https://docs.rs/reqwest/0.13.5/reqwest/struct.ClientBuilder.html)), but tonic
  cannot. Mixing them would give gRPC and HTTP different trust stores and error texts, so use rustls
  for both.

### 2.5 HTTP: reqwest or hyper

- reqwest 0.13.5 `ClientBuilder` ([ClientBuilder](https://docs.rs/reqwest/0.13.5/reqwest/struct.ClientBuilder.html)):
  - `cookie_store` / `cookie_provider` (feature `cookies`)
  - `gzip`, `brotli`, `deflate`, `zstd`. Each one, when enabled, sets `Accept-Encoding` and
    decompresses automatically.
  - `redirect(Policy)`, default up to 10
  - `referer`, default true
  - `retry`: "Default behavior is to retry protocol NACKs"
  - `http1_only` and `http1_title_case_headers`
  - `timeout`, a total deadline that includes the body
  - `no_proxy`
- Redirect `Policy::none()` / `custom(Attempt → Action)`
  ([Policy](https://docs.rs/reqwest/0.13.5/reqwest/redirect/struct.Policy.html)).
- Proxies: "System proxies are enabled by default" from `HTTP_PROXY` / `HTTPS_PROXY` / `ALL_PROXY`
  ([reqwest crate docs](https://docs.rs/reqwest/0.13.5/reqwest/#proxies)).
- reqwest inserts `accept: */*` by default
  ([async_impl/client.rs L289](https://github.com/seanmonstar/reqwest/blob/master/src/async_impl/client.rs)).
- hyper 1.13 http1 `Builder`: `title_case_headers` is the only casing control.
  `preserve_header_case` stores the case in "a private extension", so "there is no way to interact
  with the original cases", and it is useful only for proxying
  ([http1::Builder](https://docs.rs/hyper/1.13.0/hyper/client/conn/http1/struct.Builder.html)).
- `hyper::ext::ReasonPhrase` is present on a response only when the server's phrase differs from
  the canonical one ([ReasonPhrase](https://docs.rs/hyper/1.13.0/hyper/ext/struct.ReasonPhrase.html)).
- URL: `url` is "an implementation of the URL Standard", the same WHATWG spec as Node's `URL`
  ([docs.rs/url](https://docs.rs/url/latest/url/)).
- SSE: `eventsource-stream` 0.2.3 turns a byte stream into `Event { event, data, id, retry }`
  ([docs](https://docs.rs/eventsource-stream/0.2.3/eventsource_stream/),
  [event.rs](https://github.com/jpopesculian/eventsource-stream/blob/main/src/event.rs)). Its
  `seq`, sticky-`id`, NUL-`id` and retry-dropping behaviour does not match preman's `Frame`.

---

## 3. Recommendation

**gRPC:** protox → prost-reflect `DescriptorPool` → tonic `Grpc::streaming` with a hand-written
`DynamicCodec`, on rustls.
- Use prost-reflect for descriptors and the binary codec only.
- Do not use its serde JSON for either direction. Write a small JSON ↔ `DynamicMessage` converter
  that reproduces protobufjs `fromObject` / `toObject` with preman's `LOAD_OPTIONS` (see the traps
  below).
- Gate it with `rust-anything diff`/`shadow` against recorded protobufjs output for every scalar
  kind, the well-known types, oneofs and maps.

**HTTP:** hyper 1.x client (http1 only, via `hyper-util` + `tokio-rustls`), or reqwest configured
down to a bare transport:
- `http1_only`
- `redirect(Policy::none())`
- no gzip, brotli, deflate or zstd
- `no_proxy()`
- `referer(false)`
- retries off
- the default `accept` removed

preman already hand-writes redirects, cookies, decompression, multipart and SSE. So reqwest buys
little beyond connection handling, and each of its defaults is something to switch off. hyper
directly is the smaller surface. Either way, port `sse.ts`, `cookies.ts`, `body.ts`, `headers.ts`
and the redirect loop as pure functions. They are the natural first `rust-anything` units because
they have no I/O.

**TLS:** rustls for both transports:
- `webpki-roots` + `--ssl-extra-ca-certs` appended
- a custom `ServerCertVerifier` for `-k`
- `pkcs8` decryption for `--ssl-client-passphrase`
- hints re-keyed on rustls `CertificateError`

Keep `GRPC_DEFAULT_SSL_ROOTS_FILE_PATH` only if an ADR says the env contract survives.

### Semantic traps (things that would change output)

1. **JSON field names.** proto-loader emits and accepts proto names (`keepCase`). prost-reflect
   emits lowerCamel by default (`use_proto_field_name(false)`) and accepts both spellings. Even with
   `use_proto_field_name(true)`, a request using a camelCase key would now be sent where TS silently
   dropped it.
2. **Unknown keys and enum names.** protobufjs ignores unknown keys. prost-reflect errors by default
   (`deny_unknown_fields` = true). With it off, an unknown enum name is unset even in a repeated
   field, where protobufjs writes 0.
3. **Scalar coercion.** protobufjs makes `"false"` → `true`, `1.7` → `1` for int32 and junk → `0`.
   prost-reflect rejects all of these. The TS also loses 64-bit precision in `JSON.parse` before
   encoding, which Rust (serde_json with exact integers) would not.
4. **Oneof virtual key.** proto-loader `oneofs: true` adds `"<oneof>": "<field>"`. prost-reflect has no
   equivalent. Check with a fixture whether proto3 `optional` synthetic oneofs (`_field`) also get
   one.
5. **Well-known types.** prost-reflect always canonicalises them: Timestamp → RFC 3339 string, Any
   → `@type` + unpacked fields, Struct → plain object, wrappers → bare value. proto-loader emits the raw
   message shape, e.g. `{seconds:"…", nanos:n}` and `{type_url, value}`.
6. **Floats.** f32 is widened to double in JS (`0.10000000149011612`), while prost-reflect writes
   `0.1`. NaN/Infinity are `null` in JS and `"NaN"`/`"Infinity"` in prost-reflect.
   `google.protobuf.NullValue` is `"NULL_VALUE"` in protobufjs (enum name) and `null` in
   prost-reflect. JS `Number#toString` and serde_json's float formatter can also disagree on when
   to use exponent notation for large and small doubles. Test values like `1e16`, `1e21` and `1e-7`
   before relying on either.
7. **Map key order.** prost-reflect maps are `HashMap`s, so the order is not stable. JS objects keep
   insertion (wire) order, except that integer-like keys sort ascending first.
8. **Wire bytes.** protobufjs encodes explicitly supplied proto3 defaults. prost-reflect drops them
   (`has_field` = false). The meaning is the same to the server, but any byte-level e2e assertion
   (`test/e2e.test.ts`) will see different bytes.
9. **Status and errors.** `codeName` must be a hand-written `UNAVAILABLE`-style table, because
   tonic's `Debug` is `Unavailable` and `description()` is prose. Server-sent `grpc-message` text
   matches. Client-side text does not: tonic's `h2 protocol error: …` and transport errors versus
   grpc-js's `No connection established. Last error: …` and `Deadline exceeded after …`.
10. **Metadata and trailers.** `Grpc::unary` merges trailers into the headers, and on error merges
    the headers into the status. `from_headers` keeps `grpc-status`/`grpc-message`. grpc-js strips
    those and grpc-encoding, and `getMap()` keeps only the first comma-split value. All of this has
    to be reproduced.
11. **Deadline on the wire.** Use `Request::set_timeout` so `grpc-timeout` is sent. `Endpoint::timeout`
    does not send it.
12. **User-agent and proxy.** `grpc-node-js/1.14.4` becomes `tonic/x.x.x`. grpc-js uses
    `grpc_proxy`/`https_proxy`/`http_proxy` implicitly and tonic does not. reqwest has the opposite
    default for HTTP (system proxy on), while preman's HTTP uses no proxy.
13. **TLS.** The default roots move from Node's bundled list to whichever roots are chosen. OpenSSL
    error strings and codes become rustls `CertificateError` variants, which changes
    `tlsFailureHints` matching and the visible message. Legacy encrypted PKCS#1 keys are not
    covered by `pkcs8`.
14. **Header casing and order.** Node sends the authored casing. hyper sends lowercase or Title-Case,
    and authored casing cannot be preserved. Wire-asserting tests and case-sensitive servers will
    notice.
15. **Request headers reqwest would add.** reqwest adds `accept: */*`, `Referer` on redirect, and
    `Accept-Encoding` when decompression is on, and it retries NACKs.
16. **Response headers.** Node's join, discard and `set-cookie`-array rules must be applied to
    hyper's multi-valued `HeaderMap`. `statusMessage` needs `hyper::ext::ReasonPhrase` with a
    fallback to the canonical phrase.
17. **HTTP error text.** `connect ECONNREFUSED 127.0.0.1:80`, `timed out after Nms` and the
    truncated-body message need explicit mapping from `io::ErrorKind` and hyper errors.
18. **Proto loading strictness.** protox rejects schemas protobufjs tolerates, such as unresolved but
    unused types and duplicate definitions. Its error text replaces protobufjs's text inside
    `failed to load <path>: …`. The resolver order must be changed, and a relative-to-importer
    fallback added, to match ADR 045.
19. **Charset.** `Buffer.isEncoding` charsets (`latin1`, `ucs2`, `utf16le`, `base64`, `hex`) need
    explicit decoders. `encoding_rs` follows WHATWG labels, where `latin1` means windows-1252, which
    differs from Node's latin1. Verify against the encoding_rs docs before relying on it.

### What has to be written by hand

- A **JSON → DynamicMessage** converter that matches protobufjs `fromObject`: proto-name keys only,
  ignore unknown keys, JS coercions, the enum name/number rules, Any `@type` packing, and the
  `object expected`/`array expected` errors.
- A **DynamicMessage → JSON** writer that matches `toObject(LOAD_OPTIONS)` + `JSON.stringify(_, null, 2)`:
  - field-number order and the oneof virtual key
  - raw well-known-type shapes
  - f32 widening and NaN → null
  - JS number formatting
  - map order as on the wire
- The `DynamicCodec` for tonic (~40 lines), the status-name table, and the metadata and trailer
  flattening (first value, strip reserved keys).
- A protox `FileResolver` chain: Google first, then the include dirs, then relative-to-importer,
  then the vendored `google/api`. Plus the include-dir derivation, which is a straight port.
- TLS: material loading with `pkcs8` decryption, the insecure verifier, roots plus the extra CA, and
  rustls-keyed `tlsFailureHints`.
- HTTP: the redirect loop, cookie jar, decompression (flate2/brotli), charset decode, Node-style
  response-header folding, multipart, urlencoded/query serialization (via `url::form_urlencoded`),
  error-text mapping, the single deadline across hops, and the SSE parser (port `sse.ts`; do not
  adopt `eventsource-stream`).
- Optional, behind an ADR: an HTTP CONNECT connector for gRPC to keep grpc-js's implicit
  `grpc_proxy`/`https_proxy` behaviour.
