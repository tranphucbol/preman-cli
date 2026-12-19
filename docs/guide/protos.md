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
so ([Running from the embedded descriptor](#running-from-the-embedded-descriptor)). A request with
neither cannot be sent, and the error names the path it tried. A relative `schema.location` is read
from the request file's folder, so the error says that folder too:

```text
error: no usable schema for test.echo.OtherService.Echo
schema.location resolved to /work/ws/postman/collections/proto/echo.proto
and the request has no methodDescriptor to fall back to
schema.location "../../proto/echo.proto" is relative to the request's folder /work/ws/postman/collections/payment/nested
correct the path, or run `preman protos` to see which links are missing
```

In the app the same path is the **Proto file** field on the request's **Settings** tab, but you
rarely type it: the proto chip and the method picker write it for you.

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
use, the draft on screen included: the request's proto file, else its embedded descriptor, or the
server's answer for a request that uses [server reflection](#server-reflection). For a client or
bidirectional stream it writes an array of one message. A request
that sends can always generate, and one that cannot send fails to generate with the same error.

## The proto chip

In the app, a gRPC request's method bar starts with a chip that names its proto and says whether it
loads, read from the tab as it stands, unsaved edits included:

| Chip                         | Meaning                                                         |
| ---------------------------- | --------------------------------------------------------------- |
| `echo.proto`, green dot      | `schema.location` loads                                         |
| `echo.proto · missing`       | the file is not on disk                                         |
| `echo.proto · line 7`        | the file does not compile; the failure is on that line          |
| `echo.proto · does not load` | the file does not compile and the failure has no line           |
| `descriptor only`            | no `schema.location`; Send uses the embedded `methodDescriptor` |
| `choose a proto`             | neither: the request cannot be sent yet                         |
| `Reflection`                 | `schema.source: reflection`: Send asks the server               |

A missing or broken proto's dot is amber when the request embeds a descriptor to fall back to, and
red when it does not. Clicking the chip opens a card with the proto's name and method count
(`echo.proto · 2 methods`), its path, and either **Loads.** or what went wrong: the message, the
file, line and column, and, when the request embeds a descriptor, that Send falls back to it. A
proto the workspace does not declare says so: _Not declared in .postman/resources.yaml: the method
picker offers its methods to this request only._

**Choose a .proto file…** on the card sets the request's proto from a file dialog. It writes
`schema.location` to the tab, relative to the request file, and nothing reaches disk until you save.
When the chosen file is not declared, **Protos** opens with its declaration staged; when it is
declared, loads and does not define the request's method, the method picker opens so you can pick
one from it. **Manage protos** opens **Protos** scrolled to the proto's row, unfolded; for a proto
the workspace does not declare, the button is **Declare in Protos** and opens the pane with the
declaration staged. See [record 088](../decisions/088-the-requests-proto-is-shown-in-the-method-bar.md).

## Server reflection

A request can do without a proto when its server serves gRPC server reflection: with
`schema.source: reflection` it asks the server for its schema each time it runs, and nothing the
server answers is written to disk:

```yaml
methodPath: test.echo.StreamService.Download
schema:
  source: reflection
```

**Use server reflection** on the proto chip's card writes that, keeping `schema.location` and the
embedded descriptor in the file untouched and unread. The chip then reads `Reflection` and does not
ask the server until its card or the method picker opens; until then its dot is grey. **Choose a
.proto file…** goes back to a proto and removes `schema.source`.

The method picker of such a request lists the methods the server reflects, grouped under its
address, each noted with its stream kind. When the server did not answer, the picker says why under
**Not loaded** and offers **Ask the server again**. The app keeps the server's answer while the
workspace is open, so Send, **Generate example** and the picker do not ask again each time; **Ask
the server again** drops it.

`preman run <request> --reflect` asks the server for one run, whatever the request declares, and
cannot be combined with `--proto` or `--descriptor`. A paste of a `grpcurl` with no `-proto` imports
as a reflected request. The reflection call carries the request's metadata, its auth included, and
a server that does not serve reflection fails the run with `server reflection failed`. `preman lint`
warns `grpc-schema-reflection` on such a request, because its method cannot be checked offline. See
[Server reflection](../reference.md#server-reflection) and
[record 129](../decisions/129-server-reflection-is-asked-at-run-time-and-never-written.md).

## Picking a method

The method picker beside the method field (**Pick a gRPC method**) lists methods grouped under the
proto that defines them, so two services with the same name in different files read apart:

- every declared proto that loads, under its path;
- the request's own proto when the workspace does not declare it, under its path and _not declared_.
  Choosing one of its methods also opens **Protos** with the declaration staged, so declaring it is
  one **Apply** away;
- streaming methods among the others, each noted with its kind: _client stream_, _server stream_
  or _bidi stream_;
- last, under **Not loaded**, each declared proto that gave no methods, tagged the way the **Protos**
  pane tags it (`missing`, `failed · 5:1`, `failed · common.proto:5:1`). Choosing one opens
  **Protos**, where its row says why.

Moving onto a **Not loaded** row shows why below the rows: the loader's message, the place, the
failing line quoted with a caret under the column, and three buttons whose keys work from the
filter:

| Button                 | Keys | Does                                                                          |
| ---------------------- | ---- | ----------------------------------------------------------------------------- |
| **Open <file> at L:C** | `⌘↵` | opens the failing file in your editor at the line and column                  |
| **Reveal**             | `⌥↵` | shows the file in the file manager                                            |
| **Retry**              | `⇧↵` | compiles the protos again and lists the methods again, once the file is fixed |

On Linux and Windows `⌘` is `Ctrl`. A proto that is missing offers **Retry** only.

### Opening a failure at its line

The same **Open** button sits wherever a proto failure says where it is: the picker's **Not
loaded** row, a failed row in **Protos**, the proto chip's card and the response pane when a send
stopped on its proto. It opens the file at the line and column in the first of these the app
finds:

1. the editor `$VISUAL`, then `$EDITOR`, names, when it is one below (a terminal editor such as
   `vim` is skipped: the app has no terminal for it);
2. the first of VS Code, Cursor, Windsurf, VSCodium, VS Code Insiders, Zed, Sublime Text and the
   JetBrains IDEs installed, on `PATH` or where its installer puts it (`/Applications` on macOS,
   `%LOCALAPPDATA%\Programs` on Windows).

| Editor                              | How it is asked                  |
| ----------------------------------- | -------------------------------- |
| VS Code, Cursor, Windsurf, VSCodium | `code -g file:L:C`               |
| Zed, Sublime Text                   | `zed file:L:C`, `subl file:L:C`  |
| IntelliJ IDEA, GoLand, RustRover…   | `idea --line L --column C file`  |
| gVim, MacVim (only when named)      | `gvim "+call cursor(L, C)" file` |

The tooltip names the editor. With none found the button reads **Open <file>**, without the place,
and the file opens in its default app at its top. An app started from Finder or the Dock does not
see your shell's `$VISUAL` or `PATH`, so there it finds the editor by its install location.

Choosing a method writes `methodPath` and `schema.location` to the tab. Typing in the picker matches
method paths first, then proto paths. When the rows alone would be a dead end, a notice above them says
what to do:

- _This workspace declares no protos._ When the workspace's checkout has `.proto` files (the picker
  looks at the first 20 it finds), their methods are listed below and choosing one declares its
  file; **Declare the one found** or **Declare the N found** stages them all, and **Choose .proto
  files…** opens a file dialog instead.
- _None of the declared protos loads. Each row below says why; choose it to open Protos._ with
  **Open Protos**.
- _The declared protos define no service._ with **Open Protos**.

Sending a request that names no method stops before anything is sent with _Pick a method first.
This request names no gRPC method, so there is nothing to send._ and a **Pick a method** button that
opens the picker.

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

A request whose own proto is not declared still sends and generates; only the next request's picker
misses it. `preman lint` warns about that gap as `grpc-schema-undeclared`, and the picker and the
chip offer to declare it. See [ADR 084](../decisions/084-a-requests-proto-is-its-schema-location.md).

## Include directories

Imports resolve from directories derived from the declared protos. When an import lives under a
root no declared proto sits in, such as a vendored `third_party/` tree, name that root in
`.postman/preman.yaml`:

```yaml
protos:
  includeDirs:
    - ../third_party/proto
    - /Users/Shared/postman-protos/money-api/proto
```

A relative path resolves against `.postman/`, like every path in that file; a path under the shared
proto root goes through its link, as a declared proto does. The file is committed with the
workspace, so one person adds a directory and everyone who clones it compiles with it. Send,
Generate, `preman run`, `preman protos --check`, `preman copy`'s `-import-path` flags, `lint` and
the app all use the list.

The directories come after the derived ones and before the bundled google protos, so they only
fill gaps: an import that already resolves never changes file because a directory was added.
`preman run --import-path` still comes first, for one run.

A declared directory that is not on disk is kept in the list and reported: `preman protos` and
`preman protos --check` mark it (and `--check` exits `1`), `preman lint` warns with
`include-dir-absent`, and a failed import lists it as `(does not exist)` among the directories
tried. See [record 090](../decisions/090-a-workspace-declares-its-include-dirs.md).

## The Protos pane

**Protos** in the command palette, or **Manage protos** (the files icon after the method picker),
opens the pane that declares protos and says how each one is doing. **Add protos…** and **Add a
folder…** stage a plan for review; **Reload** compiles everything again.

Each declared proto is a row: its declared path, then a tag for what loading it gave —

- `2 methods` (or `1 method`) when it compiles;
- `failed · 7:1` when it does not, with the line and column, or `failed · common.proto:5:1` when the
  failure is in a file it imports;
- `missing` when the file is not on disk;
- `checking…` while it compiles.

Then `used by 3` (how many requests name it as their `schema.location`) or `unused`, and
`in this workspace` or `not linked` where that applies. Opening a row shows the failure in full,
**Used by (N)** with each request — click one to open it — and **Imports resolve from (N)**, the
directories its imports are looked up in, in order, ending in `(bundled google protos)`; a
directory that is not on disk reads _not on disk_.

**Add include dir…** picks a directory and writes it to `protos.includeDirs` in
`.postman/preman.yaml` at once, leaving the rest of the file as it was. The declared directories
are listed under **Include dirs (N)**, each with a remove button; one that is not on disk is marked
_not on disk_, and one behind a missing link gets that link's row to locate it.

## When a proto does not load

A proto that does not compile is reported the same way everywhere — Send, `preman run`, `preman
protos --check`, `preman protos link`, and the app's chip, picker and pane — with where the problem
is ([record 085](../decisions/085-proto-failures-say-where.md)):

```text
✗ ../src/main/proto/echo/other.proto
    /work/ws/src/main/proto/echo/other.proto:7:1
    failed to load /work/ws/src/main/proto/echo/other.proto: line 7, column 1: import 'echo/comon.proto' not found
    include dirs tried:
      /work/ws/src/main/proto
      /work/ws
      …
      (bundled google protos)
    did you mean "echo/common.proto"?

1 of 3 protos failed to compile
```

The directories tried are listed only when an import was not found, and an import with a close
name that does exist under them is offered as _did you mean_. A syntax error names its own line and column
(`line 10, column 3: name 'strin' is not defined`). In the app, a send stopped by a proto shows
**Not sent** with a `proto` tag and _The proto could not be loaded_ in place of the response.

## Running from the embedded descriptor

A request saved by Postman usually embeds a `methodDescriptor`. When its proto is missing or does
not load, Send uses that instead and says so. `preman run` prints a warning and shows `schema
descriptor` in its target line:

```text
target localhost:1 [plaintext] (request url) · schema descriptor
warn: schema file not found: /work/ws/postman/collections/payment/does-not-exist.proto
warn: using the descriptor embedded in the request; it may be stale or partial
```

The app puts a warning strip above the response — _Ran from the embedded descriptor:
does-not-exist.proto is not on disk_, or _… did not load_ — whose details are those warnings, and
the chip turns amber. The descriptor is Postman's snapshot of the schema, so a response that looks
wrong is a reason to fix the proto rather than trust it. preman never rewrites the descriptor.

## Moving requests

Dragging a request or a folder to another folder in the sidebar rewrites a relative `schema.location` so it names the
same `.proto` from the new folder; only that value changes in the file. An absolute or templated
location, and a proto that moves along with the folder, are left as they are.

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

### On a link, though in this workspace

A workspace converted before that may still name its own protos through a link. `preman protos`
lists them under that link, then says so:

```text
ws2 -> /Users/you/repos/ws2
  /Users/Shared/postman-protos/ws2/src/main/proto/echo/echo.proto
  /Users/Shared/postman-protos/ws2/src/main/proto/echo/common.proto

on a link, though in this workspace; name them relative with:
  preman protos unlink ws2
```

`preman lint` warns about each declaration (`spec-linked-in-workspace`) and each request
(`grpc-schema-linked-in-workspace`) that does, with the same command as the fix.
`preman protos unlink [<name>]` declares them relative again and points the requests that named
them through the link at the same file, relative to their own folder; `<name>` narrows it to one
link or one declaration. It prints each value it rewrote, old then new, ends with
`link ws2 kept, for other workspaces that declare through it`, and with nothing left to do says
`nothing to unlink`. In the app, such a spec's row in **Protos** has an **Unlink** button, which does
the same for that one declaration; its tooltip names the relative path it writes.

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
compile (`0 of 1 specs compile`), each failure with its `file:line:column`. The link is written
either way, and the command exits `1` when a spec does not compile, so a link pointed at the wrong
folder is caught where it is made. The app shows the same count on the link's row (`1 of 2
compile`), and **Repoint…** points an existing link somewhere else.

The link points at the checkout's root, so imports resolve exactly as they do inside the repository.
A proto outside any repository is linked at the folder its imports resolve from, the deepest one
above it that holds every file it imports; when no folder does, the plan says so and writes nothing.
A workspace whose outside specs are still plain relative or absolute paths keeps working; **Move N
onto links…** at the foot of **Protos** converts them in one reviewed step. See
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
