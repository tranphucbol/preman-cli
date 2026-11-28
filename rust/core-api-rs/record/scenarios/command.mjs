// copySelection: a request copied out as a curl or grpcurl command, behind the CLI `copy`.
import { readFileSync } from "node:fs";

const SSL = new URL("../../../../test/fixtures/ssl/", import.meta.url);
const pem = (name) => readFileSync(new URL(name, SSL), "utf8");
const CERTS = {
  "certs/ca.crt": pem("ca.crt"),
  "certs/client.crt": pem("client.crt"),
  "certs/client.key": pem("client.key"),
  "certs/client-encrypted.key": pem("client-encrypted.key"),
};

const ECHO_PATH = "postman/collections/payment/Echo.request.yaml";
const ECHO_SOURCE = readFileSync(new URL(`../../../../test/fixtures/ws/${ECHO_PATH}`, import.meta.url), "utf8");
/** The fixture's `{{$guid}}`s are random in the TypeScript; a recording needs the same bytes twice. */
const FIXED_ECHO = { [ECHO_PATH]: ECHO_SOURCE.replaceAll("{{$guid}}", "{{trans_id}}-fixed") };

const HTTP_VARS = { http_url: "http://127.0.0.1:8080", token: "tok-123" };
const copy = (options) => ({ fn: "copySelection", args: ["$ROOT", options] });
const http = (name, options, extra = {}) => ({
  name,
  fixture: "http-ws",
  call: copy({ env: "QC", vars: HTTP_VARS, ...options }),
  ...extra,
});
const grpc = (name, options, extra = {}) => ({
  name,
  call: copy({ env: "LOCAL", ...options }),
  ...extra,
  files: { ...FIXED_ECHO, ...extra.files },
});

const ADMIN = "postman/collections/admin";
const request = (name, body) => ({ [`${ADMIN}/${name}.request.yaml`]: body });
const doc = (lines) => `$kind: http-request\n${lines.join("\n")}\n`;

const FORM = doc([
  "name: Form",
  'url: "{{http_url}}/upload"',
  "method: POST",
  "headers:",
  "  x-form: '{{token}}'",
  "body:",
  "  type: formdata",
  "  formdata:",
  "    - key: note",
  "      value: hello {{token}}",
  "    - key: count",
  "      value: 3",
  "    - key: empty",
  "    - key: off",
  "      value: skipped",
  "      disabled: true",
  "    - key: receipt",
  "      type: file",
  "      src: upload/receipt.txt",
  "auth:",
  "  type: noauth",
]);

const FILE_BODY = (src) =>
  doc([
    "name: Upload",
    'url: "{{http_url}}/upload"',
    "method: PUT",
    "body:",
    "  type: file",
    "  file:",
    `    src: ${JSON.stringify(src)}`,
    "auth:",
    "  type: noauth",
  ]);

const QUOTES = doc([
  "name: Quotes",
  'url: "{{http_url}}/echo?q={{query}}"',
  "method: POST",
  "headers:",
  "  - key: X-Note",
  "    value: \"it's {{note}}\"",
  "  - key: x-off",
  "    value: '{{hidden}}'",
  "    disabled: true",
  "body:",
  "  type: raw",
  "  content: |-",
  "    {\"name\": \"O'Brien\", \"id\": \"{{$guid_free}}\"}",
  "auth:",
  "  type: apikey",
  "  credentials:",
  "    - key: key",
  "      value: X-Api-Key",
  "    - key: value",
  "      value: '{{api_key}}'",
  "    - key: in",
  "      value: header",
]);

const URLENCODED = doc([
  "name: Encoded",
  'url: "{{http_url}}/form"',
  "method: POST",
  "body:",
  "  type: urlencoded",
  "  content:",
  "    user: '{{user}}'",
  "    pass: p w&d",
  "auth:",
  "  type: basic",
  "  credentials:",
  "    username: '{{user}}'",
  "    password: secret",
]);

const GRAPHQL = doc([
  "name: Graph",
  'url: "{{http_url}}/graphql"',
  "method: POST",
  "body:",
  "  type: graphql",
  "  graphql:",
  '    query: "query { me(id: \\"{{user}}\\") { name } }"',
  "    variables: '{\"a\": \"{{token}}\"}'",
]);

const INHERITED = doc(["name: Inherited", 'url: "{{http_url}}/me"', "method: DELETE"]);

