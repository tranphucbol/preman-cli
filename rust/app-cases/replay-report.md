# App replay

Build: `/Users/lap16078/.local/share/opencode/worktree/67a3d4226ce749d9d71641ade4b33c897186aa36/rust-cli-front-door/rust/app/target/release/preman`

Passed: 730/741

Fallback rate: 0.0% (0/741 cases answered by the original)

## Distinct differences

| Cases | Id | Where | Kind |
| ---: | --- | --- | --- |
| 5 | `a5209fc3` | `stderr` | text |
| 5 | `4892d381` | `stdout` | text |
| 1 | `46875348` | `file test/fixtures/ws/postman/environments/LOCAL.environment.yaml` | lines added |

## Failing cases

### env-set-crlf-file

Arguments: `env set greeting hi --dir test/fixtures/ws`

at file test/fixtures/ws/postman/environments/LOCAL.environment.yaml (lines added), line 7, length 103 expected, 113 got

file test/fixtures/ws/postman/environments/LOCAL.environment.yaml:

```diff
  ⋮
    - key: greeting
      value: hi
  
+ 
    - key: other # keep me
      value: x
```

### list-broken-request-file

Arguments: `list --dir test/fixtures/ws`

at stderr, line 1, column 96, char 95: expected "…n.request.yaml: ⟨F⟩low sequence in …", got "…n.request.yaml: ⟨w⟩hile parsing a f…"

stderr:

```diff
- error: failed to parse [CWD]/test/fixtures/ws/postman/collections/payment/Broken.request.yaml: Flow sequence in block collection must be sufficiently indented and end with a ] at line 3, column 1:
- 
- name: [unclosed
- 
- ^
- 
+ error: failed to parse [CWD]/test/fixtures/ws/postman/collections/payment/Broken.request.yaml: while parsing a flow sequence, expected ',' or ']' at byte 36 line 3 column 1
```

### run-grpc-config-invalid

Arguments: `run payment/Ping --dir test/fixtures/ws`

at stderr, line 1, column 69, char 68: expected "…an/preman.yaml: ⟨F⟩low sequence in …", got "…an/preman.yaml: ⟨w⟩hile parsing a f…"

stderr:

```diff
- error: failed to parse [CWD]/test/fixtures/ws/.postman/preman.yaml: Flow sequence in block collection must be sufficiently indented and end with a ] at line 2, column 1:
- 
- tls: [1, 2
- 
- ^
- 
+ error: failed to parse [CWD]/test/fixtures/ws/.postman/preman.yaml: while parsing a flow sequence, expected ',' or ']' at byte 11 line 2 column 1
```

### run-grpc-mtls-no-client-cert

Arguments: `run payment/Ping --dir test/fixtures/ws --url localhost:47111 --tls --ssl-extra-ca-certs test/fixtures/ssl/ca.crt`

at stdout, line 5, column 1, char 121: expected "⟨N⟩o connection est…", got "⟨C⟩onnection droppe…"

stdout:

```diff
  ⋮
  target localhost:47111 [tls] (--url) · schema proto-file
  
  ✗ UNAVAILABLE [..]
- No connection established. Last error: 80FF1FFF01000000:error:0A00045C:SSL routines:ssl3_read_bytes:tlsv13 alert certificate required:../deps/openssl/openssl/ssl/record/rec_layer_s3.c:918:SSL alert number 116
-  ([..]). Resolution note: 
+ Connection dropped
```

### run-grpc-mtls-wrong-passphrase

Arguments: `run payment/Ping --dir test/fixtures/ws --url localhost:47111 --tls --ssl-extra-ca-certs test/fixtures/ssl/ca.crt --ssl-client-cert test/fixtures/ssl/client.crt --ssl-client-key test/fixtures/ssl/client-encrypted.key --ssl-client-passphrase wrong`

at stderr, line 2, column 9, char 60: expected "reason: ⟨e⟩rror:1C800064:Pr…", got "reason: ⟨u⟩nsupported priva…"

stderr:

