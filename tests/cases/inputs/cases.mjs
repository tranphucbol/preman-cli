// The inputs `rust-anything app record` runs the preman CLI on: `node cases.mjs > cli.jsonl`.
//
// Every case runs in a fresh directory holding copies of the `--fresh` fixtures (`test/fixtures/
// ws`, `http-ws`, `ssl`, `data`, `curl`), plus the `files` a case adds on top. Requests that are
// sent go to the fixture servers in `../servers/` on the fixed ports of `ports.mjs`.
import { PORTS } from "../servers/ports.mjs";

const WS = "test/fixtures/ws";
const HWS = "test/fixtures/http-ws";
const PAYMENT = `${WS}/postman/collections/payment`;
const ADMIN = `${HWS}/postman/collections/admin`;
const SSL = "test/fixtures/ssl";
const HTTP = `http://127.0.0.1:${PORTS.http}`;
const HTTP_VAR = `http_url=${HTTP}`;

/**
 * Pinned in every case so neither the recording nor a replay depends on the machine: the personal
 * environments, the shared proto root and the Postman app data inside the case directory, and
 * one time zone for anything a script formats.
 */
// CI, FORCE_COLOR and NO_COLOR are left unset rather than set empty: Node warns on stderr, with
// its pid, whenever FORCE_COLOR and NO_COLOR are both present, even empty. Record and replay
// must therefore run with none of the three exported; only the colour cases set one.
const BASE_ENV = {
  HOME: "home",
  XDG_CONFIG_HOME: ".xdg",
  PREMAN_SHARED_PROTO_ROOT: ".protos",
  TZ: "UTC",
};

/**
 * The ws fixture's gRPC fallback port moved off 19099 in every case: `test/events.test.ts` relies on
 * nothing listening there, and a fixture server bound to it would break any test run on this
 * machine while letting that run's calls into the recorded effects.
 */
const BASE_FILES = {
  [`${WS}/config/application-local.yml`]: `spring:\n  application:\n    name: fixture-service\ngrpc:\n  port: ${PORTS.grpc}\n`,
};

const cases = [];
const names = new Set();
function add(name, args, extra = {}) {
  if (names.has(name)) throw new Error(`duplicate case ${name}`);
  names.add(name);
  const { env = {}, files, stdin } = extra;
  const entry = { name, args, env: { ...BASE_ENV, ...env }, files: { ...BASE_FILES, ...files } };
  if (stdin !== undefined) entry.stdin = stdin;
  cases.push(entry);
}

const ws = (...args) => [...args, "--dir", WS];
const hws = (...args) => [...args, "--dir", HWS];
const hrun = (selector, ...args) => ["run", selector, "--dir", HWS, "--var", HTTP_VAR, ...args];
const grun = (selector, ...args) => ["run", selector, "--dir", WS, ...args];

const indent = (text, by) =>
  text
    .split("\n")
    .map((line) => (line.length === 0 ? line : `${" ".repeat(by)}${line}`))
    .join("\n");

function scriptsYaml(scripts) {
  if (scripts === undefined || scripts.length === 0) return "";
  return `scripts:\n${scripts
    .map(([type, code]) => `  - type: ${type}\n    language: text/javascript\n    code: |-\n${indent(code, 6)}`)
    .join("\n")}\n`;
}

/** A gRPC request file in the `payment` collection of the gRPC workspace. */
function grpcRequest(name, { method = "Echo", message = '{\n  "text": "hi"\n}', metadata, scripts, extra = "" } = {}) {
  return {
    [`${PAYMENT}/${name}.request.yaml`]:
      `$kind: grpc-request\nname: ${name}\nurl: "{{grpc_url}}"\nmethodPath: test.echo.EchoService.${method}\n` +
      `message:\n  content: |-\n${indent(message, 4)}\n` +
      (metadata === undefined ? "" : `metadata:\n${metadata}\n`) +
      `settings: {}\nschema:\n  source: file\n  location: ../../../src/main/proto/echo/echo.proto\n` +
      scriptsYaml(scripts) +
      extra +
      `order: 99\n`,
  };
}

/** An HTTP request file in the `admin` collection of the HTTP workspace. */
function httpRequest(name, { method = "GET", path = "/echo", body, headers, auth = "auth:\n  type: noauth\n", scripts, extra = "" } = {}) {
  return {
    [`${ADMIN}/${name}.request.yaml`]:
      `$kind: http-request\nname: ${name}\nurl: "{{http_url}}${path}"\nmethod: ${method}\n` +
      (headers === undefined ? "" : `${headers}\n`) +
      (body === undefined ? "" : `${body}\n`) +
      auth +
      scriptsYaml(scripts) +
      extra +
      `order: 99\n`,
  };
}

// ---------------------------------------------------------------------------------------------
// Usage, help, version, argument parsing

add("help-no-args", []);
add("help-long", ["--help"]);
add("help-short", ["-h"]);
add("help-with-command", ["list", "--help"]);
add("help-and-version", ["--help", "--version"]);
add("version", ["--version"]);
add("version-with-command", ["run", "x", "--version"]);
add("command-help-word", ["help"]);
add("command-unknown", ["frobnicate"]);
add("command-unknown-unicode", ["lïst"]);
add("command-empty-string", [""]);
add("flag-unknown-long", ["list", "--nope"]);
add("flag-unknown-short", ["list", "-z"]);
add("flag-unknown-before-command", ["--nope", "list"]);
add("flag-missing-value", ["run", "--env"]);
add("flag-boolean-with-value", ["list", "--tls=yes"]);
add("flag-string-equals-form", ["list", `--dir=${WS}`]);
add("flag-short-cluster", ["list", "-vd", WS]);
add("flag-repeated-string-last-wins", ["list", "--dir", "nowhere", "--dir", WS]);
add("flag-double-dash-command", ["--", "list", "--dir", WS]);
add("flag-color-argv", ["--color", "list"]);
add("flag-no-color-argv", ["--no-color", "list"]);
add("tls-and-plaintext", ["run", "x", "--tls", "--plaintext"]);
add("tls-and-plaintext-help-wins", ["--tls", "--plaintext"]);
add("var-missing-equals", grun("payment/Ping", "--var", "novalue"));
add("var-empty-key", grun("payment/Ping", "--var", "=x"));
add("timeout-not-a-number", grun("payment/Ping", "--timeout", "abc"));
add("timeout-negative", grun("payment/Ping", "--timeout", "-1"));
add("timeout-trailing-garbage", grun("payment/Ping", "--timeout-request", "3abc"));
add("timeout-leading-zero", grun("payment/Ping", "--timeout-request", "0300"));
add("timeout-plus-sign", grun("payment/Ping", "--timeout-request", "+300"));
add("timeout-padded", grun("payment/Ping", "--timeout-request", " 3000 "));
add("timeout-request-zero", grun("payment/Ping", "--timeout-request", "0"));
add("timeout-script-fraction", grun("payment/Ping", "--timeout-script", "1.5"));
add("timeout-legacy-alone-warns", grun("payment/Ping", "--timeout", "5000"));
add("timeout-legacy-with-request", grun("payment/Ping", "--timeout", "0", "--timeout-request", "5000"));
add("timeout-legacy-alone-json-warns", grun("payment/Ping", "--timeout", "5000", "--json"));
add("iteration-count-zero", grun("payment", "-n", "0"));
add("iteration-count-single-request", grun("payment/Ping", "-n", "2"));
add("delay-request-negative", grun("payment", "--delay-request", "-5"));
add("dir-missing", ["list", "--dir", "does/not/exist"]);
add("dir-is-a-file", ["list", "--dir", `${SSL}/ca.crt`]);
add("dir-no-workspace-in-cwd", ["list"]);
add("dir-subdirectory-searches-up", ["list", "--dir", `${PAYMENT}/nested`]);

