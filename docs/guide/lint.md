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

It says nothing about `{{tokens}}`. A variable a script sets on one request and reads on the next
is unresolved at rest for good reason, and a linter that flagged it would be wrong far more often
than right. See [ADR 057](../decisions/057-lint-restates-the-runner-rather-than-running-it.md).
