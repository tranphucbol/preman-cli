# Linting

A Postman request file can be valid and still be wrong in a way nothing tells you about. Write
multipart parts under preman's old `body.formdata` key instead of `body.content` and the file
parses, preman sends it, and Postman drops the key and sends no body and no `Content-Type` —
silently, because nothing reads the file until a request is going out.

`preman lint` reads every request and reports those fields without sending anything:

```sh
preman lint                  # what will be ignored, and what cannot run
preman lint --strict -v      # warnings are fatal too, with the rule id on each line
preman lint --json           # the same findings, machine-readable
```

```text
  Paparazzi/Instances/Create Instance  postman/collections/Paparazzi/Instances/Create Instance.request.yaml
    warn  body.formdata  body.formdata is preman's own key; Postman reads the parts from body.content and sends no body
           rename body.formdata to body.content
```

An **error** means the request cannot do what it says — no body is sent, a named file is not on
disk, an auth type throws before the socket opens — and exits `1`. A **warning** means it runs, but
something you wrote is being dropped, and exits `0` unless you pass `--strict`, which is what a CI
job wants.

For a gRPC request, lint checks the proto it is sent with, and the protos the workspace declares:

| Rule                              | Level | When                                                                                        |
| --------------------------------- | ----- | ------------------------------------------------------------------------------------------- |
| `grpc-method-unknown`             | error | the `.proto` its `schema.location` names compiles and does not define its `methodPath`      |
| `grpc-message-array`              | error | `message.content` is a JSON array and the method takes one message, not a client stream     |
| `grpc-schema-reflection`          | warn  | `schema.source` is `reflection`: the server is asked at run time, so nothing is checked     |
| `grpc-schema-undeclared`          | warn  | `.postman/resources.yaml` does not declare that `.proto`, so the method picker misses it    |
| `grpc-schema-linked-in-workspace` | warn  | `schema.location` reaches a `.proto` in this workspace's own checkout through a shared link |
| `spec-linked-in-workspace`        | warn  | a declaration in `.postman/resources.yaml` reaches one the same way                         |
| `include-dir-absent`              | warn  | a directory under `protos.includeDirs` in `.postman/preman.yaml` is not on disk             |

```text
  payment/nested/Deep Echo  postman/collections/payment/nested/Deep Echo.request.yaml
    warn  schema.location  schema.location names "../../../../src/main/proto/echo/other.proto", which .postman/resources.yaml does not declare; the request sends, but the method picker does not offer it
           declare it in the Protos pane, or list it under localResources.specs in .postman/resources.yaml
    error methodPath  methodPath "test.echo.OtherService.Echoo" is not in "../../../../src/main/proto/echo/other.proto": method "Echoo" not found on test.echo.OtherService
           use one of: test.echo.OtherService.Echo, test.echo.OtherService.Ping
```

A proto that does not compile is left to `preman protos --check`, which says where it fails, so
`grpc-method-unknown` says nothing about its request. The two `linked-in-workspace` warnings name
their fix, `preman protos unlink <name>`; see
[Protos](protos.md#on-a-link-though-in-this-workspace). `include-dir-absent` names the link to
repair when the directory is behind one, and the file to correct otherwise; see
[Include directories](protos.md#include-directories).

For a Kafka request, lint says what preman cannot run yet, and warns about `preman`, the one key it
adds that Postman refuses. It does not check the rest of Postman's own schema:

| Rule                     | Level | When                                                                                                                          |
| ------------------------ | ----- | ----------------------------------------------------------------------------------------------------------------------------- |
| `kafka-auth-unsupported` | error | `auth.type`, or the auth it inherits from a folder or collection, is not `noauth` or `sasl`; the run fails before it connects |
| `kafka-preman-fields`    | warn  | a message or a consumer carries `preman`, preman's own key, which Postman refuses                                             |
| `kafka-read-no-topic`    | error | a consumer has no topic that is not `disabled`                                                                                |
| `kafka-topic-pattern`    | error | a consumer topic name starts with `^`, a Postman pattern; preman reads named topics only                                      |
| `kafka-read-unbounded`   | error | `preman.stopAfter: never` without `stopAfter.maxDurationMs`; the CLI would read until its `--timeout-request`                 |
| `kafka-header-repeated`  | warn  | a message names the same header twice; the record keeps only the last value (record 124)                                      |

It also parses the text preman parses before a request goes out, and the text a request's own
scripts hold:

| Rule                             | Level | When                                                                                           |
| -------------------------------- | ----- | ---------------------------------------------------------------------------------------------- |
| `message-json-invalid`           | error | a gRPC `message.content` is not JSON once its comments are removed; Send fails before it dials |
| `message-json-invalid`           | error | a Kafka key or value with a `preman` protobuf or Avro format is not JSON; the same failure     |
| `body-graphql-variables-invalid` | error | `body.graphql.variables` is not JSON once its comments are removed; Send fails the same way    |
| `body-json-invalid`              | warn  | a `body.type: json` body is not JSON; preman sends it as written, and the server may refuse it |
| `body-json-invalid`              | warn  | a Kafka key or value with `contentType: json` is not JSON; it is written as authored           |
| `body-json-comment`              | warn  | a `body.type: json` body has a comment, which is sent with it                                  |
| `script-syntax`                  | error | one of the request's own scripts does not parse; the run fails when it reaches that script     |

```text
  admin/Broken Script  postman/collections/admin/Broken Script.request.yaml
    error scripts.afterResponse  scripts.afterResponse does not parse at line 2, column 34: expecting ';'
           fix the script; the request fails when it reaches this script
```

Each `{{token}}` stands in for a value before the parse, so `"amount": {{amount}}` is valid JSON
and a token is never the place an error is reported. A json body is only a warning: preman does
not parse it, and a server may well accept what JSON does not. Collection and folder scripts are
not read here. Under `--json` these findings carry an `at` object, `{ "line": 2, "column": 34 }`,
counted in the field's own text.

In the desktop app the same checks run as you type, in the gRPC message, a `json` body, GraphQL
variables and every script: the text is underlined where it fails, its line number takes the
colour, and a row under the editor names the line and column. Click the row, or press `F8`, to
put the caret there.

<img src="../media/lint.gif" alt="A comma deleted from Login's JSON body: the next line is underlined, the tooltip and the row under the editor name it, and typing the comma back clears it" width="900">

It does not say whether a `{{token}}` resolves. A variable a script sets on one request and reads on the next
is unresolved at rest for good reason, and a linter that flagged it would be wrong far more often
than right. See [ADR 057](../decisions/057-lint-restates-the-runner-rather-than-running-it.md).