for (const [name, env, args] of [
  ["color-force-help", { FORCE_COLOR: "1" }, ["--help"]],
  ["color-force-error", { FORCE_COLOR: "1" }, ["frobnicate"]],
  ["color-force-list", { FORCE_COLOR: "1" }, ws("list")],
  ["color-force-lint", { FORCE_COLOR: "1" }, ws("lint")],
  ["color-force-env-show", { FORCE_COLOR: "1" }, ws("env", "show")],
  ["color-force-protos", { FORCE_COLOR: "1" }, ws("protos")],
  ["color-force-run-grpc", { FORCE_COLOR: "1" }, grun("payment/Ping", "-v")],
  ["color-force-run-group", { FORCE_COLOR: "1" }, grun("payment", "--var", "expected_code=NOPE")],
  ["color-force-run-http", { FORCE_COLOR: "1" }, hrun("admin", "-v")],
  ["color-force-warning", { FORCE_COLOR: "1" }, grun("payment/Ping", "--timeout", "5000")],
  ["color-ci", { CI: "true" }, ws("list")],
  ["color-no-color-wins", { CI: "true", NO_COLOR: "1" }, ws("list")],
]) {
  add(name, args, { env });
}

// ---------------------------------------------------------------------------------------------
// list

add("list-grpc", ws("list"));
add("list-grpc-verbose", ws("list", "-v"));
add("list-grpc-json", ws("list", "--json"));
add("list-grpc-json-verbose", ws("list", "--json", "-v"));
add("list-http", hws("list"));
add("list-http-json", hws("list", "--json"));
add("list-extra-positionals-ignored", ws("list", "extra", "words"));
add("list-unicode-names", ws("list"), {
  files: {
    ...grpcRequest("Café ✓ 🚀"),
    [`${PAYMENT}/Ünïcode Folder/.resources/definition.yaml`]: "$kind: collection\nname: Ünïcode Folder\n",
    [`${PAYMENT}/Ünïcode Folder/日本語.request.yaml`]:
      "$kind: http-request\nname: 日本語\nurl: http://127.0.0.1/\nmethod: GET\n",
  },
});
add("list-broken-request-file", ws("list"), {
  files: { [`${PAYMENT}/Broken.request.yaml`]: "$kind: grpc-request\nname: [unclosed\n" },
});
add("list-second-collection", ws("list"), {
  files: {
    [`${WS}/postman/collections/zeta/.resources/definition.yaml`]: "$kind: collection\nname: zeta\n",
    [`${WS}/postman/collections/zeta/Only.request.yaml`]: "$kind: http-request\nname: Only\nurl: http://127.0.0.1/\nmethod: POST\n",
  },
});
add("list-two-environments", ws("list", "--json"), {
  files: { [`${WS}/postman/environments/QC.environment.yaml`]: "name: QC\nvalues:\n  - key: grpc_url\n    value: localhost:1\n" },
});

// ---------------------------------------------------------------------------------------------
// lint

add("lint-grpc", ws("lint"));
add("lint-grpc-strict", ws("lint", "--strict"));
add("lint-grpc-verbose", ws("lint", "-v"));
add("lint-grpc-json", ws("lint", "--json"));
add("lint-http", hws("lint"));
add("lint-http-strict-verbose", hws("lint", "--strict", "-v"));
add("lint-http-json", hws("lint", "--json"));
const LINT_FINDINGS = {
  ...httpRequest("Missing Upload", {
    method: "POST",
    body: "body:\n  type: file\n  file:\n    src: upload/missing.bin",
  }),
  ...httpRequest("Bad Auth", { auth: "auth:\n  type: oauth2\n" }),
  ...httpRequest("Misplaced Body", {
    method: "POST",
    body: "body:\n  type: json\n  urlencoded:\n    - key: a\n      value: b",
  }),
  ...httpRequest("Apikey Query", {
    auth: "auth:\n  type: apikey\n  credentials:\n    key: api_key\n    value: k\n    in: query\n",
  }),
};
add("lint-findings", hws("lint"), { files: LINT_FINDINGS });
add("lint-findings-verbose", hws("lint", "-v"), { files: LINT_FINDINGS });
add("lint-findings-json", hws("lint", "--json"), { files: LINT_FINDINGS });
add("lint-findings-strict", hws("lint", "--strict"), { files: LINT_FINDINGS });
add("lint-no-workspace", ["lint"]);

// ---------------------------------------------------------------------------------------------
// env

add("env-default-show", ws("env"));
add("env-show", ws("env", "show"));
add("env-show-json", ws("env", "show", "--json"));
add("env-show-named", ws("env", "show", "-e", "LOCAL"));
add("env-show-unknown", ws("env", "show", "-e", "NOPE"));
add("env-show-http", hws("env", "show"));
add("env-show-two-envs-unnamed", ws("env", "show"), {
  files: { [`${WS}/postman/environments/QC.environment.yaml`]: "name: QC\nvalues:\n  - key: grpc_url\n    value: localhost:1\n" },
});
add("env-show-no-envs", ws("env", "show"), {
  files: { [`${WS}/postman/environments/LOCAL.environment.yaml`]: "" },
});
add("env-set-existing", ws("env", "set", "greeting", "hi"));
add("env-set-new-key", ws("env", "set", "brand_new", "value"));
add("env-set-joins-words", ws("env", "set", "greeting", "hello", "big", "world"));
add("env-set-unicode", ws("env", "set", "greeting", "Grüße 🚀 \"quoted\" 'single' #hash: colon"));
add("env-set-multiline", ws("env", "set", "greeting", "line one\nline two"));
add("env-set-empty-value", ws("env", "set", "greeting", ""));
add("env-set-json", ws("env", "set", "greeting", "hi", "--json"));
add("env-set-disabled-key", ws("env", "set", "disabled_var", "now-on"));
add("env-set-missing-value", ws("env", "set", "greeting"));
add("env-set-missing-key", ws("env", "set"));
add("env-set-named-unknown", ws("env", "set", "a", "b", "-e", "NOPE"));
// One blank line, not two: the TypeScript re-print folds a run of blank lines into one and the Rust
// splice keeps them as written (docs/migration/DECISIONS.md ADR-013, ADR-040). Both turn CRLF into LF.
add("env-set-crlf-file", ws("env", "set", "greeting", "hi"), {
  files: {
    [`${WS}/postman/environments/LOCAL.environment.yaml`]:
      "# crlf file\r\nname: LOCAL\r\nvalues:\r\n  - key: greeting\r\n    value: hello\r\n\r\n  - key: other # keep me\r\n    value: x\r\n",
  },
});
add("env-unknown-subcommand", ws("env", "frob"));

// ---------------------------------------------------------------------------------------------
// protos