```diff
  error: cannot use the supplied certificate material
- reason: error:1C800064:Provider routines::bad decrypt
+ reason: unsupported private key
  if the key is encrypted, pass --ssl-client-passphrase <text>
```

### run-grpc-script-eval-denied

Arguments: `run payment/Scripted --dir test/fixtures/ws`

at stderr, line 1, column 49, char 48: expected "…led: TypeError: ⟨e⟩val is not a fun…", got "…led: TypeError: ⟨n⟩ot a function"

stderr:

```diff
- error: script "beforeInvoke" failed: TypeError: eval is not a function
+ error: script "beforeInvoke" failed: TypeError: not a function
```

### run-grpc-script-syntax-error

Arguments: `run payment/Scripted --dir test/fixtures/ws`

at stderr, line 1, column 51, char 50: expected "…d: SyntaxError: ⟨U⟩nexpected token …", got "…d: SyntaxError: ⟨v⟩ariable name exp…"

stderr:

```diff
- error: script "beforeInvoke" failed: SyntaxError: Unexpected token '='
+ error: script "beforeInvoke" failed: SyntaxError: variable name expected
```

### run-grpc-tls-to-plaintext-server

Arguments: `run payment/Ping --dir test/fixtures/ws --tls`

at stdout, line 5, column 47, char 200: expected "…t error: Error: ⟨8⟩0FF1FFF01000000:…", got "…t error: Error: ⟨r⟩eceived corrupt …"

stdout:

```diff
  ⋮
  target localhost:47101 [tls] (config/application-local.yml grpc.port) · schema proto-file
  
  ✗ UNAVAILABLE [..]
- No connection established. Last error: Error: 80FF1FFF01000000:error:0A00010B:SSL routines:tls_validate_record_header:wrong version number:../deps/openssl/openssl/ssl/record/methods/tlsany_meth.c:78:
- . Resolution note: 
+ No connection established. Last error: Error: received corrupt message of type InvalidContentType. Resolution note: 
```

### run-http-scripts-cookies

Arguments: `run admin --dir test/fixtures/http-ws --var http_url=http://127.0.0.1:47120 -v`

at stdout, line 248, column 14, char 5925: expected "  TypeError: ⟨p⟩m.response.heade…", got "  TypeError: ⟨n⟩ot a function"

stdout:

```diff
  ⋮
    b=2; Pat…
  
  ✗ script "afterResponse"
-   TypeError: pm.response.headers.all is not a function
+   TypeError: not a function
  1 test · 1 failed
  
  10 requests · 7 ok · 2 business · 1 with failed tests · 9 assertions · 8 passed · 1 failed · [..]
  ⋮
```

### run-http-tls-flag-on-plain

Arguments: `run 'admin/Echo Get Body' --dir test/fixtures/http-ws --var http_url=http://127.0.0.1:47120 --tls`

at stdout, line 5, column 1, char 105: expected "⟨w⟩rite EPROTO 80FF…", got "⟨r⟩eceived corrupt …"

stdout:

```diff
  ⋮
  target https://127.0.0.1:47120 [tls] (request url)
  
  ✗ no response [..]
- write EPROTO 80FF1FFF01000000:error:0A00010B:SSL routines:tls_validate_record_header:wrong version number:../deps/openssl/openssl/ssl/record/methods/tlsany_meth.c:78:
- 
+ received corrupt message of type InvalidContentType
```

### run-https-mtls-no-client-cert

Arguments: `run 'admin/Echo Get Body' --dir test/fixtures/http-ws --var http_url=http://127.0.0.1:47120 --url https://localhost:47122 --ssl-extra-ca-certs test/fixtures/ssl/ca.crt`

at stdout, line 5, column 1, char 99: expected "⟨8⟩0FF1FFF01000000:…", got "⟨s⟩ocket hang up"

stdout:

```diff
  ⋮
  target https://localhost:47122 [tls] (--url)
  
  ✗ no response [..]
- 80FF1FFF01000000:error:0A00045C:SSL routines:ssl3_read_bytes:tlsv13 alert certificate required:../deps/openssl/openssl/ssl/record/rec_layer_s3.c:918:SSL alert number 116
- 
+ socket hang up
```
