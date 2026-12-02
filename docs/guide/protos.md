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

To try another proto for one run, without writing anything, name it on the command line. A relative
`--proto` is looked up from the current directory, then under each `--import-path`, and its imports
resolve from those directories first:

```sh
preman run "payment/Echo" --proto echo/echo.proto --import-path src/main/proto
```

`--proto` replaces the request's schema for that run, the embedded descriptor included, so it cannot
be combined with `--descriptor`. Keep the choice by picking the method in the app, which writes
`schema.location` and declares the proto. A pasted `grpcurl -proto … -import-path …` does the same on
import: the proto it finds through `-import-path` becomes the request's `schema.location`, declared.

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

## Protos in this workspace

A proto inside the workspace's own checkout — the repository the workspace is in, or the workspace
folder when there is no `.git` — is declared relative to `.postman/`, and a request picks it relative
to its own file:

```yaml
localResources:
  specs:
    - ../src/main/proto/echo/echo.proto
```

Every clone of the repository resolves those paths the same way, so they need no link. `preman
protos` lists them under _in this workspace_, and the app marks them the same. A shared link is still
there for them if you want one: **Put on shared links…** in **Protos** stages that plan for the
declared ones, and the review of a newly added proto offers **Use a shared link instead**. See
[ADR 087](../decisions/087-protos-in-the-workspace-stay-relative.md).

A workspace converted before that may still name its own protos through a link. `preman protos`
lists those links under _on a link, though in this workspace_, and `preman lint` warns about each
declaration and request that does (`spec-linked-in-workspace`, `grpc-schema-linked-in-workspace`).
`preman protos unlink [<name>]` — or **Unlink** on the spec's row in **Protos** — declares them
relative again and points the requests that named them through the link at the same file, relative.
The link itself stays, for other workspaces that declare through it.

## The shared link

A proto outside the workspace's checkout runs through a symlink farm at
`/Users/Shared/postman-protos`, one link per repository, named after it:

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
preman protos --check                            # compile each one and list its methods
```

`--check` loads every declared proto the way Send would. A proto that does not compile is reported
with its `file:line:column` and the reason, a missing one with the link to repair, and the command
exits `1` if any failed, so CI can hold a workspace to protos that load. See
[ADR 089](../decisions/089-the-cli-names-a-proto-for-one-run.md).

In the app the same repair is a **Locate…** button beside each missing link. Adding a proto stages a
plan first: it names the link it would create, shows the path it would write, and loads each `.proto`
so an unresolvable `import` surfaces before anything is written. Nothing reaches disk until you
apply it.

`preman protos link` compiles every spec declared through the link it just wrote and says how many
compile, each failure with its `file:line:column`; it exits `1` when one does not, so a link pointed
at the wrong folder is caught where it is made.

The link points at the checkout's root, so imports resolve exactly as they do inside the repository.
A proto outside any repository is linked at the folder its imports resolve from, the deepest one
above it that holds every file it imports; when no folder does, the plan says so and writes nothing.
A workspace whose outside specs are still plain relative or absolute paths keeps working; **Move
onto links…** converts them in one reviewed step. See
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