add("protos-show", ws("protos"));
add("protos-show-explicit", ws("protos", "show"));
add("protos-show-json", ws("protos", "--json"));
add("protos-show-http-workspace", hws("protos"));
add("protos-unknown-subcommand", ws("protos", "frob"));
add("protos-link-missing-args", ws("protos", "link"));
add("protos-link-missing-target", ws("protos", "link", "echo"));
add("protos-link-bad-name-slash", ["protos", "link", "a/b", WS]);
add("protos-link-bad-name-dotdot", ["protos", "link", "..", WS]);
add("protos-link-target-missing", ["protos", "link", "echo", "nowhere/at/all"]);
add("protos-link-real-directory", ["protos", "link", "echo", WS], {
  files: { ".protos/echo/README": "a real directory, not a link\n" },
});
add("protos-link-no-workspace", ["protos", "link", "echo", `${WS}/src/main/proto`]);
add("protos-link-no-workspace-json", ["protos", "link", "echo", `${WS}/src/main/proto`, "--json"]);
add("protos-link-in-workspace", ws("protos", "link", "echo", `${WS}/src/main/proto`));
const SHARED_SPEC = {
  [`${WS}/.postman/resources.yaml`]:
    "workspace:\n  id: 11111111-2222-3333-4444-555555555555\nlocalResources:\n  specs:\n" +
    "    - ../src/main/proto/echo/echo.proto\n    - /Users/Shared/postman-protos/zas-spec/proto/a.proto\n",
};
add("protos-show-missing-link", ws("protos"), { files: SHARED_SPEC });
add("protos-show-missing-link-json", ws("protos", "--json"), { files: SHARED_SPEC });

// ---------------------------------------------------------------------------------------------
// import

const CURL_JSON = "curl -X POST 'http://127.0.0.1:47120/echo?from=curl' -H 'content-type: application/json' --data-raw '{\"sku\":\"A-1\",\"qty\":2}'";
const GRPCURL =
  "grpcurl -plaintext -import-path src/main/proto -proto echo/echo.proto -H 'x-team: core' -d '{\"text\":\"hi\"}' localhost:19099 test.echo.EchoService/Echo";
add("import-stdin-dry-run", hws("import", "--dry-run"), { stdin: CURL_JSON });
add("import-stdin-dry-run-json", hws("import", "--dry-run", "--json"), { stdin: CURL_JSON });
add("import-stdin-write", hws("import"), { stdin: CURL_JSON });
add("import-stdin-write-json", hws("import", "--json"), { stdin: CURL_JSON });
add("import-stdin-named", hws("import", "--name", "Create Order"), { stdin: CURL_JSON });
add("import-stdin-into", hws("import", "--into", "admin"), { stdin: CURL_JSON });
add("import-into-unknown", hws("import", "--into", "nope"), { stdin: CURL_JSON });
add("import-several-collections-no-into", ws("import", "--dry-run"), {
  stdin: CURL_JSON,
  files: { [`${WS}/postman/collections/zeta/.resources/definition.yaml`]: "$kind: collection\nname: zeta\n" },
});
add("import-into-folder", ws("import", "--into", "payment/nested", "--dry-run"), { stdin: CURL_JSON });
add("import-name-collision", hws("import", "--name", "Login"), { stdin: CURL_JSON });
add("import-fenced-curl", [...hws("import", "--dry-run"), "--", ...["curl", "-k", "-H", "accept: text/plain", "-d", "a=1", "https://x.example/p?q=1"]]);
add("import-fenced-declared-curl", [...hws("import", "curl", "--dry-run"), "--", "curl", "http://127.0.0.1:47120/echo"]);
add("import-unfenced-flags", ["import", "--dir", HWS, "curl", "-X", "POST", "http://x"]);
add("import-unfenced-words", hws("import", "curl", "http://x"));
add("import-from-file-chrome-mac", hws("import", "--from", "test/fixtures/curl/chrome-mac.txt", "--dry-run"));
add("import-from-file-chrome-windows", hws("import", "--from", "test/fixtures/curl/chrome-windows.txt", "--dry-run"));
add("import-from-file-multipart", hws("import", "--from", "test/fixtures/curl/multipart.txt", "--dry-run", "--json"));
add("import-from-file-grpcurl-proto", ws("import", "--from", "test/fixtures/curl/grpcurl-proto.txt", "--dry-run"));
add("import-from-file-grpcurl-reflection", ws("import", "--from", "test/fixtures/curl/grpcurl-reflection.txt", "--dry-run"));
add("import-from-file-missing", hws("import", "--from", "nope.txt"));
add("import-grpcurl-stdin-write", ws("import"), { stdin: GRPCURL });
add("import-grpcurl-stdin-json", ws("import", "--dry-run", "--json"), { stdin: GRPCURL });
add("import-format-override", hws("import", "--format", "curl", "--dry-run"), { stdin: CURL_JSON });
add("import-format-mismatch", hws("import", "--format", "grpcurl", "--dry-run"), { stdin: CURL_JSON });
add("import-format-unknown", hws("import", "--format", "wget", "--dry-run"), { stdin: CURL_JSON });
add("import-empty-stdin", hws("import"), { stdin: "" });
add("import-garbage-stdin", hws("import", "--dry-run"), { stdin: "hello there\n" });
add("import-curl-multiline-continuations", hws("import", "--dry-run"), {
  stdin: "curl 'http://127.0.0.1:47120/echo' \\\n  -H 'x-a: 1' \\\n  -H 'x-b: 2' \\\n  --compressed -s -v -o out.txt\n",
});
add("import-curl-basic-auth-form", hws("import", "--dry-run"), {
  stdin: "curl -u 'user:pa ss' -F 'note=hi' -F 'file=@upload/receipt.txt' http://127.0.0.1:47120/echo",
});
add("import-curl-unicode", hws("import", "--dry-run"), {
  stdin: "curl 'http://127.0.0.1:47120/echo?q=café' -H 'x-note: ✓ 🚀' --data-raw 'nämé=Ünïcode'",
});
add("import-no-workspace", ["import", "--dry-run"], { stdin: CURL_JSON });

// ---------------------------------------------------------------------------------------------
// copy