const FOLDER_SCRIPTS = {
  [`${ADMIN}/deep/.resources/definition.yaml`]:
    "$kind: folder\nname: deep\nscripts:\n  - type: prerequest\n    code: pm.variables.set('a', 1)\n  - type: http:test\n    code: pm.test('x', () => {})\n  - type: grpc:onMessage\n    code: pm.test('y', () => {})\n  - type: afterResponse\n    code: ''\n",
  [`${ADMIN}/deep/Inner.request.yaml`]: doc([
    "name: Inner",
    'url: "{{http_url}}/inner"',
    "scripts:",
    "  - type: http:afterResponse",
    "    code: pm.test('z', () => {})",
    "  - type: test",
    "    code: pm.test('w', () => {})",
  ]),
};

const GRPC_TOKENS = {
  "postman/collections/payment/Tokens.request.yaml": [
    "$kind: grpc-request",
    "name: Tokens",
    'url: "{{grpc_url}}"',
    "methodPath: test.echo.EchoService.Echo",
    "message:",
    "  content: '{\"text\": \"{{greeting}}\", \"count\": 1.50, \"big\": 12345678901234567890}'",
    "metadata:",
    "  x-trace: '{{trace}}'",
    "  X-Upper: Value",
    "auth:",
    "  type: bearer",
    "  credentials:",
    "    - key: token",
    "      value: '{{grpc_token}}'",
    "schema:",
    "  source: file",
    "  location: ../../../src/main/proto/echo/echo.proto",
    "",
  ].join("\n"),
};

