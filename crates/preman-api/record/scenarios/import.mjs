// api/import.ts: every curl and grpcurl line core-import-rs records, planned; then the paths only
// a workspace reaches - free names, protos on this machine, the shared links they plan, the write
// and its rename.
import { CURL_TEXTS, GRPCURL_TEXTS } from "../../../core-import-rs/record/commands.mjs";

const PAYMENT = "$ROOT/postman/collections/payment";
const ECHO = "src/main/proto/echo/echo.proto";

const plan = (name, text, format, parentDir) => ({
  name,
  call: { fn: "planImport", args: ["$ROOT", text, format ?? null, parentDir ?? null] },
});

const apply = (name, text, { format, parentDir = PAYMENT, as, files, links } = {}) => ({
  name,
  files,
  links,
  call: { fn: "planAndApplyImport", args: ["$ROOT", text, format ?? null, parentDir, as ?? null] },
});

const GRPC_ECHO = `grpcurl -plaintext -d '{"message":"hi"}' localhost:50051 test.echo.EchoService/Echo`;

export const SCENARIOS = [
  ...CURL_TEXTS.map((text, i) => plan(`curl ${String(i)}`, text)),
  ...GRPCURL_TEXTS.map((text, i) => plan(`grpcurl ${String(i)}`, text)),
  plan("empty paste", ""),
  plan("blank paste", " \n\t "),
  plan("only separators", "; && |"),
  plan("two commands", "curl https://a.test && curl https://b.test"),
  plan("curl and grpcurl", "curl https://a.test; grpcurl host:1 a.B/C"),
  plan("a pipe into jq", "curl -s https://api.test/users | jq ."),
  plan("a trailing echo", "curl https://api.test/users; echo done"),
  plan("a leading cd", "cd /tmp && /usr/local/bin/curl https://api.test/users"),
  plan("curl.exe", "CURL.EXE https://api.test/users"),
  plan("not a command", "wget https://api.test/users"),
  plan("not a command, curl forced", "https://api.test/users -H 'a: b'", "curl"),
  plan("grpcurl forced on curl words", "curl https://api.test/users", "grpcurl"),
  plan("curl forced on grpcurl words", "grpcurl -plaintext host:1 a.B/C", "curl"),
  plan("a url naming a taken request", "curl https://api.test/v1/Ping", null, PAYMENT),
  plan("a url naming a free request", "curl https://api.test/v1/Pong", null, PAYMENT),
  plan("a parent that does not exist", "curl https://api.test/v1/Ping", null, "$ROOT/postman/collections/none"),
  plan("a method naming a taken request", GRPC_ECHO, null, PAYMENT),
  plan("a relative proto in the workspace", `grpcurl -plaintext -proto ${ECHO} -d '{}' localhost:1 test.echo.EchoService/Echo`),
  plan(
    "an absolute proto in the workspace",
    `grpcurl -plaintext -proto $ROOT/${ECHO} -d '{}' localhost:1 test.echo.EchoService/Echo`,
  ),
  plan(
    "one proto here, one not",
    `grpcurl -proto missing/a.proto -proto ${ECHO} -import-path src/main/proto localhost:1 test.echo.EchoService/Echo`,
  ),
  plan("a proto that does not load", "grpcurl -proto broken.proto localhost:1 a.B/C"),
  {
    ...plan("a proto that does not load, present", "grpcurl -proto protos/broken.proto localhost:1 a.B/C"),
    files: { "protos/broken.proto": 'syntax = "proto3";\nmessage Oops { string id = 1 }\n' },
  },
  {
    ...plan("a proto in a checkout already linked", "grpcurl -proto $OUT/echo-repo/protos/echo.proto host:1 a.B/C"),
    files: {
      "$OUT/echo-repo/.git/HEAD": "ref: refs/heads/main\n",
      "$OUT/echo-repo/protos/echo.proto": 'syntax = "proto3";\npackage a;\nmessage M {}\nservice B { rpc C(M) returns (M); }\n',
    },
    links: { "echo-repo": "$OUT/elsewhere" },
  },
  apply("apply a curl", "curl -X POST https://api.test/v1/orders -H 'content-type: application/json' -d '{\"a\":1}'"),
  apply("apply a curl under another name", "curl https://api.test/v1/orders", { as: "Create Order" }),
  apply("apply under a name needing quotes", "curl https://api.test/v1/orders", { as: "yes" }),
  apply("apply under a name with a colon", "curl https://api.test/v1/orders", { as: "a: b #c" }),
  apply("apply under a taken name", "curl https://api.test/v1/orders", { as: "Ping" }),
  apply("apply under an invalid name", "curl https://api.test/v1/orders", { as: "a/b" }),
  apply("apply onto a taken name", "curl https://api.test/v1/Ping"),
  apply("apply a form", "curl -F 'a=1' -F 'f=@/tmp/x.png;type=image/png' https://api.test/upload"),
  apply("apply into a missing parent", "curl https://api.test/x", { parentDir: "$ROOT/postman/collections/none" }),
  apply("apply a grpcurl without a proto", GRPC_ECHO),
  apply("apply a grpcurl under a name", GRPC_ECHO, { as: "Echo Again" }),
  apply(
    "apply a grpcurl with a proto in the workspace",
    `grpcurl -plaintext -proto ${ECHO} -H 'x-trace: 1' -d '{"message":"hi"}' localhost:50051 test.echo.EchoService/Echo`,
  ),
  {
    ...apply(
      "apply a grpcurl with a proto in a checkout",
      `grpcurl -proto $OUT/echo-repo/protos/echo.proto -d '{}' host:443 a.B/C`,
    ),
    files: {
      "$OUT/echo-repo/.git/HEAD": "ref: refs/heads/main\n",
      "$OUT/echo-repo/protos/echo.proto": 'syntax = "proto3";\npackage a;\nmessage M {}\nservice B { rpc C(M) returns (M); }\n',
    },
  },
  {
    ...apply(
      "apply a grpcurl whose link conflicts",
      `grpcurl -proto $OUT/echo-repo/protos/echo.proto -d '{}' host:443 a.B/C`,
    ),
    files: {
      "$OUT/echo-repo/.git/HEAD": "ref: refs/heads/main\n",
      "$OUT/echo-repo/protos/echo.proto": 'syntax = "proto3";\npackage a;\nmessage M {}\nservice B { rpc C(M) returns (M); }\n',
    },
    links: { "echo-repo": "$OUT/elsewhere" },
  },
];