add("copy-http", hws("copy", "admin/Profile", "--var", HTTP_VAR));
add("copy-http-json", hws("copy", "admin/Profile", "--var", HTTP_VAR, "--json"));
add("copy-http-no-base-url", hws("copy", "admin/Profile"));
add("copy-http-signed-form", hws("copy", "admin/Signed Form", "--var", HTTP_VAR));
add("copy-http-login-body", hws("copy", "admin/Login", "--var", HTTP_VAR));
add("copy-http-url-override", hws("copy", "admin/Profile", "--var", HTTP_VAR, "--url", "https://api.example.test:8443"));
add("copy-http-insecure-certs", hws("copy", "admin/Profile", "--var", HTTP_VAR, "-k", "--ssl-extra-ca-certs", `${SSL}/ca.crt`, "--ssl-client-cert", `${SSL}/client.crt`, "--ssl-client-key", `${SSL}/client.key`));
add("copy-http-shell-quoting", hws("copy", "admin/Quoting", "--var", HTTP_VAR), {
  files: httpRequest("Quoting", {
    method: "POST",
    path: "/echo?a=it's&b=$HOME",
    headers: "headers:\n  x-quote: \"it's a \\\"test\\\" $(rm -rf) `tick`\"",
    body: "body:\n  type: text\n  content: |-\n    line 'one'\n    line \"two\" ✓",
  }),
});
add("copy-http-formdata-file", hws("copy", "admin/Upload", "--var", HTTP_VAR), {
  files: httpRequest("Upload", {
    method: "POST",
    body: "body:\n  type: formdata\n  formdata:\n    - key: note\n      value: hi\n    - key: receipt\n      type: file\n      src: upload/receipt.txt",
  }),
});
add("copy-grpc", ws("copy", "payment/Ping"));
add("copy-grpc-json", ws("copy", "payment/Ping", "--json"));
add("copy-grpc-dynamic", ws("copy", "payment/Echo"));
add("copy-grpc-tls", ws("copy", "payment/Ping", "--url", "localhost:47110", "--tls", "--ssl-extra-ca-certs", `${SSL}/ca.crt`));
add("copy-grpc-descriptor-only", ws("copy", "payment/Descriptor Only"));
add("copy-group", hws("copy", "admin", "--var", HTTP_VAR));
add("copy-unknown", hws("copy", "admin/Nope"));
add("copy-no-selector", hws("copy"));
add("copy-websocket", ws("copy", "payment/Legacy Http"));

// ---------------------------------------------------------------------------------------------
// run: gRPC against the plaintext server the workspace config names