export const SCENARIOS = [
  http("login, raw json body, scripts", { selector: "admin/Login" }),
  http("profile, bearer auth, query params, blank header", { selector: "Profile" }),
  http("echo get body", { selector: "Echo Get Body" }),
  http("denied, noauth, test script", { selector: "Denied" }),
  http("callback login, before-request script", { selector: "Callback Login" }),
  http("side login", { selector: "Side Login" }),
  http("signed form", { selector: "Signed Form" }),
  http("squeezed", { selector: "Squeezed" }),
  http("round and round", { selector: "Round And Round" }),
  http("no environment, values from vars", { selector: "Profile", env: null }),
  http("no environment and a missing variable", { selector: "Profile", env: null, vars: {} }),
  http("environment left unchosen, sole one adopted", { selector: "Login", env: undefined }),
  http("an unknown environment", { selector: "Login", env: "PROD" }),
  http("url override", { selector: "Profile", url: "https://override.example:9443" }),
  http("tls override on", { selector: "Login", tls: true }),
  http("tls override off on an https url", { selector: "Login", tls: false, vars: { http_url: "https://h.example" } }),
  http(
    "client certificates and a ca",
    {
      selector: "Login",
      tlsCerts: { extraCaCerts: "certs/ca.crt", clientCert: "certs/client.crt", clientKey: "certs/client.key" },
    },
    { files: CERTS },
  ),
  http(
    "insecure and a passphrase",
    {
      selector: "Login",
      tlsCerts: {
        clientCert: "certs/client.crt",
        clientKey: "certs/client-encrypted.key",
        clientPassphrase: "preman-test",
        insecure: true,
      },
    },
    { files: CERTS },
  ),
  http("a missing certificate", { selector: "Login", tlsCerts: { extraCaCerts: "certs/nope.crt" } }),
  http(
    "certificates from preman.yaml",
    { selector: "Login" },
    { files: { ...CERTS, ".postman/preman.yaml": "tls:\n  extraCaCerts: ../certs/ca.crt\n  insecure: true\n" } },
  ),
  http("formdata with a file part", { selector: "Form" }, { files: request("Form", FORM) }),
  http(
    "formdata with an explicit multipart header",
    { selector: "Form" },
    {
      files: request(
        "Form",
        FORM.replace("headers:\n", "headers:\n  Content-Type: multipart/form-data; boundary=mine\n"),
      ),
    },
  ),
  http("formdata with a missing file", { selector: "Form" }, { files: request("Form", FORM.replace("receipt.txt", "gone.txt")) }),
  http("file body", { selector: "Upload" }, { files: request("Upload", FILE_BODY("upload/pixel.png")) }),
  http("file body with a token src", { selector: "Upload", vars: { ...HTTP_VARS, name: "receipt" } }, { files: request("Upload", FILE_BODY("upload/{{name}}.txt")) }),
  http("file body with an empty src", { selector: "Upload" }, { files: request("Upload", FILE_BODY("")) }),
  http(
    "file body outside the working dir",
    { selector: "Upload" },
    { files: request("Upload", FILE_BODY("/etc/hosts")) },
  ),
  http(
    "file body outside the working dir, allowed",
    { selector: "Upload", insecureFileRead: true },
    { files: { ...request("Upload", FILE_BODY("../out/far.txt")), "$OUT/far.txt": "outside\n" } },
  ),
  http(
    "file body from another working dir",
    { selector: "Upload", workingDir: "$ROOT/upload" },
    { files: request("Upload", FILE_BODY("receipt.txt")) },
  ),
  http(
    "quotes, apikey header, disabled header, dynamic-looking unknown",
    { selector: "Quotes", vars: { ...HTTP_VARS, query: "a b", note: "fine", hidden: "h", api_key: "k-1", $guid_free: "g" } },
    { files: request("Quotes", QUOTES) },
  ),
  http(
    "urlencoded and basic auth",
    { selector: "Encoded", vars: { ...HTTP_VARS, user: "ann" } },
    { files: request("Encoded", URLENCODED) },
  ),
  http("graphql", { selector: "Graph", vars: { ...HTTP_VARS, user: "ann" } }, { files: request("Graph", GRAPHQL) }),
  http("inherited collection auth", { selector: "Inherited" }, { files: request("Inherited", INHERITED) }),
  http(
    "globals, environment and local scopes",
    { selector: "Inherited", vars: { http_url: "http://local" } },
    {
      files: {
        ...request("Inherited", INHERITED),
        "postman/globals/workspace.globals.yaml": "name: Globals\nvalues:\n  - key: token\n    value: from-globals\n  - key: http_url\n    value: http://globals\n",
      },
    },
  ),
  http("folder and request scripts", { selector: "Inner" }, { files: FOLDER_SCRIPTS }),
  http("a group selector", { selector: "admin" }),
  http("a folder selector", { selector: "deep" }, { files: { ...FOLDER_SCRIPTS, [`${ADMIN}/deep/Other.request.yaml`]: doc(["name: Other", "url: http://x"]) } }),
  http("an unknown selector", { selector: "Nope" }),
  http("an ambiguous selector", { selector: "login" }),
  http("no selector", {}),
  http("a draft replaces the file", {
    selector: "Login",
    draft: { $kind: "http-request", name: "Login", url: "{{http_url}}/draft", method: "patch", headers: { a: "{{token}}" } },
  }),
  http("a draft of another kind", { selector: "Login", draft: { $kind: "websocket-request", url: "x" } }),
  http("a draft of the wrong shape", { selector: "Login", draft: { $kind: "http-request", url: 3 } }),
  http("an invalid url", { selector: "Login", vars: { http_url: "not a url" } }),
  http("no workspace", { selector: "Login" }, { fixture: null }),
  http(
    "an unsupported auth type",
    { selector: "Inherited" },
    { files: request("Inherited", INHERITED.replace("method: DELETE", "method: DELETE\nauth:\n  type: oauth2")) },
  ),

  grpc("ping, disabled metadata, onMessage script", { selector: "Ping" }),
  grpc("echo", { selector: "payment/Echo" }),
  grpc("descriptor only", { selector: "Descriptor Only" }),
  grpc("deep echo, inherited scripts", { selector: "Deep Echo" }),
  grpc("no environment", { selector: "Ping", env: null, vars: { grpc_url: "localhost:50051" } }),
  grpc("url override with tls", { selector: "Ping", url: "grpcs://secure.example:443" }),
  grpc("tls override on", { selector: "Ping", tls: true }),
  grpc(
    "tls with certificates and insecure",
    {
      selector: "Echo",
      tls: true,
      tlsCerts: { extraCaCerts: "certs/ca.crt", clientCert: "certs/client.crt", clientKey: "certs/client.key", insecure: true },
    },
    { files: CERTS },
  ),
  grpc(
    "plaintext ignores certificates",
    { selector: "Echo", tls: false, tlsCerts: { extraCaCerts: "certs/ca.crt" } },
    { files: CERTS },
  ),
  grpc(
    "tokens in message, metadata and auth",
    { selector: "Tokens", vars: { greeting: "hi 'there'", trace: "t-1", grpc_token: "gt" } },
    { files: GRPC_TOKENS },
  ),
  grpc(
    "a missing proto falls back to nothing",
    { selector: "Tokens", vars: { greeting: "hi", trace: "t", grpc_token: "g" } },
    { files: { ...GRPC_TOKENS, "src/main/proto/echo/echo.proto": null } },
  ),
  grpc("a message that is not json", { selector: "Tokens", vars: { greeting: "\"", trace: "t", grpc_token: "g" } }, { files: GRPC_TOKENS }),
  grpc("an unknown method", { selector: "Ping", draft: { $kind: "grpc-request", name: "Ping", url: "{{grpc_url}}", methodPath: "test.echo.EchoService.Nope", schema: { source: "file", location: "../../../src/main/proto/echo/echo.proto" } } }),
];
