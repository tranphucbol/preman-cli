# Protos

## A request's proto file

A gRPC request names its own proto. `schema.location` in the request file is the `.proto` it is
sent with, relative to the request file or under a shared link; `methodPath` is the method in it:

```yaml
methodPath: test.echo.EchoService.Ping
schema:
  source: file
  location: ../../../src/main/proto/echo/echo.proto
```

Send loads that file and nothing else. When it is missing or does not load, a request saved by
Postman still sends through the `methodDescriptor` Postman embedded in it, with a warning that says
so. A request with neither cannot be sent, and the error names the path it tried.

**Generate example** in the app's **Message** tab builds the message from the same schema Send would
use, the draft on screen included: the request's proto file, else its embedded descriptor. A request
that sends can always generate, and one that cannot send fails to generate with the same error.

## Declared protos

The `.proto` files listed in `.postman/resources.yaml` are the workspace's catalogue:

```yaml
localResources:
  specs:
    - /Users/Shared/postman-protos/zas-spec/api/zas/admin/admin.proto
```

Declaring a proto does two things. The method picker offers its methods to every request, and its
directory seeds the import roots any proto is loaded with. It does not decide which proto a request
is sent with; that is always its own `schema.location`.

The picker also lists the methods of the request's own proto when the workspace does not declare
it, marked _not declared_. Choosing one of those opens **Protos** with the declaration staged for
review, so the next request finds it too. `preman lint` warns about the same gap as
`grpc-schema-undeclared`. Nothing breaks if you leave it: the request still sends and generates.

In the app, **Protos** in the command palette — or the link button beside a gRPC request's method
picker — browses for protos to declare. See
[ADR 084](../decisions/084-a-requests-proto-is-its-schema-location.md).

## The shared link

Every declared path runs through a symlink farm at `/Users/Shared/postman-protos`, one link per
repository, named after it:

```yaml
localResources:
  specs:
    - /Users/Shared/postman-protos/zas-spec/api/zas/admin/admin.proto
    - /Users/Shared/postman-protos/acquiring-core/api/proto/admin.proto
```

That path is the same string on every machine, which an absolute path to your home directory is
not. What differs per machine is one symlink per repository, and both front ends tell you which ones
are missing by name. On a fresh checkout:

```sh
preman protos                                    # what is declared, and which links are absent
preman protos link zas-spec ~/repos/zas-spec     # one link covers every proto in that repository
```

In the app the same repair is a **Locate…** button beside each missing link. Adding a proto stages a
plan first: it names the link it would create, shows the path it would write, and loads each `.proto`
so an unresolvable `import` surfaces before anything is written. Nothing reaches disk until you
apply it.

The link points at the checkout's root, so imports resolve exactly as they do inside the repository.
A workspace whose specs are still plain relative or absolute paths keeps working; **Move onto
links…** converts them in one reviewed step. See
[ADR 038](../decisions/038-a-proto-is-declared-through-a-shared-link.md).

## A workspace inside its own repository

A workspace that lives _inside_ the repository whose protos it declares needs no link at all. If the
missing link is named after the checkout the workspace itself is in — the directory holding the
`.git` above `.postman/` — those specs are read straight out of that checkout, so a fresh clone
resolves its own protos with nothing set up.

The link name stays on screen, labelled as coming from the workspace's own checkout, because anyone
whose workspace is _not_ in that repository still needs it — the label appears only where it is
news, so a machine whose link already points at that same checkout reads exactly as it did before.
Every other case is unchanged: a spec from another repository, or one absent from this checkout,
still comes through the link, and a clone in a differently-named directory still has to be located
by hand — with the path pre-filled rather than guessed. See
[ADR 042](../decisions/042-the-resolver-has-two-roots.md).

## Moving the shared root

Set `PREMAN_SHARED_PROTO_ROOT`, or the field in the app's settings, if `/Users/Shared` is not
writable on your machine. Only where this machine _looks_ moves — what the workspace records is
always the default, so the file stays portable.