add("run-grpc-ping", grun("payment/Ping"));
add("run-grpc-ping-verbose", grun("payment/Ping", "-v"));
add("run-grpc-ping-json", grun("payment/Ping", "--json"));
add("run-grpc-ping-reporter-json", grun("payment/Ping", "-r", "json"));
add("run-grpc-ping-junit", grun("payment/Ping", "-r", "junit"));
add("run-grpc-ping-cli-junit-export", grun("payment/Ping", "-r", "cli,junit", "--reporter-junit-export", "junit.xml"));
add("run-grpc-ping-json-export", grun("payment/Ping", "--reporter-json-export", "report.json"));
add("run-grpc-ping-both-exports", grun("payment/Ping", "-r", "cli", "-r", "json", "-r", "junit", "--reporter-json-export", "out/r.json", "--reporter-junit-export", "out/j.xml"));
add("run-grpc-json-and-cli-stdout", grun("payment/Ping", "--json", "-r", "cli"));
add("run-grpc-reporter-unknown", grun("payment/Ping", "-r", "html"));
add("run-grpc-export-unwritable", grun("payment/Ping", "--reporter-json-export", "test/fixtures/ws/.postman/resources.yaml/r.json"));
add("run-grpc-export-is-directory", grun("payment/Ping", "--reporter-json-export", WS));
add("run-grpc-echo", grun("payment/Echo"));
add("run-grpc-echo-verbose", grun("payment/Echo", "-v"));
add("run-grpc-echo-json", grun("payment/Echo", "--json"));
add("run-grpc-echo-no-save", grun("payment/Echo", "--no-save"));
add("run-grpc-business-fail", grun("payment/Echo", "--var", "mode=BUSINESS_FAIL"));
add("run-grpc-business-fail-json", grun("payment/Echo", "--var", "mode=BUSINESS_FAIL", "--json"));
add("run-grpc-transport-fail", grun("payment/Echo", "--var", "mode=TRANSPORT_FAIL"));
add("run-grpc-transport-fail-verbose", grun("payment/Echo", "--var", "mode=TRANSPORT_FAIL", "-v"));
add("run-grpc-transport-fail-json", grun("payment/Echo", "--var", "mode=TRANSPORT_FAIL", "--json"));
add("run-grpc-test-fail", grun("payment/Echo", "--var", "expected_code=NOPE"));
add("run-grpc-test-fail-junit", grun("payment/Echo", "--var", "expected_code=NOPE", "-r", "junit"));
add("run-grpc-business-and-test-fail", grun("payment/Echo", "--var", "mode=BUSINESS_FAIL", "--var", "expected_code=NOPE"));
add("run-grpc-var-precedence", grun("payment/Ping", "--var", "greeting=from-cli", "--var", "a=b=c", "-v"));
add("run-grpc-nested", grun("payment/nested/Deep Echo", "-v"));
add("run-grpc-nested-by-name", grun("Deep Echo"));
add("run-grpc-folder", grun("payment/nested"));
add("run-grpc-collection", grun("payment"));
add("run-grpc-collection-verbose", grun("payment", "-v"));
add("run-grpc-collection-json", grun("payment", "--json"));
add("run-grpc-collection-junit", grun("payment", "-r", "junit"));
add("run-grpc-collection-test-fail", grun("payment", "--var", "expected_code=NOPE"));
add("run-grpc-collection-bail", grun("payment", "--bail", "--var", "mode=BUSINESS_FAIL"));
add("run-grpc-collection-business", grun("payment", "--var", "mode=BUSINESS_FAIL"));
add("run-grpc-collection-transport", grun("payment", "--var", "mode=TRANSPORT_FAIL", "--no-save"));
add("run-grpc-folder-iterations", grun("payment/nested", "-n", "2"));
add("run-grpc-folder-iteration-csv", grun("payment/nested", "--iteration-data", "test/fixtures/data/users.csv"));
add("run-grpc-folder-iteration-json", grun("payment/nested", "--iteration-data", "test/fixtures/data/users.json", "--json"));
add("run-grpc-folder-iteration-count-over-data", grun("payment/nested", "-n", "3", "--iteration-data", "test/fixtures/data/users.json"));
add("run-grpc-folder-iteration-empty-csv", grun("payment/nested", "--iteration-data", "test/fixtures/data/empty.csv"));
add("run-grpc-folder-iteration-not-array", grun("payment/nested", "--iteration-data", "test/fixtures/data/not-an-array.json"));
add("run-grpc-folder-iteration-missing", grun("payment/nested", "--iteration-data", "test/fixtures/data/nope.csv"));
add("run-grpc-folder-delay", grun("payment/nested", "-n", "2", "--delay-request", "20"));
add("run-grpc-unknown-selector", grun("payment/Nope"));
add("run-grpc-no-selector", ["run", "--dir", WS]);
add("run-grpc-unknown-env", grun("payment/Ping", "-e", "NOPE"));
add("run-grpc-unsupported-kind", grun("payment/Legacy Http"));
add("run-grpc-descriptor-only", grun("payment/Descriptor Only"));
add("run-grpc-descriptor-flag", grun("payment/Ping", "--descriptor"));
add("run-grpc-url-override", grun("payment/Ping", "--url", `127.0.0.1:${PORTS.grpc}`, "-v"));
add("run-grpc-unreachable", grun("payment/Ping", "--url", `localhost:${PORTS.closed}`));
add("run-grpc-unreachable-json", grun("payment/Ping", "--url", `localhost:${PORTS.closed}`, "--json"));
add("run-grpc-bad-url", grun("payment/Ping", "--url", "::::"));
add("run-grpc-plaintext-flag", grun("payment/Ping", "--plaintext"));
add("run-grpc-tls-to-plaintext-server", grun("payment/Ping", "--tls"));
add("run-grpc-tls-private-ca", grun("payment/Ping", "--url", `localhost:${PORTS.grpcTls}`, "--tls", "--ssl-extra-ca-certs", `${SSL}/ca.crt`, "-v"));
add("run-grpc-tls-no-ca", grun("payment/Ping", "--url", `localhost:${PORTS.grpcTls}`, "--tls"));
add("run-grpc-tls-insecure", grun("payment/Ping", "--url", `localhost:${PORTS.grpcTls}`, "--tls", "-k"));
add("run-grpc-tls-wrong-host", grun("payment/Ping", "--url", `localhost:${PORTS.grpcWrongHost}`, "--tls", "--ssl-extra-ca-certs", `${SSL}/ca.crt`));
add("run-grpc-tls-other-ca", grun("payment/Ping", "--url", `localhost:${PORTS.grpcTls}`, "--tls", "--ssl-extra-ca-certs", `${SSL}/other-ca.crt`));
add("run-grpc-mtls", grun("payment/Ping", "--url", `localhost:${PORTS.grpcMtls}`, "--tls", "--ssl-extra-ca-certs", `${SSL}/ca.crt`, "--ssl-client-cert", `${SSL}/client.crt`, "--ssl-client-key", `${SSL}/client.key`));
add("run-grpc-mtls-combined-pem", grun("payment/Ping", "--url", `localhost:${PORTS.grpcMtls}`, "--tls", "--ssl-extra-ca-certs", `${SSL}/ca.crt`, "--ssl-client-cert", `${SSL}/client-combined.pem`));
add("run-grpc-mtls-encrypted-key", grun("payment/Ping", "--url", `localhost:${PORTS.grpcMtls}`, "--tls", "--ssl-extra-ca-certs", `${SSL}/ca.crt`, "--ssl-client-cert", `${SSL}/client.crt`, "--ssl-client-key", `${SSL}/client-encrypted.key`, "--ssl-client-passphrase", "preman-test"));
add("run-grpc-mtls-wrong-passphrase", grun("payment/Ping", "--url", `localhost:${PORTS.grpcMtls}`, "--tls", "--ssl-extra-ca-certs", `${SSL}/ca.crt`, "--ssl-client-cert", `${SSL}/client.crt`, "--ssl-client-key", `${SSL}/client-encrypted.key`, "--ssl-client-passphrase", "wrong"));
add("run-grpc-mtls-no-client-cert", grun("payment/Ping", "--url", `localhost:${PORTS.grpcMtls}`, "--tls", "--ssl-extra-ca-certs", `${SSL}/ca.crt`));
add("run-grpc-cert-missing-file", grun("payment/Ping", "--tls", "--ssl-extra-ca-certs", "nope.crt"));
add("run-grpc-key-without-cert", grun("payment/Ping", "--tls", "--ssl-client-key", `${SSL}/client.key`));
add("run-grpc-tls-from-config", grun("payment/Ping", "--url", `localhost:${PORTS.grpcTls}`, "--tls"), {
  files: { [`${WS}/.postman/preman.yaml`]: "tls:\n  extraCaCerts: ../../ssl/ca.crt\n" },
});
add("run-grpc-config-invalid", grun("payment/Ping"), {
  files: { [`${WS}/.postman/preman.yaml`]: "tls: [1, 2\n" },
});
add("run-grpc-deadline", grun("payment/Slow", "--timeout-request", "200"), {
  files: grpcRequest("Slow", { metadata: "  - key: x-sleep-ms\n    value: \"1500\"" }),
});
add("run-grpc-run-budget", grun("payment", "--timeout", "1", "--timeout-request", "5000", "--delay-request", "300"));
add("run-grpc-metadata-forms", grun("payment/Meta", "-v"), {
  files: grpcRequest("Meta", {
    metadata: "  x-map-a: \"{{greeting}}\"\n  x-map-b: two",
    scripts: [["beforeInvoke", 'pm.request.metadata.add({ key: "x-dup", value: "1" });\npm.request.metadata.add({ key: "x-dup", value: "2" });']],
  }),
});
add("run-grpc-auth-bearer", grun("payment/Auth", "-v"), {
  files: grpcRequest("Auth", { extra: "auth:\n  type: bearer\n  credentials:\n    token: tok-{{greeting}}\n" }),
});
add("run-grpc-auth-basic", grun("payment/Auth"), {
  files: grpcRequest("Auth", { extra: "auth:\n  type: basic\n  credentials:\n    - key: username\n      value: üser\n    - key: password\n      value: p:ss\n" }),
});
add("run-grpc-auth-apikey-query", grun("payment/Auth"), {
  files: grpcRequest("Auth", { extra: "auth:\n  type: apikey\n  credentials:\n    key: api_key\n    value: k\n    in: query\n" }),
});
add("run-grpc-auth-apikey-header", grun("payment/Auth"), {
  files: grpcRequest("Auth", { extra: "auth:\n  type: apikey\n  credentials:\n    key: X-Api-Key\n    value: k\n" }),
});
add("run-grpc-auth-unsupported", grun("payment/Auth"), {
  files: grpcRequest("Auth", { extra: "auth:\n  type: hawk\n" }),
});
add("run-grpc-script-edits", grun("payment/Scripted", "-v"), {
  files: grpcRequest("Scripted", {
    scripts: [
      [
        "beforeInvoke",
        'const m = JSON.parse(pm.request.body.raw);\nm.text = "edited by " + pm.variables.get("nested_token");\npm.request.body.raw = JSON.stringify(m);\nconsole.log("info", 1, { a: [1, 2] }, null, undefined);\nconsole.warn("careful");\nconsole.error("bad");\npm.variables.set("local_only", "x");',
      ],
      ["afterResponse", 'pm.test("echoed edit", () => pm.expect(pm.response.messages.idx(0).data.echoed).to.include("edited"));\nconsole.log(pm.response.code, pm.response.status);'],
    ],
  }),
});
add("run-grpc-script-method-switch", grun("payment/Scripted", "-v"), {
  files: grpcRequest("Scripted", { scripts: [["beforeInvoke", 'pm.request.methodPath = "test.echo.EchoService.Ping";']] }),
});
add("run-grpc-script-invalid-json", grun("payment/Scripted"), {
  files: grpcRequest("Scripted", { scripts: [["beforeInvoke", 'pm.request.body.raw = "{not json";']] }),
});
add("run-grpc-script-throws-before", grun("payment/Scripted"), {
  files: grpcRequest("Scripted", { scripts: [["beforeInvoke", 'throw new Error("boom before");']] }),
});
add("run-grpc-script-throws-after", grun("payment/Scripted"), {
  files: grpcRequest("Scripted", { scripts: [["afterResponse", 'pm.environment.set("after", "saved");\nthrow new TypeError("boom after");']] }),
});
add("run-grpc-script-syntax-error", grun("payment/Scripted"), {
  files: grpcRequest("Scripted", { scripts: [["beforeInvoke", "const = ;"]] }),
});
add("run-grpc-script-timeout", grun("payment/Scripted", "--timeout-script", "100"), {
  files: grpcRequest("Scripted", { scripts: [["beforeInvoke", "for (;;) {}"]] }),
});
add("run-grpc-script-eval-denied", grun("payment/Scripted"), {
  files: grpcRequest("Scripted", { scripts: [["beforeInvoke", 'eval("1 + 1");']] }),
});
add("run-grpc-script-eval-allowed", grun("payment/Scripted", "--safe-eval", "-v"), {
  files: grpcRequest("Scripted", { scripts: [["beforeInvoke", 'console.log(eval("1 + 1"));']] }),
});
add("run-grpc-script-eval-config", grun("payment/Scripted", "-v"), {
  files: {
    ...grpcRequest("Scripted", { scripts: [["beforeInvoke", 'console.log(eval("2 * 21"));']] }),
    [`${WS}/.postman/preman.yaml`]: "safeEval: true\n",
  },
});
add("run-grpc-script-modules", grun("payment/Scripted", "-v"), {
  files: grpcRequest("Scripted", {
    scripts: [
      [
        "beforeInvoke",
        [
          'const _ = require("lodash");',
          'const moment = require("moment");',
          'const CryptoJS = require("crypto-js");',
          'const cheerio = require("cheerio");',
          'const xml2js = require("xml2js");',
          'const tv4 = require("tv4");',
          'const Ajv = require("ajv");',
          'const uuid = require("uuid");',
          'const atob = require("atob");',
          'const btoa = require("btoa");',
          'const { parse } = require("csv-parse/sync");',
          'console.log(_.chunk([1, 2, 3, 4, 5], 2));',
          'console.log(moment.utc("2024-02-29T10:00:00Z").add(1, "year").format("YYYY-MM-DD dddd"));',
          'console.log(CryptoJS.SHA256("preman").toString(), CryptoJS.enc.Base64.stringify(CryptoJS.enc.Utf8.parse("hé")));',
          'console.log(cheerio.load("<p class=a>hi <b>there</b></p>")("p").text());',
          'xml2js.parseString("<a x=\\"1\\"><b>2</b></a>", (e, r) => console.log(JSON.stringify(r)));',
          'console.log(tv4.validate({ a: 1 }, { type: "object", properties: { a: { type: "string" } } }), tv4.error && tv4.error.message);',
          'const ajv = new Ajv(); console.log(ajv.validate({ type: "integer" }, 1.5), JSON.stringify(ajv.errors));',
          'console.log(uuid.validate("6ba7b810-9dad-11d1-80b4-00c04fd430c8"), uuid.v5("preman", uuid.v5.DNS));',
          'console.log(atob(btoa("ok?")), parse("a,b\\n1,2", { columns: true }));',
          'console.log([1] instanceof Array, typeof structuredClone, JSON.stringify({ n: 1e21, m: -0, u: undefined }));',
          'console.log((1234567.891).toFixed(2), (-7) % 3, Math.round(-2.5), 0.1 + 0.2, 2 ** 53 + 1);',
        ].join("\n"),
      ],
    ],
  }),
});
add("run-grpc-script-require-unknown", grun("payment/Scripted"), {
  files: grpcRequest("Scripted", { scripts: [["beforeInvoke", 'require("fs");']] }),
});
// Unseeded values differ on every run, so this case asserts their shape in a script instead of
// printing them; the seeded case below records actual values.
const DYNAMIC_SHAPES = [
  "const shapes = {",
  '  "$randomFirstName": /^\\S+/,',
  '  "$randomInt": /^\\d{1,4}$/,',
  '  "$timestamp": /^\\d{10}$/,',
  '  "$isoTimestamp": /^\\d{4}-\\d\\d-\\d\\dT\\d\\d:\\d\\d:\\d\\d\\.\\d{3}Z$/,',
  '  "$randomUUID": /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/,',
  '  "$guid": /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/,',
  '  "$randomBoolean": /^(true|false)$/,',
  "};",
  "for (const [token, shape] of Object.entries(shapes)) {",
  '  pm.test(token, () => pm.expect(pm.variables.replaceIn("{{" + token + "}}")).to.match(shape));',
  "}",
].join("\n");
add("run-grpc-dynamic-vars", grun("payment/Dynamic", "-v"), {
  files: grpcRequest("Dynamic", { scripts: [["afterResponse", DYNAMIC_SHAPES]] }),
});
add("run-grpc-dynamic-vars-seeded", grun("payment/Dynamic", "-v"), {
  env: { PREMAN_FAKER_SEED: "42" },
  files: grpcRequest("Dynamic", {
    message: '{\n  "text": "{{$randomFirstName}} {{$randomLastName}} {{$randomEmail}} {{$randomCity}} {{$randomInt}}"\n}',
  }),
});
add("run-grpc-unresolved-token", grun("payment/Dynamic"), {
  files: grpcRequest("Dynamic", { message: '{\n  "text": "{{never_defined}}"\n}' }),
});
add("run-grpc-unknown-method", grun("payment/Dynamic"), {
  files: grpcRequest("Dynamic", { method: "Nope" }),
});
add("run-grpc-unknown-field", grun("payment/Dynamic"), {
  files: grpcRequest("Dynamic", { message: '{\n  "text": "x",\n  "no_such_field": 1\n}' }),
});
add("run-grpc-wrong-type", grun("payment/Dynamic"), {
  files: grpcRequest("Dynamic", { message: '{\n  "amount": "not a number"\n}' }),
});
add("run-grpc-message-comments", grun("payment/Dynamic", "-v"), {
  files: grpcRequest("Dynamic", { message: '{\n  // a line comment\n  "text": "with /* not a comment */ inside", /* block */\n  "amount": 12\n}' }),
});
add("run-grpc-streaming-method", grun("payment/Stream"), {
  files: {
    [`${PAYMENT}/Stream.request.yaml`]:
      '$kind: grpc-request\nname: Stream\nurl: "{{grpc_url}}"\nmethodPath: test.echo.StreamService.Download\nmessage:\n  content: \'{"text": "x"}\'\nschema:\n  source: file\n  location: ../../../src/main/proto/echo/streaming.proto\norder: 99\n',
  },
});
add("run-grpc-missing-proto", grun("payment/Dynamic"), {
  files: {
    [`${PAYMENT}/Dynamic.request.yaml`]:
      '$kind: grpc-request\nname: Dynamic\nurl: "{{grpc_url}}"\nmethodPath: test.echo.EchoService.Echo\nmessage:\n  content: "{}"\nschema:\n  source: file\n  location: ./nope.proto\norder: 99\n',
  },
});
add("run-grpc-group-scripts-order", grun("payment/nested/Deep Echo", "-v"), {
  files: {
    [`${PAYMENT}/nested/.resources/definition.yaml`]:
      "$kind: collection\nname: nested\nscripts:\n  - type: grpc:beforeInvoke\n    code: console.log(\"folder before\");\n  - type: grpc:afterResponse\n    code: console.log(\"folder after\");\n  - type: beforeInvoke\n    code: console.log(\"unprefixed\");\n  - type: grpc:onLunarEclipse\n    code: console.log(\"never\");\n",
  },
});
add("run-grpc-group-script-throws", grun("payment"), {
  files: {
    [`${PAYMENT}/nested/.resources/definition.yaml`]: '$kind: collection\nname: nested\nscripts:\n  - type: grpc:beforeInvoke\n    code: throw new Error("folder exploded");\n',
  },
});
add("run-grpc-collection-variables", grun("payment/Ping", "-v"), {
  files: {
    [`${PAYMENT}/.resources/definition.yaml`]:
      '$kind: collection\nname: payment\nvariables:\n  - key: greeting\n    value: from-collection\n  - key: off\n    value: x\n    disabled: true\nscripts:\n  - type: grpc:beforeInvoke\n    code: console.log(pm.collectionVariables.get("greeting"), pm.variables.get("greeting"));\n',
  },
});
add("run-grpc-no-environment", grun("payment/Ping"), {
  files: { [`${WS}/postman/environments/LOCAL.environment.yaml`]: "" },
});
add("run-grpc-env-file-invalid", grun("payment/Ping"), {
  files: { [`${WS}/postman/environments/LOCAL.environment.yaml`]: "name: LOCAL\nvalues: nope\n" },
});
add("run-grpc-request-file-invalid", grun("payment/Broken"), {
  files: { [`${PAYMENT}/Broken.request.yaml`]: "$kind: grpc-request\nname: Broken\nmethodPath: 12\n" },
});

// ---------------------------------------------------------------------------------------------
// run: HTTP

for (const request of ["Login", "Profile", "Denied", "Echo Get Body", "Squeezed", "Round And Round", "Side Login", "Callback Login", "Signed Form"]) {
  const slug = request.toLowerCase().replaceAll(" ", "-");
  add(`run-http-${slug}`, hrun(`admin/${request}`));
  add(`run-http-${slug}-verbose`, hrun(`admin/${request}`, "-v"));
  add(`run-http-${slug}-json`, hrun(`admin/${request}`, "--json"));
}
add("run-http-collection", hrun("admin"));
add("run-http-collection-verbose", hrun("admin", "-v"));
add("run-http-collection-json", hrun("admin", "--json"));
add("run-http-collection-junit", hrun("admin", "-r", "junit"));
add("run-http-collection-bail", hrun("admin", "--bail"));
add("run-http-collection-no-save", hrun("admin", "--no-save"));
add("run-http-no-base-url", hws("run", "admin/Login"));
add("run-http-url-override", hrun("admin/Echo Get Body", "--url", `http://localhost:${PORTS.http}`, "-v"));
add("run-http-url-override-with-path", hrun("admin/Echo Get Body", "--url", `http://localhost:${PORTS.http}/ignored?x=1`));
add("run-http-tls-flag-on-plain", hrun("admin/Echo Get Body", "--tls"));
add("run-http-plaintext-flag", hrun("admin/Echo Get Body", "--plaintext", "--url", `https://localhost:${PORTS.http}`));
add("run-http-unreachable", hws("run", "admin/Echo Get Body", "--var", `http_url=http://127.0.0.1:${PORTS.closed}`));
add("run-http-unreachable-json", hws("run", "admin/Echo Get Body", "--var", `http_url=http://127.0.0.1:${PORTS.closed}`, "--json"));
add("run-http-bad-url", hws("run", "admin/Echo Get Body", "--var", "http_url=not a url"));
const HTTPS = (port) => `https://localhost:${port}`;
add("run-https-private-ca", hrun("admin/Echo Get Body", "--url", HTTPS(PORTS.https), "--ssl-extra-ca-certs", `${SSL}/ca.crt`, "-v"));
add("run-https-no-ca", hrun("admin/Echo Get Body", "--url", HTTPS(PORTS.https)));
add("run-https-insecure", hrun("admin/Echo Get Body", "--url", HTTPS(PORTS.https), "-k"));
add("run-https-wrong-host", hrun("admin/Echo Get Body", "--url", HTTPS(PORTS.httpsWrongHost), "--ssl-extra-ca-certs", `${SSL}/ca.crt`));
add("run-https-mtls", hrun("admin/Echo Get Body", "--url", HTTPS(PORTS.httpsMtls), "--ssl-extra-ca-certs", `${SSL}/ca.crt`, "--ssl-client-cert", `${SSL}/client.crt`, "--ssl-client-key", `${SSL}/client.key`, "--json"));
add("run-https-mtls-no-client-cert", hrun("admin/Echo Get Body", "--url", HTTPS(PORTS.httpsMtls), "--ssl-extra-ca-certs", `${SSL}/ca.crt`));
add("run-https-tls-flag", hrun("admin/Echo Get Body", "--url", `http://localhost:${PORTS.https}`, "--tls", "-k"));

const ROUTES = [
  ["text", "/text"],
  ["latin1", "/latin1"],
  ["html", "/html"],
  ["xml", "/xml"],
  ["binary", "/binary"],
  ["large", "/large"],
  ["headers", "/headers"],
  ["json-bigint", "/json-bigint"],
  ["not-json", "/not-json"],
  ["sse", "/sse"],
  ["empty-204", "/empty"],
  ["deflate", "/deflate"],
  ["brotli", "/br"],
  ["status-500", "/status/500"],
  ["status-404-route", "/no/such/route"],
  ["status-302-no-location", "/status/302"],
  ["redirect-303", "/redirect-echo"],
  ["connection-reset", "/reset-connection"],
];
for (const [slug, path] of ROUTES) {
  const files = httpRequest("Route", { path });
  add(`run-http-route-${slug}`, hrun("admin/Route"), { files });
  add(`run-http-route-${slug}-verbose`, hrun("admin/Route", "-v"), { files });
  add(`run-http-route-${slug}-json`, hrun("admin/Route", "--json"), { files });
}
add("run-http-timeout-request", hrun("admin/Route", "--timeout-request", "200"), { files: httpRequest("Route", { path: "/slow?ms=1500" }) });
add("run-http-timeout-request-json", hrun("admin/Route", "--timeout-request", "200", "--json"), { files: httpRequest("Route", { path: "/slow?ms=1500" }) });
add("run-http-methods", hrun("admin/Route", "-v"), { files: httpRequest("Route", { method: "PATCH", path: "/echo?x=1&x=2&e=%C3%A9" }) });
add("run-http-method-head", hrun("admin/Route", "-v"), { files: httpRequest("Route", { method: "HEAD", path: "/echo" }) });
add("run-http-method-unsupported", hrun("admin/Route"), { files: httpRequest("Route", { method: "BREW", path: "/echo" }) });
const BODY_KINDS = [
  ["formdata", "body:\n  type: formdata\n  formdata:\n    - key: note\n      value: '{{token}}'\n    - key: receipt\n      type: file\n      src: upload/receipt.txt"],
  ["file", "body:\n  type: file\n  file:\n    src: upload/pixel.png"],
  ["urlencoded", "body:\n  type: urlencoded\n  urlencoded:\n    - key: note\n      value: a+b/c=\n    - key: ünï\n      value: ✓ 🚀"],
  ["graphql", "body:\n  type: graphql\n  graphql:\n    query: 'query Receipt($id: Int!) { receipt(id: $id) { id } }'\n    variables: '{\"id\":7}'"],
  ["json-comments", "body:\n  type: json\n  content: |-\n    {\n      // comment\n      \"a\": \"{{token}}\", /* more */\n      \"url\": \"http://x/*y*/\"\n    }"],
  ["text-unicode", "body:\n  type: text\n  content: 'Grüße ✓ 🚀 \"q\"'"],
  ["missing-upload", "body:\n  type: formdata\n  formdata:\n    - key: receipt\n      type: file\n      src: missing.pdf"],
  ["outside-working-dir", "body:\n  type: file\n  file:\n    src: ../../ssl/ca.crt"],
];
for (const [slug, body] of BODY_KINDS) {
  const files = httpRequest("Body", { method: "POST", body });
  add(`run-http-body-${slug}`, hrun("admin/Body", "--var", "token=uploaded"), { files });
  add(`run-http-body-${slug}-json`, hrun("admin/Body", "--var", "token=uploaded", "--json"), { files });
}
add("run-http-body-outside-insecure-read", hrun("admin/Body", "--insecure-file-read"), {
  files: httpRequest("Body", { method: "POST", body: "body:\n  type: file\n  file:\n    src: ../../ssl/ca.crt" }),
});
add("run-http-body-working-dir", hrun("admin/Body", "--working-dir", `${HWS}/upload`), {
  files: httpRequest("Body", { method: "POST", body: "body:\n  type: file\n  file:\n    src: receipt.txt" }),
});
add("run-http-body-redirect-307", hrun("admin/Body", "-v"), {
  files: httpRequest("Body", { method: "POST", path: "/redirect-preserve", body: "body:\n  type: file\n  file:\n    src: upload/pixel.png" }),
});
const AUTHS = [
  ["bearer", "auth:\n  type: bearer\n  credentials:\n    token: '{{token}}'\n"],
  ["bearer-empty", "auth:\n  type: bearer\n  credentials:\n    token: ''\n"],
  ["basic", "auth:\n  type: basic\n  credentials:\n    username: üser\n    password: p:ss\n"],
  ["apikey-header", "auth:\n  type: apikey\n  credentials:\n    key: X-Api-Key\n    value: k-1\n"],
  ["apikey-query", "auth:\n  type: apikey\n  credentials:\n    key: api key\n    value: k&1\n    in: query\n"],
  ["unsupported", "auth:\n  type: digest\n"],
  ["inherited", ""],
];
for (const [slug, auth] of AUTHS) {
  add(`run-http-auth-${slug}`, hrun("admin/Authed", "--var", "token=tok-1", "--json"), { files: httpRequest("Authed", { auth }) });
}
add("run-http-scripts-request-edits", hrun("admin/Scripted", "-v"), {
  files: httpRequest("Scripted", {
    method: "POST",
    headers: "headers:\n  - key: x-stamp\n    value: \"{{stamp}}\"",
    body: "body:\n  type: text\n  content: '{\"stamp\": \"{{stamp}}\"}'",
    scripts: [
      [
        "beforeRequest",
        'pm.environment.set("stamp", "set-by-the-script");\npm.request.headers.upsert("X-Added", "yes");\npm.request.url.query.add("added", "1");\nconsole.log(pm.request.method, String(pm.request.url));',
      ],
      [
        "afterResponse",
        'const b = pm.response.json();\npm.test("status", () => pm.response.to.have.status(200));\npm.test("fails on purpose", () => pm.expect(b.method).to.equal("GET"));\nconsole.log(pm.response.code, pm.response.headers.get("content-type"), pm.response.responseTime >= 0);',
      ],
    ],
  }),
});
add("run-http-scripts-content-type", hrun("admin/Scripted", "-v"), {
  files: httpRequest("Scripted", {
    method: "POST",
    body: "body:\n  type: json\n  content: '{\"a\":1}'",
    scripts: [["beforeRequest", 'pm.request.headers.upsert("Content-Type", "application/vnd.custom+json");']],
  }),
});
add("run-http-scripts-url-rewrite", hrun("admin/Scripted"), {
  files: httpRequest("Scripted", { path: "/boom", scripts: [["beforeRequest", 'pm.request.url = pm.variables.get("http_url") + "/echo?rewritten=true";']] }),
});
add("run-http-scripts-bad-method", hrun("admin/Scripted"), {
  files: httpRequest("Scripted", { scripts: [["beforeRequest", 'pm.request.method = "FROB";']] }),
});
add("run-http-scripts-send-request-error", hrun("admin/Scripted"), {
  files: httpRequest("Scripted", {
    scripts: [["beforeRequest", `await pm.sendRequest("http://127.0.0.1:${PORTS.closed}/x");`]],
  }),
});
add("run-http-scripts-cookies", hrun("admin", "-v"), {
  files: httpRequest("Scripted", {
    path: "/headers",
    scripts: [["afterResponse", 'console.log(pm.cookies.get("a"), pm.cookies.get("b"), pm.response.headers.all().length);\npm.test("multi", () => pm.expect(pm.response.headers.get("x-multi")).to.be.a("string"));']],
  }),
});
add("run-http-scripts-html-xml", hrun("admin/Scripted", "-v"), {
  files: httpRequest("Scripted", {
    path: "/html",
    scripts: [["afterResponse", 'const $ = cheerio.load(pm.response.text());\nconsole.log($("#t").text(), xml2Json("<a><b>1</b></a>"));\npm.test("title", () => pm.expect($("title").text()).to.equal("Fixture"));']],
  }),
});
add("run-http-group-auth-and-scripts", hrun("admin/Bare", "-v", "--var", "token=tok-1"), {
  files: {
    [`${ADMIN}/Bare.request.yaml`]: '$kind: http-request\nname: Bare\nurl: "{{http_url}}/echo"\nmethod: GET\norder: 99\n',
  },
});

// ---------------------------------------------------------------------------------------------
// migrate: only the paths that never reach Postman's cloud

const appData = (contents) => ({
  "home/Library/Application Support/Postman/DevToolsActivePort": contents,
  "home/.config/Postman/DevToolsActivePort": contents,
});
add("migrate-needs-workspace", ["migrate"]);
add("migrate-needs-out", ["migrate", "--workspace", "Payment Core"]);
add("migrate-list-not-running", ["migrate", "--list"]);
add("migrate-not-running", ["migrate", "--workspace", "Payment Core", "--out", "out"]);
add("migrate-list-bad-port-file", ["migrate", "--list"], { files: appData("not-a-port\n/devtools/browser/x\n") });
add("migrate-list-unreachable", ["migrate", "--list"], { files: appData(`${PORTS.closed}\n/devtools/browser/x\n`) });
add("migrate-list-status-500", ["migrate", "--list"], { files: appData(`${PORTS.cdpStatus500}\n/devtools/browser/x\n`) });
add("migrate-list-no-window", ["migrate", "--list"], { files: appData(`${PORTS.cdpNoWindow}\n/devtools/browser/x\n`) });
add("migrate-list-signed-out", ["migrate", "--list"], { files: appData(`${PORTS.cdpSignedOut}\n/devtools/browser/x\n`) });
add("migrate-list-storage-refused", ["migrate", "--list", "--json"], { files: appData(`${PORTS.cdpRefused}\n/devtools/browser/x\n`) });
add("migrate-signed-out", ["migrate", "--workspace", "Payment Core", "--out", "out"], { files: appData(`${PORTS.cdpSignedOut}\n`) });
add("migrate-signed-out-dry-run", ["migrate", "--workspace", "Payment Core", "--out", "out", "--dry-run", "--json"], {
  files: appData(`${PORTS.cdpSignedOut}\n`),
});

// ---------------------------------------------------------------------------------------------
// open: never a directory holding a workspace, which would start the desktop app

add("open-no-workspace", ["open", "nowhere"]);
add("open-no-workspace-cwd", ["open"]);
add("open-dir-flag-no-workspace", ["open", "--dir", "does/not/exist"]);

process.stdout.write(cases.map((entry) => JSON.stringify(entry)).join("\n") + "\n");
