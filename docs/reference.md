# preman reference

This document covers the behavior omitted from the [README](../README.md).

## Workspace discovery

`preman` starts at the current directory and searches upward for either
`.postman/resources.yaml` or a `postman/collections` directory. Pass `-d, --dir <path>` to use
another workspace.

Postman Local View creates two directories:

- `.postman/` contains workspace metadata such as `resources.yaml`.
- `postman/` contains collections, environments, globals, and specifications.

## Commands and options

```text
preman list
preman run [<collection/request>]
preman run <collection|folder>
preman env show
preman env set <key> <value>
preman protos [--check]
preman protos link <name> <dir> [--repoint]
preman protos unlink [<name>]
preman lint [--strict]
preman import [curl|grpcurl] [--into <group>] [--name <name>] [--from <path>] [--dry-run]
preman import [curl|grpcurl] [--into <group>] -- <pasted command…>
preman copy <collection/request>
preman migrate --list
preman migrate --workspace <id|name> --out <dir> [--dry-run]
preman open [<dir>]
preman flow run <file or name> [options]
preman flow list
preman flow lint [<file or name>]
preman flow kinds
preman flow runs [<file or name>]
preman flow log <run-id | id | last> [--node <name>] [--follow]
preman mock [<request or folder>] [options]
preman mock routes [<request or folder>] [options]
preman mock calls [--follow] [--limit <n>]
preman mock calls <id> [--as-command]
```

| Option                           | Behavior                                                                                                                                                             |
| -------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `-d, --dir <path>`               | Select a workspace instead of searching upward from the current directory.                                                                                           |
| `-e, --env <name>`               | Load an environment. It is selected automatically when exactly one exists.                                                                                           |
| `--url <target>`                 | Override the target with `host:port` for gRPC or an origin for HTTP.                                                                                                 |
| `--tls`                          | Force TLS, or HTTPS for HTTP requests.                                                                                                                               |
| `--plaintext`                    | Force cleartext, or HTTP for HTTP requests.                                                                                                                          |
| `--ssl-extra-ca-certs <path>`    | Trust the CAs in a PEM file in addition to the public roots.                                                                                                         |
| `--ssl-client-cert <path>`       | Present a client certificate. May be a combined PEM.                                                                                                                 |
| `--ssl-client-key <path>`        | Private key for `--ssl-client-cert`.                                                                                                                                 |
| `--ssl-client-passphrase <text>` | Passphrase for an encrypted private key.                                                                                                                             |
| `-k, --insecure`                 | Skip server certificate verification.                                                                                                                                |
| `--working-dir <path>`           | Resolve request file paths from this directory. Defaults to the workspace root.                                                                                      |
| `--insecure-file-read`           | Allow request files outside the working directory.                                                                                                                   |
| `-n, --iteration-count <n>`      | Number of collection or folder passes. Defaults to the data row count, or `1`.                                                                                       |
| `--iteration-data <path>`        | Load iteration rows from a `.json` or `.csv` file.                                                                                                                   |
| `--delay-request <ms>`           | Delay between requests, including iteration boundaries. The default is `0`.                                                                                          |
| `--timeout <ms>`                 | Whole-run budget when paired with `--timeout-request`; `0` means unbounded. Alone, temporarily retains its old per-request meaning and prints a deprecation warning. |
| `--timeout-request <ms>`         | Per-request deadline. The default is `600000`. A gRPC stream's covers the whole call and is sent as `grpc-timeout`.                                                  |
| `--timeout-script <ms>`          | Per-script deadline. The default is `5000`.                                                                                                                          |
| `--var <key=value>`              | Set a local variable at the highest precedence. Repeatable.                                                                                                          |
| `--safe-eval`                    | Expose `eval` to scripts, for the `eval(pm.environment.get("lib_code"))` library idiom. Also settable as `safeEval: true` in `.postman/preman.yaml`.                 |
| `--no-save`                      | Do not write script-modified variables back to the environment file.                                                                                                 |
| `--save-example <name>`          | Keep the response of one HTTP request as a new saved example beside it ([Mock server](#saving-an-example)).                                                          |
| `--descriptor`                   | For gRPC, use the embedded descriptor instead of the `.proto` file.                                                                                                  |
| `--proto <file>`                 | For gRPC, send with this `.proto` for one run instead of the request's schema. Nothing is written. Cannot be combined with `--descriptor`.                           |
| `--import-path <dir>`            | Where a relative `--proto` and its imports are looked up, after the current directory. Repeatable.                                                                   |
| `--reflect`                      | For gRPC, ask the server for the schema ([server reflection](#server-reflection)) for one run. Nothing is written. Not with `--proto` or `--descriptor`.             |
| `--bail`                         | Stop a collection or folder run at the first failure.                                                                                                                |
| `-r, --reporter <name>`          | Select a reporter. Repeat the flag or comma-separate names.                                                                                                          |
| `--reporter-json-export <path>`  | Write the JSON reporter output to a file.                                                                                                                            |
| `--reporter-junit-export <path>` | Write the JUnit reporter output to a file.                                                                                                                           |
| `--json`                         | Alias for `--reporter json`.                                                                                                                                         |
| `-v, --verbose`                  | Show request bodies, logs, headers, metadata, trailers, and full group reports.                                                                                      |

Test results and failed assertions are printed without `--verbose`.

Four options belong to `migrate` alone:

| Option                   | Behavior                                                                            |
| ------------------------ | ----------------------------------------------------------------------------------- |
| `--list`                 | Print the cloud workspaces this Postman account can reach, with their ids.          |
| `--workspace <id\|name>` | Which cloud workspace to read. A name matches case-insensitively.                   |
| `--out <dir>`            | Where to write it. The directory must not exist, or must be empty. Always required. |
| `--dry-run`              | Print every file that would be written, and write none. Still requires `--out`.     |

`--json` also applies to both forms, and prints the workspace list or the migration outcome as JSON.

Four belong to `import` alone:

| Option            | Behavior                                                                                        |
| ----------------- | ----------------------------------------------------------------------------------------------- |
| `--into <group>`  | Which collection or folder receives the request. Required unless exactly one collection exists. |
| `--name <name>`   | Name the request instead of taking the one proposed from the URL or method.                     |
| `--from <path>`   | Read the pasted command from a file rather than from a fence or standard input.                 |
| `--format <name>` | Force `curl` or `grpcurl` instead of reading the command word.                                  |

`--dry-run` and `--json` apply to `import` as well: the first prints the document and writes
nothing, the second prints the plan, the chosen name, the destination, and the written path.

## Reporters

Reporters consume the completed structured run and do not change its exit code.

| Reporter | Exportable | Output                                         |
| -------- | ---------- | ---------------------------------------------- |
| `cli`    | No         | The compact human report. This is the default. |
| `json`   | Yes        | Preman's machine-readable run object.          |
| `junit`  | Yes        | JUnit XML for CI test-report consumers.        |

`-r, --reporter` is repeatable, and comma-separated names work too. Duplicate names are ignored.
`--json` enables the JSON reporter rather than changing another reporter's format. A reporter with
an export path writes to that file; otherwise it writes to stdout. At most one reporter may target
stdout, so this is valid:

```sh
preman run payment -r cli,junit --reporter-junit-export junit.xml
```

`--json -r cli` is rejected because both reporters would target stdout. An export flag is also
rejected unless its reporter is enabled.

JUnit emits one `<testsuite>` per request and one `<testcase>` per `pm.test`:

| Run result                            | JUnit representation                                                                  |
| ------------------------------------- | ------------------------------------------------------------------------------------- |
| Passing assertion                     | A testcase with no child element                                                      |
| Failing assertion                     | A testcase with `<failure type="AssertionError">` and the assertion message           |
| Skipped assertion                     | A testcase with `<skipped/>`                                                          |
| Inherited script assertion            | The testcase name includes the collection or folder origin                            |
| Transport or preparation error        | A synthetic `request` testcase with `<error>`                                         |
| Business failure                      | A synthetic `request` testcase with `<failure>` naming the return code or HTTP status |
| Unsupported request                   | A synthetic `request` testcase with `<skipped/>`                                      |
| Successful request with no assertions | An empty suite with `tests="0"`                                                       |

Suite `time` values are request durations in seconds. Assertion testcase times are `0` because
preman does not time individual assertions. A run stopped by `--bail` reports only requests that
actually ran; it does not invent skipped cases for requests never reached.

## Selecting requests

A request selector is matched case-insensitively in five tiers. Matching stops at the first tier
with a result:

1. Request file, such as `postman/collections/payment/Echo.request.yaml`
2. Exact path, such as `payment/Long Chau`
3. Exact request name, such as `Long Chau`
4. Path suffix, such as `nested/Deep Echo`
5. Substring

The file tier is consulted only for a selector ending in `.request.yaml`, so an ordinary name never
reaches it. The path may be absolute, relative to the workspace root, or any trailing part of one,
and either separator works.

Ambiguous selectors fail and list their candidates. `preman` never chooses one silently. Two
requests in the same folder may carry the same `name` — preman's own import writes
`Echo (2).request.yaml` beside `Echo.request.yaml` rather than renaming what you wrote — so
candidates that would otherwise read alike are listed with the file that tells them apart:

```text
$ preman run "payment/Echo"
error: "payment/Echo" is ambiguous
candidates:
  payment/Echo  postman/collections/payment/Echo.request.yaml
  payment/Echo  postman/collections/payment/Echo (2).request.yaml
```

Every row of that list is itself a selector: the file tier exists so that the answer to an
ambiguity error is always something you can paste back.

When the selector is omitted in an interactive terminal, `preman` opens a searchable picker. In a
non-interactive shell it prints the candidates and exits with code `1`.

Collection and folder matching is exact by path or plain name. Fuzzy substring matching applies
only to requests, so a partial name cannot unexpectedly start a group run.

## Collection and folder runs

Requests run in Postman `order`. At every level of the tree, requests and subfolders are one
sorted list: they interleave by `order`, entries without an `order` come last, and ties are broken
by name. A folder's `order` lives in its `.resources/definition.yaml`.

```text
$ preman run payment
payment  5 requests

✓ payment/Ping              OK / OK 3ms 1/1 tests
✓ payment/Echo              OK / OK 2ms 2/2 tests
- payment/Legacy Socket     skipped: websocket-request is not supported yet
✗ payment/Descriptor Only   UNIMPLEMENTED 3ms
✓ payment/nested/Deep Echo  OK / OK 4ms

5 requests · 3 ok · 1 failed · 1 skipped · 3 assertions · 3 passed · 25ms
```

The group shares one variable store and one in-memory cookie jar. A variable or cookie created by
one request is available to later requests. Environment writeback happens once after the group
finishes.

An unsupported request kind is skipped and does not fail the run. A request that should be
supported but cannot be prepared, such as one with a missing schema or unresolved variable, is an
error. `--bail` stops after the first non-successful request; skipped requests do not trigger it.

A group also stops early when an _inherited_ script throws, even without `--bail`, because a shared
precondition is broken and rerunning the same failing login for every remaining request only
produces noise. The summary says which script aborted the run:

```text
aborted: folder ZAS script "http:beforeRequest" failed: login returned 500
```

With the JSON reporter, a group emits an object containing `group`, `items`, `bailed`, `bailReason`,
`iterations`, aggregate `tests`, `savedVars`, and `exitCode`. Each item carries a zero-based `iteration`.
`bailReason` is `"bail-flag"`, `"inherited-script"`, `"timeout"`, `"cancelled"`, or `null`.

## Iterations and data files

`-n, --iteration-count` repeats a collection or folder. `--iteration-data` accepts a JSON array of
objects or a CSV with a header row. Values become strings; JSON `null` becomes an empty string.
When no count is supplied, the number of rows decides the count. When both are supplied, the
explicit count wins and rows cycle by modulo.

```text
preman run payment --iteration-data users.csv
preman run payment -n 20 --iteration-data users.json
```

The variable store and cookie jar are shared across passes. Scripts read the current row through
the read-only `pm.iterationData` API (`get`, `has`, and `toObject`), while `pm.info.iteration` and
`pm.info.iterationCount` identify the pass. Environment changes are written once after the final
pass. `--bail`, inherited-script aborts, and run-budget exhaustion stop the whole run.

Iterations do not apply to a single-request selector. A multi-row data file or count above one must
target the parent collection or folder.

## Import

`preman import` turns one pasted `curl` or `grpcurl` command into a request file. The command word
selects the parser; `--format`, or a `curl`/`grpcurl` word before the flags, overrides it.

Where the text comes from, in order:

1. `--from <path>`.
2. Everything after a `--` fence on the command line.
3. Standard input, when neither is given and it is not a terminal.

**Inline text without the fence is refused.** Every short option `preman` defines — `-d`, `-e`,
`-k`, `-n`, `-r`, `-v`, `-h` — is also a curl option, and `--json`, `--url`, and `--insecure`
collide as long flags. An unfenced `-d '{"a":1}'` becomes `--dir '{"a":1}'` and nothing reports it,
so the fence is required rather than inferred ([ADR 043](decisions/043-importing-a-pasted-command.md)).

The written file goes through the same shaping as a migrated one, so an imported request and a
migrated request are indistinguishable on disk. It is written into a collection or folder, never at
the workspace root: a workspace with no collection is refused, and `--into` is required as soon as
there is more than one. `--into` matches an exact path, then an exact name, then a path suffix,
case-insensitively; more than one match lists the candidates and refuses.

### What a curl becomes

| curl                                                             | Request                                                          |
| ---------------------------------------------------------------- | ---------------------------------------------------------------- |
| the URL positional                                               | `url`, with `https://` added when no scheme was given            |
| `-X, --request`                                                  | `method`                                                         |
| `-I, --head`                                                     | `method: HEAD`                                                   |
| `-H, --header`                                                   | `headers`, in the pasted order                                   |
| `-A, --user-agent`, `-e, --referer`, `-b, --cookie` with a `k=v` | the corresponding header                                         |
| `-d`, `--data`, `--data-raw`, `--data-binary`, `--data-ascii`    | `body.type: raw`; repeats join with `&`                          |
| `--json`                                                         | `body.type: raw` plus the two JSON headers                       |
| `--data-urlencode`                                               | `body.type: urlencoded`                                          |
| `-F, --form`, `--form-string`                                    | `body.type: formdata`; `@path` becomes a `file` entry with `src` |
| `-G, --get`                                                      | moves the body pairs to `queryParams` and keeps `GET`            |
| `-u, --user`                                                     | `auth.type: basic`                                               |
| `--oauth2-bearer`                                                | `auth.type: bearer`                                              |

With a body and no `-X`, the method is `POST`; otherwise `GET`.

A query string already in the URL **stays in the URL** rather than being split into `queryParams`.
Re-adding it through `URLSearchParams` would re-encode it, and the request sent afterwards would
not be the request that was pasted. `-G` is the exception, because those pairs were never URL text.

A pasted `Authorization` header is written as a header. It is not turned into an environment
variable: the destination environment would be a guess, and an environment file is as committable
as a request file.

### What is dropped, and why

Each dropped flag is reported by name with its reason. Nothing is ignored silently, and a flag
neither table knows becomes a warning.

| Reason                                                                   | Flags                                                                                                                                         |
| ------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------- |
| `preman layers TLS through --ssl-*, --insecure and .postman/preman.yaml` | `-k`, `--cacert`, `--capath`, `--cert`, `--key`, `--pass`, `--ciphers`, `--tlsv1*`                                                            |
| `a preman run option, not a request field`                               | `-L`, `--max-redirs`, `--max-time`, `--connect-timeout`, `--retry*`, `--limit-rate`                                                           |
| `output only`                                                            | `-o`, `-O`, `-s`, `-S`, `-v`, `-i`, `-f`, `--write-out`, `--dump-header`, `--trace*`                                                          |
| `preman already negotiates response encoding`                            | `--compressed`                                                                                                                                |
| `reads the body from a file; paste the body text instead`                | `-d @file`, `--data-binary @file`                                                                                                             |
| `reads cookies from a file; paste the Cookie header instead`             | `-b <file>`                                                                                                                                   |
| `removes a header curl adds; preman adds none`                           | `-H 'name:'`                                                                                                                                  |
| `a request file has no field for it`                                     | `-x, --proxy`, `-c, --cookie-jar`, `--resolve`, `--connect-to`, `--unix-socket`, `-T`, `-r`, `--aws-sigv4`, `--http1.1`, `--http2`, `--http3` |

### What a grpcurl becomes

Positional one is `url`, positional two is `methodPath` with `/` rewritten to `.`. `-d` becomes
`message.content`; `-H`, `-rpc-header` and `-reflect-header` become `metadata`, because preman sends
a request's metadata on the reflection call as well. `-use-reflection` is accepted and dropped: it
is what a paste with no `-proto` means anyway. `-d @` is refused, because the message would be read
from standard input at run time and there is none.

`-proto` is not a request field. It is fed to the same planner `preman protos` uses, so a proto on
disk is declared — relative when it is in the workspace's own checkout, through a shared link when it
is outside it — and the imported request runs on the first send. A relative
`-proto` is looked up from the workspace root, then under each `-import-path`; when every
`-import-path` located a proto, the flag is not reported as dropped. Three cases:

| The paste                  | What is written                                                                 | Runs                      |
| -------------------------- | ------------------------------------------------------------------------------- | ------------------------- |
| `-proto`, file on disk     | `schema: {source: file, location}`, a `resources.yaml` entry, a link if outside | yes                       |
| `-proto`, file not on disk | `schema.location` verbatim, and a warning naming `preman protos link`           | not until the link exists |
| no `-proto`                | `schema: {source: reflection}`, and no warning                                  | if the server reflects    |

The third case relies on gRPC server reflection, as grpcurl does: the request asks the server for
its schema each time it runs ([Server reflection](#server-reflection),
[ADR 129](decisions/129-server-reflection-is-asked-at-run-time-and-never-written.md)). No
`methodDescriptor` is ever generated, and nothing the server answers is written
([ADR 006](decisions/006-never-regenerate-methoddescriptor.md)).

`grpcurl list` and `grpcurl describe` are refused: neither is a request.

### The shell it accepts

The text is split without a shell. `'…'`, `"…"` with `\"`, `\\`, `\$` and `` \` ``, and ANSI-C
`$'…'` with `\n`, `\t`, `\r`, `\\`, `\'` and `\xNN` are all understood, as are `\`-continued and
`^`-continued lines. Chrome's macOS **Copy as cURL** and its Windows one produce byte-identical
request files.

`$(…)` and backticks are refused rather than evaluated, and so is an unterminated quote.

One command per paste. `;`, `&&`, `||`, `|`, and `&` split the text; a second command is refused
with the count, and a trailing `| jq .` is reported as ignored.

`import` uses only exit codes `0` and `1`.

## Copy

`preman copy <collection/request>` prints one request as the command that would send it. It reads
the request file, resolves every `{{token}}`, and renders the words. Nothing is sent, no script
runs, and no file is written, so `copy` uses only exit codes `0` and `1`
([ADR 044](decisions/044-a-command-is-built-from-the-request.md)).

The dialect is decided by the request's kind, not by a flag: an `http-request` becomes `curl` and
a `grpc-request` becomes `grpcurl`. There is no `--format`. A group selector is refused with the
count and the request paths — one request, one command.

`copy` takes the same workspace, environment, target, variable, TLS and working-directory options
as `run`, and no others. The run-shaped options are meaningless here and are reported rather than
accepted silently: `--timeout`, `--iteration-data` and the cookie jar appear under
`Not in this command`.

### What a curl carries

| Request field                       | Command                                                                                  |
| ----------------------------------- | ---------------------------------------------------------------------------------------- |
| `method`                            | `-X <method>`, omitted for `GET`                                                         |
| `headers`, `queryParams`            | `-H 'key: value'`, and the query string merged into the url                              |
| `auth`                              | its resolved header or query parameter, from the request's own block or an inherited one |
| a raw, urlencoded or GraphQL `body` | `--data-raw <text>`                                                                      |
| `body.file`                         | `--data-binary '@<path>'`                                                                |
| a `formdata` body                   | one `-F 'name=value'` or `-F 'name=@path'` per part and file                             |
| redirects                           | `-L`, always: `preman` follows them by default                                           |
| `--ssl-*` and `-k`                  | `--cacert`, `--cert`, `--key`, `-k`                                                      |

A multipart body warns: `curl` generates its own boundary, so the bytes will differ from
`preman`'s, and the generated `content-type` header is left off the command for the same reason.

### What a grpcurl carries

| Request field              | Command                                                      |
| -------------------------- | ------------------------------------------------------------ |
| `message.content`          | `-d '<json>'`; an array as one `-d`, objects space-separated |
| `metadata`                 | `-H 'key: value'`, keys lowercased                           |
| `auth`                     | its resolved metadata entry                                  |
| a plaintext target         | `-plaintext`                                                 |
| `--ssl-*` and `-k`         | `-insecure`, `-cacert`, `-cert`, `-key`                      |
| a `.proto`-resolved method | `-proto <path>` and one `-import-path` per include directory |
| a reflected schema         | no `-proto`: grpcurl reflects by default                     |
| `url` and `methodPath`     | the two positionals, `authority` and `pkg.Service/Method`    |

`-proto` and `-import-path` are absolute paths on this machine, which is warned: the declaration
is portable ([ADR 038](decisions/038-a-proto-is-declared-through-a-shared-link.md)), a path handed to another tool is
not. A method resolved from an embedded `methodDescriptor` has no `.proto` to name, so `schema`
is listed as unexpressed and the command carries a warning that it will not run as written.

### What is not in the command, and why

| Field                   | Reason                                                                    |
| ----------------------- | ------------------------------------------------------------------------- |
| each script, by name    | not run; a script that sets a header is not in this command               |
| an `onMessage` script   | not run; a command prints the response and runs no script on its messages |
| `pm.test assertions`    | a command has no test result                                              |
| `variable writeback`    | `--save` writes the environment after a run; a command writes nothing     |
| `cookie jar`            | populated by earlier responses in a run                                   |
| `timeout`               | a `preman` run option, not a request field                                |
| `iteration data`        | a command is one call                                                     |
| `client key passphrase` | append it to `--cert` as `:<passphrase>` if you need it                   |
| `schema`                | only for a descriptor-resolved gRPC method, as above                      |

### What is in cleartext

Every `{{token}}` that was substituted is listed with the scope it resolved from — `local`,
`environment`, `data`, `collection` or `globals` — and a credential from an `auth` block is listed
as `auth`, naming the block it was inherited from. Dynamic variables such as `{{$guid}}` are not
listed: there was no stored value to reveal.

Nothing is redacted. `preman` has no concept of a secret, and every rule that could invent one is a
guess about a name; `revealed` reports what it substituted and declines to judge it.

`--json` prints the whole plan — `format`, `kind`, `words`, `command`, `unexpressed`, `revealed`
and `warnings` — and nothing else, so `preman copy … --json | jq -r .command` is the scriptable
form. There is no clipboard flag: `| pbcopy` is one pipe and three platform clipboards are three
failure modes.

## Migration

`preman migrate` copies a Postman **cloud** workspace into the filesystem format the rest of `preman`
reads. It requires Postman Desktop to be running and signed in, because it borrows that window's own
session token; there is no API key or password.

It reads Postman's internal RPC proxy rather than the documented API. The documented API returns
collections in schema v2.1, which has no representation for gRPC requests and omits them, so a
migration built on it would drop the requests `preman` exists to run. The internal one is
undocumented and can change without notice.

Resolution and destination:

- `--workspace` takes a workspace id verbatim. Anything else is matched against workspace names,
  case-insensitively. No match lists the available names; more than one match lists the candidate ids
  and refuses, since a team and a personal workspace commonly share a name.
- `--out` must be empty or absent. `.DS_Store`, `Thumbs.db`, and `.localized` are tolerated. An
  existing workspace is never merged into.
- Every file is planned in memory and validated before anything is written, so a refusal writes
  nothing.
- Postman names a collection's children by id only, so every request and folder costs one read. A
  large workspace — 41 collections, 684 requests — is 822 reads and takes about 40 seconds.

Progress, while it runs:

- A bar is drawn on **standard error**, and taken back down before the report is printed. Standard
  output carries the report, and under `--json` it carries a document; a bar redrawn into that is a
  document nothing downstream can parse.
- Redirect standard error to a file or a pipe and it becomes one line per phase instead, without
  carriage returns, so a CI log stays readable.
- The proportion is counted in collections, not in requests or calls. Postman reveals a collection's
  contents only as it is read, so the total number of calls is not known until the migration is over;
  the number of collections is exact from the first reply and never revised. The rising read count
  beside the bar is a liveness signal, not a fraction of anything.

gRPC schemas:

- Postman's cloud returns a truncated `methodDescriptor` for most gRPC requests — 184 of 188 measured
  came back cut to exactly 300 characters, which does not decode. The value is written as received,
  but it will not resolve a method on its own.
- What does resolve one is the `.proto`. When Postman recorded a path to it
  (`schema: {source: "file", location}`), the request keeps that path and every distinct path is
  written to `localResources.specs` in `.postman/resources.yaml`.
- The path stays exactly as Postman recorded it, which is absolute and belongs to the machine that
  authored the request. A workspace migrated on one machine and used on another needs those adjusted
  by hand.
- A `schema` pointing at a Postman API (`{source: "api", apiId, versionId}`) is dropped: it names
  nothing on this machine.
- Only `.proto` entries in `localResources.specs` are read. Postman lists every local API spec there,
  OpenAPI documents included, and those name nothing this engine can call — they are skipped without
  a warning, and their directories are not offered as import roots.
- A request whose `.proto` is missing still runs everything up to schema resolution and then names the
  file it wanted. Its imports must resolve too: `localResources.specs` contributes each spec's own
  directory as an include root, and a proto whose imports are rooted higher needs that root added by
  hand.

What is written:

- `.postman/resources.yaml` holds the source workspace id, and `localResources.specs` when any request
  points at a `.proto`.
- Each collection becomes `postman/collections/<name>/`, each folder a directory inside it, both with
  a `.resources/definition.yaml`.
- Each request becomes `<name>.request.yaml`, with `order` following Postman's own order.
- Each environment becomes `postman/environments/<name>.environment.yaml`.
- A name the filesystem rejects, or one already taken in the same directory, gains Postman's ` (2)`
  suffix. A name too long for a filename — Postman allows a request to be named after a URL — is
  truncated. The `name` inside the file keeps the original spelling either way.
- Cloud identity keys — `id`, `parentId`, `owner`, `revision`, timestamps — are stripped. Collection
  variables, scripts, and auth are kept.

What is not:

- The `.proto` files themselves are never copied. The request points at where Postman said the file
  is; a copy would be a snapshot going stale behind a request that claims to be built from it.
- Request kinds with no runner, such as websockets, are skipped. Every skipped item is printed by its
  full path.
- Monitors, mocks, APIs, and specifications are not migrated.

## Flows

A flow is a Postman Flows file, `postman/flows/<name>.flow`, kept beside the collections it calls
(record 104). Its folders are plain directories under `postman/flows`, nested as deep as needed,
as Postman's Local View writes them (record 116). `preman flow` runs one from the terminal the way the app's canvas does, and reads back
the runs that history kept (record 105).

| Command                           | Behavior                                                                                                                                            |
| --------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------- |
| `flow run <file or name>`         | Run a flow. Prints one line as each node's firing ends, a line every 5 s for a node still waiting, then the sentence that says why the run stopped. |
| `flow list`                       | Every flow in the workspace with its file, node count, whether it wires, its Start inputs and its scenarios.                                        |
| `flow lint [<file or name>]`      | Wire one flow, or every flow, without running it. Prints each problem and warning.                                                                  |
| `flow kinds`                      | The node kinds preman runs, with their ports and fields; a node of any other kind is drawn but does not run.                                        |
| `flow runs [<file or name>]`      | The kept runs, newest first: id, start, flow, how it stopped, exit code, duration, and who ran it.                                                  |
| `flow log <run-id \| id \| last>` | One kept run's log, as `flow run` printed it. `last` is the newest run of the workspace.                                                            |

A flow is named by its node id (`postman/flows/login-profile.flow`, or
`postman/flows/Refunds/pay.flow` in a folder), its file name with or without `.flow`, or its `name`
when exactly one flow has it. A name two flows share, in one folder or two, is an error that lists
both. `flow list` shows each flow's path, folder included.

In the app, the sidebar's Flows section is a tree of folders and flows. A row renames with F2, a
double-click or its menu, and the flow's title renames with a double-click; a rename writes the new
name into the file and renames the file, and refuses a name another flow or folder there has. A row
moves by dragging it onto a folder, or onto the section for the top, or with Move to…. A move or a
rename carries the flow's `preman.yaml` entry, its `cloudResources` key in
`.postman/resources.yaml`, the paths in `postman/flows/flow-resources.json`, the `flowId` of Module
blocks that call it, its kept runs and its open tab along with it. A Module block whose `flowId` is
another machine's path finds the flow under this workspace's `postman/flows` by its place there, or
else as the one flow of that file name.

`flow run` takes these options, beside the shared `-d, --dir`:

| Option                                                            | Behavior                                                                                                                 |
| ----------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------ |
| `-e, --environment <name>`                                        | The environment the requests resolve `{{variables}}` from.                                                               |
| `--input <key=value>`                                             | A Start input, over the scenario's value. Repeatable.                                                                    |
| `--scenario <name>`                                               | One of the flow's scenarios, the data row its Start inputs come from.                                                    |
| `--var <key=value>`                                               | A variable every request in the run sees, at the highest precedence. Repeatable.                                         |
| `--timeout <ms>`                                                  | The whole run's budget. The default is `300000`.                                                                         |
| `--idle <ms>`                                                     | End the run once only listening nodes remain and none has heard anything for this long. The default is `30000`.          |
| `--until output`                                                  | End the run as soon as an Output node has fired.                                                                         |
| `--timeout-request <ms>`                                          | Each request's deadline. The default is `600000`.                                                                        |
| `--timeout-script <ms>`                                           | Each script's budget, a flow script's included. The default is `5000`.                                                   |
| `--max-loop <n>`                                                  | The most times a node on a cycle runs before the run stops. The default is `1000`.                                       |
| `--no-save`                                                       | Write nothing to the environment file, whatever a Request block's setting allows.                                        |
| `-r, --reporter <names>`                                          | `cli`, `json`, `junit`, comma-separated, as for a collection run.                                                        |
| `--reporter-json-export <path>`, `--reporter-junit-export <path>` | Write that reporter's output to a file.                                                                                  |
| `--log <file.ndjson>`                                             | Write every event of the run as one JSON line, as it happens.                                                            |
| `--json`                                                          | JSON instead of text: the json reporter for `run`, and the listing itself for `list`, `lint`, `kinds`, `runs` and `log`. |

`flow log` takes two of its own:

| Option          | Behavior                                                              |
| --------------- | --------------------------------------------------------------------- |
| `--node <name>` | Only the lines of the node with this title or id.                     |
| `--follow`      | Keep reading a run that is still going until it ends, like `tail -f`. |

A run prints its rows the way the app's run drawer shows them, from the same code:

```text
+0.000  Start    http_url=http://127.0.0.1:18765 user=admin    ok
+0.022  Login    POST http://127.0.0.1:18765/login  200 · 4 ms  2 tests passed
+0.027  Profile  GET http://127.0.0.1:18765/profile?tab=main&page=2  200 · 1 ms  1 test passed
+0.027  Output   "admin"                                       ok
+0.027  Viewer   {"status":200,"statusText":"OK","headers":{"content-type":"application/json","d…  ok
output profile = {"status":200,"statusText":"OK","headers":{"content-type":"application/json",…
output user = "admin"
Completed in 27 ms. 5 nodes, 5 firings.
```

The last line names how the run stopped: completed; a node that failed, and why; the tests a node
failed, and the first one's message; a timeout or an idle end, and what was still waiting; a node
stuck on an input nothing will feed; a loop that reached `--max-loop`; or a cancel, and who sent it.
Every run is kept in the history file unless `PREMAN_HISTORY=off`.

A firing inside a loop ends its line with its pass, `[3/10]`, and the line for a node still waiting
says which pass the innermost loop is on.

A Request block takes one input per `{{variable}}` its request uses, wherever it uses it: the URL,
params, path variables, headers that are not switched off, the body in any mode (a raw body that is
not valid JSON included), auth, and a gRPC request's message and metadata. Each variable is one
input, listed once in the order the request file first uses it; dynamic variables (`{{$guid}}`) are
left out, and so are variables only a script reads. The flow file lists only the variables it binds
in `requestVariables`; the rest are read from the request when the flow compiles, so a request that
gains a variable gains an input. A variable nothing is wired to keeps its value from `--var` and the
environment, as when the request runs on its own; a wire into it sends the whole packet. An entry
Postman wrote with no value (`kind: null`, `value: null`) is read the same way (record 113).

A Request block's "Allow scripts to update environment variables" (`scriptsModifyEnvVars`) decides
what happens to what its scripts set with `pm.environment.set`. On, the values are written to the
run's environment file when the request ends, as `preman run` writes them: the blocks after it send
them, and so does the next run, and the log notes `saved order_no=o-42 → postman/environments/QC.environment.yaml`.
Off, nothing is written, the next block reads the file as it was, and the log says what was not
saved and why: `not saved order_no=o-42: scripts may not update the environment (from the flow)`.
A block without the key reads the flow's default, then the workspace's, then on, Postman's default.
Both defaults live in `.postman/preman.yaml`, which Postman does not read. The app sets the flow's in
the flow's settings panel and the workspace's in Settings > Flows:

```yaml
flows:
  scriptsModifyEnvVars: false # every flow in this workspace
  files:
    postman/flows/Normal Refund.flow:
      scriptsModifyEnvVars: true # this flow
```

A block the app adds writes no key, so it follows the flow. Only environment values are written:
request variables and `--var` never are. `--no-save` writes nothing for the whole run, whatever a
layer says. `trackGlobalEnvironment` is kept for Postman and not read (records 114 and 115).

### Logic and loop blocks

Beside Postman's request, value, output and module blocks, preman runs nine blocks that branch,
wait, compute and loop. Evaluate is Postman's own `logic/manipulate@1`; the other eight are written
as `preman/<name>@1`. Postman's ids for them are not known yet, so this is what preman writes for
now: a Postman app that opens such a file does not know these blocks. Record 107 keeps the one list
of ids still owed.

| Block     | Inputs                | Outputs                 | What it does                                                                                                     |
| --------- | --------------------- | ----------------------- | ---------------------------------------------------------------------------------------------------------------- |
| Evaluate  | its variables         | `Result`, `Tests`       | Runs a TypeScript script or an FQL query over its variables. A script's last statement is the result.            |
| If        | `Data`, its variables | `Then`, `Else`          | Sends `Data` to Then when its expression is true, to Else when not.                                              |
| Condition | `Data`, its variables | one per case, `Default` | Sends `Data` out of the first case whose expression is true, or out of Default.                                  |
| Validate  | `Data`                | `Pass`, `Fail`          | Checks `Data` against a JSON Schema. Fail carries `{ data, errors }`, each error as Ajv writes it.               |
| Delay     | `In`                  | `Out`                   | Waits its `Wait`, then passes the packet on. Packets that arrive together leave together, in order.              |
| OR        | `A`, `B`              | `Out`                   | Passes on whichever branch arrives first; a second packet in the same pass is dropped with a note.               |
| Repeat    | `Count`, `Start`      | `Index`                 | Opens a loop of `Count` passes, sending `0` to `Count - 1`.                                                      |
| For       | `List`, `Start`       | `Item`                  | Opens a loop of one pass for each item of `List`.                                                                |
| Collect   | `Item`                | `List`, `Finish`        | Closes the loop its item comes from: once every pass has arrived, sends the items in pass order and their count. |

**A branch not taken.** When If, Condition, Validate or a request sends nothing on a wired output,
the blocks downstream of that output are skipped rather than left waiting, and the run completes.
A skipped block reads `skipped` on the canvas and says which branch was not taken. So a request
whose Failure output is wired, and which succeeds, ends that path skipped instead of stopping the
run as stuck (record 108).

**Scripts.** Evaluate, If and Condition read their variables as globals. A script may call
`pm.test` and `pm.expect`; a failed test fails the block with exit `4`. `console` lines are the
block's notes. A script has no `require`, no `fetch` and no files, and gives up after
`--timeout-script` with `script timed out after 5 s`. TypeScript is checked when the flow compiles:
a syntax error names its line and column. FQL is JSONata with Postman's added functions (`$uuid()`,
`$datePlus`, `$diffDate`, `$base64encode` and the rest); calling a function FQL does not have is
a compile error that names it (record 110).

**Loops.** For and Repeat number each pass; a Collect wired from inside the loop gathers it again.
Passes may overlap, so Collect puts the items back in pass order, leaves out a pass whose item was
skipped, and sends `[]` at once for an empty list. A block inside the loop that also reads a wire
from outside it reuses that value on every pass; `flow lint` warns that Postman will not draw such a
wire. A Collect fed by no loop, or by two, does not compile (record 109).

A wire may also lead back to an earlier block, for polling, when the cycle has a way out: a branch
(If, Condition, Validate, a request with Failure wired) with an output that leaves it, or a block
that listens. Any node on such a cycle may run `--max-loop` times; one more stops the run with
`Stop after Poll ran 1000 times, the loop limit. Raise it with --max-loop.` and exit `1`.

### Data blocks

preman runs Postman's Data group in the order Postman lists it. String, Number, Select and Get
Configuration are written with Postman's own ids (`TYPE_STRING`, `TYPE_NUMBER`,
`value/reference@2`, `portal/config@1`); the other ten are `preman/<name>@1` for now, listed in
record 107 with the ids still owed. A block with nothing wired in sends once, as the run starts.

| Block             | Inputs           | Outputs        | What it does                                                                                                   |
| ----------------- | ---------------- | -------------- | -------------------------------------------------------------------------------------------------------------- |
| String            |                  | `Text`         | Sends its text.                                                                                                |
| Bool              |                  | `Bool`         | Sends `true` or `false`.                                                                                       |
| Number            |                  | `Number`       | Sends its number; Postman's file keeps it as text, `"1000"`, and preman reads either.                          |
| Null              |                  | `Null`         | Sends `null`.                                                                                                  |
| Select            | `Data`           | `Selected`     | Sends what `Data` holds at its path, written as a request variable's: `body.data.token`, `items[0]`.           |
| Now               |                  | `Milliseconds` | Sends the time it fires, in milliseconds since 1970.                                                           |
| Date              |                  | `Milliseconds` | Sends midnight UTC of its day, in milliseconds since 1970.                                                     |
| Date & Time       |                  | `Milliseconds` | Sends its date and time, read as UTC, in milliseconds since 1970.                                              |
| List              | its wired items  | `List`         | Sends its items in order, each its own value or read from a wire.                                              |
| Record            | its wired fields | `Record`       | Sends an object of its fields, each its own value or read from a wire. Two fields with one key do not compile. |
| Create Variable   | `Data`           |                | Keeps `Data` under its name for the Get Variable blocks that read it.                                          |
| Get Variable      |                  | `Value`        | Sends what the Create Variable it names kept.                                                                  |
| Template          | its variables    | `Text`         | Writes its variables into `{{name}}`, `{{a.b}}` and `{{#list}}…{{/list}}`; in JSON mode sends the parsed JSON. |
| Get Configuration |                  | `Value`        | Sends one of the flow's configurations.                                                                        |

**Dates are numbers.** Now, Date and Date & Time send milliseconds since 1970, as Postman does, so
FQL's date functions and a script's `new Date(ms)` read them directly. A date or a time is UTC, never
the machine's zone; the card says so beside the field.

**Variables.** A Get Variable waits for the Create Variable it names, as if a wire joined them: it
never runs first, it is skipped when the Create Variable is, and inside a loop it reads the value of
its own pass. A Get Variable whose Create Variable is outside a loop sends once, and the loop reuses
that value on every pass, the way a wire from outside a loop does. A Get Variable that names no
block, or a block that is not a Create Variable, does not compile.

**Configurations.** A configuration lives in the flow file where Postman keeps it: its name and type
under `flow.config.definitions`, its value in the file's `lockbox`. A value may hold
`{{variables}}`, which come from `--var`, then the run's environment; one neither has stops the run
and names it. A Number or Bool configuration is read as one. The same configuration may be read
inline, as a request variable or an Evaluate variable whose value is `@global/<id>`. preman does not
hide a secret configuration's value.

## Mock server

`preman mock` answers HTTP calls with the workspace's saved examples and keeps every call it
receives, answered or not (record 122). One port is both a mock of an API and a receiver for its
webhooks. The desktop app runs the same listener from its Mock server pane, and an agent can run it
over MCP.

| Command                               | Behavior                                                                                                   |
| ------------------------------------- | ---------------------------------------------------------------------------------------------------------- |
| `mock [<request or folder>]`          | Listen until Ctrl-C and print one line per call. A selector limits the routes to those requests' examples. |
| `mock routes [<request or folder>]`   | Print what would answer each call, then the conflicts. Nothing listens.                                    |
| `mock calls`                          | The calls kept for this workspace, oldest first, the newest 50 unless `--limit` says otherwise.            |
| `mock calls <id>`                     | One kept call whole: its head, headers and body, the answer it got and how long it took.                   |
| `run <request> --save-example <name>` | Send the request, then keep the response it got as a new example of that request.                          |
| `mock <mock>`                         | Run a [code mock](#code-mocks) until Ctrl-C.                                                               |
| `mock list`                           | The code mocks under `postman/mocks/`, with what keeps any from running.                                   |
| `mock endpoints <mock>`               | The `// @endpoint` comments of a code mock's default script, with their lines.                             |
| `mock state <mock>`                   | What a code mock keeps in `pm.state`, by session.                                                          |
| `mock state <mock> delete <key>`      | Forget one value of a session, `shared` unless `--session` says otherwise.                                 |
| `mock state <mock> clear`             | Forget every value of every session, or of `--session`'s.                                                  |

| Option                    | Behavior                                                                                       |
| ------------------------- | ---------------------------------------------------------------------------------------------- |
| `-e, --env <name>`        | The environment the examples' URLs resolve `{{variables}}` from.                               |
| `--port <n\|auto>`        | The port to listen on. The default, `auto`, takes a free one from the system.                  |
| `--host <address>`        | The address to listen on. The default is `127.0.0.1`; any other is reachable from the network. |
| `--delay <ms>`            | Wait this long before every answer.                                                            |
| `--unmatched <status>`    | Answer a call no example matches with this status instead of `404`.                            |
| `--unmatched-body <file>` | ... and with this file as its body, as JSON when it parses as JSON.                            |
| `--follow`                | With `mock calls`, keep printing calls as they are kept.                                       |
| `--limit <n>`             | With `mock calls`, the newest `n`.                                                             |
| `--as-command`            | With `mock calls <id>`, print the `curl` that sends the call again.                            |
| `--scenario <name>`       | With a code mock, the scenario a call without `x-mock-scenario` gets.                          |
| `--seed <n>`              | With a code mock, fix the dice of its `chaos` conditions.                                      |
| `--session <name>`        | With `mock state … delete` and `clear`, the session.                                           |
| `--json`                  | With `mock`, one JSON object per call (NDJSON); with `routes` and `calls`, the result as JSON. |

`mock` prints `listening on http://127.0.0.1:53412 (5 routes, 1 conflict)` to standard error, then
one line per call to standard output: the time, the method, the path, the status, and what answered
(`Login › Signed in`, `no route`, `ambiguous: …`, `refused: foreign host`). Routes reload when a
request, example or environment file changes; a reload that fails keeps the old table and prints
why. The first Ctrl-C stops accepting calls and gives those in flight 2 s to finish; a second quits
at once.

### Examples

An example is a Postman v3 `http-example` file beside its request, read as Postman's Local View
writes it:

```text
postman/collections/admin/Login.request.yaml
postman/collections/admin/.resources/Login.resources/examples/Signed in.example.yaml
```

```yaml
$kind: http-example
name: Signed in
request:
  method: POST
  url: "{{base_url}}/login"
response:
  statusCode: 200
  headers:
    content-type: application/json
  body:
    type: json
    content: '{"token":"t-1"}'
order: 1000
```

`response.statusCode` is required. `request.method` falls back to the request's own method, and an
example whose request has no URL is skipped with a warning, as is one under `/__preman/`. A file
that does not have this shape stops `mock` and `mock routes` with exit `1`, naming the file and the
field. The request lists and the sidebar never show examples: they live under `.resources`.

### Routes

A route is an example's method, path and query. The URL's `{{variables}}` resolve from the
environment, the collection's variables and the globals, in that order, and the origin is dropped:
`{{base_url}}/login` is `/login` whether or not `base_url` has a value. A segment that is still a
`{{variable}}`, or that is written `:name`, matches any one segment. The query parameters in the
URL and the request's enabled `queryParams` are the ones a call must carry.

A call matches a route when:

- the method is the same, in any case;
- the path has the same segments after percent-decoding, with one trailing slash dropped, and in
  the same case;
- every query parameter of the route is in the call with the same value; the call may carry more.

The most specific route wins: literal segments over wildcards, from the left, then more required
query parameters. Among one request's examples on a route, the first by `order`, then file name, is
the default. Two requests whose examples are equally specific for a call are a conflict: the call
is answered `500` with the candidates listed, never with one picked. `mock routes` lists each
conflict before any call arrives.

### Headers a call can send

| Header                                  | Effect                                                                                                            |
| --------------------------------------- | ----------------------------------------------------------------------------------------------------------------- |
| `x-mock-response-name: <name>`          | Only the examples of that name answer. Picks one request out of a conflict.                                       |
| `x-mock-response-code: <status>`        | Only the examples with that status answer; the first by `order` wins.                                             |
| `x-mock-match-request-body: true`       | Only the examples whose saved request body equals the call's. JSON is compared as JSON; content types must agree. |
| `x-mock-match-request-headers: <names>` | Only the examples whose saved request has the same values for these comma-separated headers.                      |
| `x-preman-mock-delay: <ms>`             | Hold this one answer, at most 60000 ms. It replaces `--delay`; a value that is not a number is ignored.           |

The first four are Postman's. `x-mock-response-id` is Postman's too, and ignored: an example file
has no cloud id.

### Answers

Every answer carries `x-preman-mock`, which says what made it:

| `x-preman-mock`    | Status              | When                                                                                         |
| ------------------ | ------------------- | -------------------------------------------------------------------------------------------- |
| `example`          | the example's       | An example matched. `x-preman-mock-route` holds its file, root-relative and percent-encoded. |
| `no-match`         | `404`               | No example matched. The body names the call and up to three routes it nearly hit.            |
| `ambiguous`        | `500`               | Examples of more than one request matched. The body lists each request and example.          |
| `unmatched-answer` | `--unmatched`       | No example matched and `--unmatched` was given.                                              |
| `refused`          | `421`, `413`, `403` | A foreign `Host`, a body over 32 MiB, or the journal called from another machine.            |
| `preflight`        | `204`               | A CORS preflight no example routes `OPTIONS` for.                                            |
| `journal`          | varies              | A call under `/__preman/`.                                                                   |

A route it nearly hit is one with the same path and another method, the same path in another case,
a path one segment longer or shorter, or the same path where a query parameter or a header ruled
the example out:

```json
{
  "error": "no example matches DELETE /login",
  "method": "DELETE",
  "path": "/login",
  "near": [{ "method": "POST", "path": "/login", "request": "admin/Login (http-request)" }]
}
```

An example's answer drops the saved `content-length`, `transfer-encoding`, `content-encoding` and
`connection` headers and writes its own length. Without a saved `content-type`, the body type sets
one. A call with an `Origin` header gets `access-control-allow-origin` back, so a page can read the
answer.

### Templates

An example's body and header values are filled from the call on every answer, with Postman's forms:

| Token                                | Value                                                                                                                           |
| ------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------- |
| `{{name}}`                           | The segment a `{{name}}` or `:name` route segment matched.                                                                      |
| `{{$body}}`, `{{$body 'path'}}`      | The call's JSON body, or the value at a dot path in it (`'user.id'`, `'items.0'`): a string as its text, anything else as JSON. |
| `{{$queryParams 'name'}}`            | A query parameter of the call.                                                                                                  |
| `{{$headers 'name'}}`                | A header of the call, in any case.                                                                                              |
| `{{$pathSegments 'n'}}`              | The call's `n`th path segment, from `0`.                                                                                        |
| `{{$randomUUID}}`, `{{$timestamp}}`… | Postman's dynamic variables, new on every answer.                                                                               |

Each lookup takes a default as a second argument, used when the call has no such value:
`{{$body 'user.name' 'guest'}}`. A token preman does not know, or one left unclosed, is answered as
written.

### The journal

The listener serves its own recent calls under `/__preman/`, so a test can assert that a call
arrived without a sleep. Only calls from this machine are answered; another machine gets `403`.

| Call                     | Answer                                                                  |
| ------------------------ | ----------------------------------------------------------------------- |
| `GET /__preman/calls`    | `{"calls": [...]}`, oldest first, the last 1000 calls of this listener. |
| `DELETE /__preman/calls` | `204`. The journal is empty; the history keeps its copy.                |
| `GET /__preman/routes`   | The route table, as `mock routes --json` prints it.                     |

`GET /__preman/calls` takes `method`, `path` (exact, or a prefix ending in `*`), `since` (only calls
after this id), `limit`, and `wait` (milliseconds, at most 30000). With `wait`, the answer is held
until a call that passes the other filters arrives, or the time is up and the answer is
`{"calls": []}`. A journal call is not itself kept. Each call is the same object `mock --json`
prints: `id`, `at`, `method`, `path`, `query`, `headers`, `body` with `bodyEncoding` (`text` or
`base64`), `bodySize`, `clipped`, `remote`, `answer`, `status`, `durationMs` and `response`.

### What is kept

Every call the mock answers, the journal's aside, is kept in `history.sqlite` with the answer it
got: the newest 1000 calls and 64 MiB per workspace, a body clipped at 1 MiB. `PREMAN_HISTORY=off`,
or history turned off in the app, keeps them only in the running mock's journal.

### Saving an example

`preman run <request> --save-example <name>` sends one HTTP request and writes what came back as
`<name>.example.yaml` beside it: the request's own method, URL, headers, query and body, and the
response's status, headers and body. The desktop's Save as example writes the same file from a
response or from a captured call. The file is new and written atomically; the request file is not
touched; a name the request's examples already use is refused with a free one suggested; and the
new example goes after the others by `order`, so the default answer stays what it was. A folder, a
collection or a gRPC request is exit `1`, as is a request that got no response.

### Code mocks

A code mock is Postman 12's mock written as a script, read from Postman's own files (record 126):

```text
postman/mocks/<folder>/config.yaml        or config.yml: the manifest
postman/mocks/<folder>/default.js         the default scenario's script
postman/mocks/<folder>/<scenario>.js      one per other scenario
postman/.dependencies/mocks/…             mocks pulled in as dependencies, run but never edited
```

The manifest needs `name`. preman reads `slug`, `id`, `port`, `enableSession` and `scenarios`, each
scenario with `name`, `path` (or `handler`), `default` and `conditions`. A scenario without a path
runs `./<name>.js`, the default `./default.js`; a repeated name is dropped with a warning; the first
scenario marked `default: true`, else the first, is the default. preman never writes on reading: a
manifest without an `id` stays without one, and the key preman files the mock's state under is its
folder instead. The old flat `<name>.mock.json` files are a `mock-legacy` lint warning, not run.

`mock <mock>` takes a mock's `slug`, folder name or `name`, in that order; a name two mocks share,
or one that names both a code mock and requests, is exit `1` listing them. The mock listens on the
manifest's `port`, else the first free port from 4500, unless `--port` says otherwise, and sets
`process.env.PORT` to it. It prints
`listening on http://127.0.0.1:4500 (code mock cart-api, scenario default, 3 endpoints)` to standard
error, then a line per call ending with the mock and scenario that answered (`cart-api › flaky,
error 503`), and under it what the script wrote during the call. A saved script or manifest reloads
the mock between calls; `pm.state` stays, the script's module variables do not, and a script that
no longer loads keeps the old one answering.

| Call header               | Effect                                                                                                                                |
| ------------------------- | ------------------------------------------------------------------------------------------------------------------------------------- |
| `x-mock-scenario: <name>` | The scenario that answers. Missing or unknown, the default answers; the answer then carries `x-preman-mock-unknown-scenario: <name>`. |
| `x-mock-session: <name>`  | With `enableSession: true`, the call's own `pm.state`: 1 to 128 letters, digits, `_` or `-`, not `shared`, `seed` or `sim-…`.         |

A script's answer carries `x-preman-mock: script` and `x-preman-mock-scenario`. Before the script
runs, the scenario's conditions apply, as Postman applies them:

| Condition                                  | Answer                                                                                                       |
| ------------------------------------------ | ------------------------------------------------------------------------------------------------------------ |
| `rate_limit: {requests_per_minute: n}`     | `429` with `Retry-After` past `n` calls in 60 s, counted per scenario.                                       |
| `error: {status_code: s}`                  | `s`, with `{"error": {"message": "Service Unavailable", "statusCode": 503}, "scenario": "flaky"}`.           |
| `chaos: {failure_rate: p, status_code: s}` | `s` (`500` by default) for `p` percent of calls, with `"chaos": true` in the error. `--seed` fixes the dice. |
| `latency: {delay_ms: n}`                   | The script's answer, `n` ms later.                                                                           |

Another condition is a `mock-condition-unknown` lint warning and does nothing. `overrides.bypass`
and `origin` are Postman's forwarding to a real API: a `mock-ignored` lint warning, and the script
answers.

| What the script does                     | Answer                                                                                                                  |
| ---------------------------------------- | ----------------------------------------------------------------------------------------------------------------------- |
| throws, or its promise rejects           | `500` `{"error": "Handler error", "message": "<its message>"}`                                                          |
| never ends the response                  | `504` `{"error": "Handler did not respond"}`, at once when nothing is left to wait on, else after 30 s with `timeoutMs` |
| runs 5 s without a pause, or past 64 MiB | `500`; the next call gets the script loaded afresh                                                                      |
| names a scenario whose file is missing   | `500` `{"error": "scenario_handler_missing", "scenario": "<name>"}`                                                     |

Calls into one code mock run one at a time: a handler that waits on a timer holds the next call
until it answers. In Postman's Node the next call would run meanwhile. A response is sent whole at
`res.end()`; chunks written before it are not streamed.

A script runs in the script sandbox with `require` for `assert`, `buffer`, `crypto` (hashes, HMACs,
random bytes and UUIDs), `events`, `http` (`createServer` only), `path`, `querystring`, `timers`,
`url` and `util`, with or without `node:`, and the libraries a request script can require. Any other
`require` keeps the mock from starting, named with its line by `mock list` and as a
`mock-needs-node` lint warning. `pm` holds `state`, `environment`, `globals` (both start from
`-e`), `test` and `expect`; `pm.mock` and `pm.datasets` throw. `req.body` is the call's body, read
whole: parsed JSON for a JSON content type, else text; `data` and `end` events deliver it too.

`pm.state`'s methods all return promises: `get`, `set`, `delete`, `has`, `keys`, `size`, `toObject`,
`clear`, `reset`, `increment(key, by = 1)` (the new value), `push(key, ...values)` (the new length)
and `addToSet(key, value)` (whether it was added). A value is JSON, at most 1 MiB, and a session
holds at most 16 MiB. The values are kept in `history.sqlite` per workspace, mock and session, and
read when the mock starts; `PREMAN_HISTORY=off` keeps them only while it runs. Clearing the calls
never clears the state.

## Exit codes

| Code | Meaning                                                                     |
| ---- | --------------------------------------------------------------------------- |
| `0`  | Success                                                                     |
| `1`  | Usage, configuration, request preparation, or script error                  |
| `2`  | A gRPC status other than `OK`, or an HTTP request that received no response |
| `3`  | A gRPC response whose `return_code` is not `OK`, or a non-2xx HTTP response |
| `4`  | The call and payload succeeded, but a `pm.test` assertion failed            |

A collection run returns its worst result in this order: `1`, `2`, `3`, `4`, `0`.

Codes `3` and `4` separate a business rejection from an assertion failure, which is useful in CI.

A SQL request uses `2` when the server cannot be reached, TLS fails or the statement runs past its
timeout, and `3` when the server refuses the statement: a syntax error, a missing table, or a write
in a read-only request. A rollback and a result cut at `rowLimit` are `0`. See
[Querying a database](guide/sql.md#exit-codes).

`import` uses only `0` and `1`. A refused paste, an unfenced one, an unknown format, a missing or
ambiguous `--into`, and a workspace with no collection are all `1`. Nothing is written on a `1`.

`copy` uses only `0` and `1`, and for a stronger reason: it never sends, so there is no transport
outcome for a `2`, `3` or `4` to describe. An ambiguous selector, a group selector, a request kind
with no runner, an unresolved `{{token}}`, and a method whose schema will not load are all `1`.

`flow run` uses all five, for the worst outcome of any node: `1` when the flow cannot be read or
does not wire, a node is stuck on an input nothing will feed, or a loop reached `--max-loop`; `2` a transport failure, which
includes a run that timed out or was cancelled; `3` a business `return_code`; `4` a failed
`pm.test`. A run that ends idle, with only listening nodes left, is `0`. `flow list`, `kinds`, `runs`
and `log` use only `0` and `1`; `flow lint` is `1` when any flow it reads has a problem, and a
warning alone keeps `0`.

`mock` uses `0`, `1` and `2`: `0` when Ctrl-C stopped it, `1` for a bad selector, example file,
environment or option, and `2` when the port is in use or the address is not available on this
machine. `mock routes` and `mock calls` use only `0` and `1`; a conflict is printed, not an error,
and a call that is no longer kept is `1`. A code mock that needs Node, is given a `--scenario` it does
not have, or whose default script does not load is `1`. `mock list`, `mock endpoints` and `mock state`
use only `0` and `1`; deleting a key the session does not keep is `1`.

`migrate` uses only `0`, `1`, and `2`. Postman Desktop not running, a missing or ambiguous
`--workspace`, a missing `--out`, a destination that is not empty, and a name no filesystem accepts
are all `1`. A proxy that refused the call, or a response `preman` could not parse, is `2`.

## gRPC

Unary, server-streaming, client-streaming and bidirectional methods all run. Which one a request
is comes from its method's schema, not from the request file: every gRPC request is one
`$kind: grpc-request`.

### Streaming methods

A client-streaming or bidirectional request's `message.content` is one object or a JSON array of
them. An array is sent element by element, in order, and then the request ends its side of the
stream (half-close); one object is sent as one message. An array on a unary or server-streaming
method is refused when the message is encoded, as it always was, and `preman lint` reports it as
`grpc-message-array`
([ADR 128](decisions/128-a-grpc-stream-is-a-request-whose-messages-are-frames.md)).

The CLI prints each received message as pretty JSON as it arrives, then a status line that counts
them, such as `✓ OK · 3 messages 10ms`. `--verbose` labels the sent messages `↑ sent` and the
received ones `↓ received`, and adds the metadata and the trailers. A unary call prints as it
always did.

The response of a stream is the JSON array of the messages it received, newest last. It keeps the
newest 10,000 messages that fit in 10 MiB, as a Kafka read does; when earlier ones were dropped the
run warns `N earlier messages were left out of the response; scripts and the report see the newest
M`. `onMessage` runs once per received message, with `pm.message` and `pm.response.messages` holding
that one message; while it runs, the next message is not read. `afterResponse` and its tests run
once, when the stream ends, with `pm.response.messages` holding every kept message. A stream's
`return_code` is read from its last received message.

The JSON report of a stream has `messages` (the kept messages), `sent`, `received` and `leftOut`
(the counts) in place of a unary call's `response`.

`--timeout-request` covers the whole call of a stream and is sent to the server as `grpc-timeout`.
The desktop app, MCP and flows bound only the wait for the response headers and send no
`grpc-timeout`, so an open stream lasts until the server ends it or you cancel it.

Ctrl-C during `preman run` cancels the request in flight, for any request, and prints
`cancelling the request; Ctrl-C again to quit at once`; a second Ctrl-C exits `2` at once. A
cancelled stream is a finished one: its status is `CANCELLED`, it warns
`the stream was cancelled after N messages`, `afterResponse` and its tests run on what arrived, and
the exit code is decided as for an `OK` stream. A cancelled unary call still exits `2`.

A stream that ends with a status other than `OK` is refused like a unary call
([When the call is refused](#when-the-call-is-refused)), whatever it received first.

In the desktop app a stream's Body tab is a stream viewer: one row per message, `↑ sent` and
`↓ received`, newest first, with a header that counts them. Send on a client-streaming or
bidirectional request opens an interactive stream: the request's messages are sent and the stream
stays open, the Message editor's toolbar shows **Send message**, which sends what the editor holds,
and **End streaming**, which half-closes, and the request bar's Send stays **Cancel** until the
stream ends. A message that does not encode fails that send, not the stream. The CLI, MCP and flows
always half-close after the request's messages.

### Server reflection

```yaml
schema:
  source: reflection
```

A request with `schema.source: reflection` carries no schema of its own: each time it runs, preman
asks the server for the files that define its service through the gRPC server reflection service,
`grpc.reflection.v1` and then `grpc.reflection.v1alpha` when the server does not implement v1. The
reflection call carries the request's resolved metadata, its `auth` included, and runs within the
request's timeout. `google/protobuf/*` files the server does not send are filled in from the copies
preman ships. `schema.location` and `methodDescriptor` are left as they are and not read. Postman's
own spelling of a reflected request is not known; this is preman's
([ADR 129](decisions/129-server-reflection-is-asked-at-run-time-and-never-written.md)).

`preman run <request> --reflect` asks the server for one run whatever the request declares, and
cannot be combined with `--proto` or `--descriptor`. Nothing the server answers is ever written:
not a `.proto`, not a `methodDescriptor`
([ADR 006](decisions/006-never-regenerate-methoddescriptor.md)).
The target line of such a run ends in `schema reflection`, and the JSON report's `schemaSource` is
`reflection`, beside `proto-file` and `descriptor`.

| What went wrong                                    | What `preman` prints                                                                                              | Exit |
| -------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------- | ---- |
| The server cannot be reached, or does not reflect  | `server reflection failed: 12 UNIMPLEMENTED`, and `the server may not serve reflection; declare a .proto instead` | `2`  |
| The server reflects, but not the request's service | `service "pkg.Service" is not served by host:port`, and the services it does serve                                | `1`  |

A CLI run asks a server once per service, TLS setting and metadata, and reuses the answer for the
other requests of the run. The desktop app keeps the answer while the workspace is open; the
method picker's **Ask the server again** drops it. A failure is never kept. `preman lint` cannot
check the method of a reflected request offline, and warns `grpc-schema-reflection` instead of
`grpc-method-unknown`.

### Schema resolution

The request's `schema.location` `.proto` file is preferred. Include directories are derived from
the specifications listed in `.postman/resources.yaml`, allowing root-relative imports such as:

```proto
import "asset/asset-exchange-v2-common.proto";
```

If the file is missing or cannot be loaded, `preman` falls back to the base64 `methodDescriptor`
stored in the request and prints a warning. The descriptor is a snapshot from when the request was
saved and may be stale or contain only one method. `--descriptor` forces this path.

`--proto <file>` replaces both for one run: the file is loaded with no descriptor fallback, its
`--import-path` directories come first among the include directories, and nothing is written.
`preman protos --check` compiles every declared spec the same way and exits `1` if any fails; `preman
lint` reports a `methodPath` its compiled proto lacks as `grpc-method-unknown`
([ADR 089](decisions/089-the-cli-names-a-proto-for-one-run.md)).

A path under `/Users/Shared/postman-protos` — in `localResources.specs` or in a request's
`schema.location` — is a declaration rather than a literal location, and it is read against two
roots. The link is one. The other is the checkout the workspace itself is in, used when the link's
name is that checkout's own directory name and the file is actually there, so a workspace committed
inside the repository whose protos it declares resolves them on a clone with no links at all. A file
absent from that checkout falls through to the link, a name that is not the checkout's directory name
never matches, and include directories climb to whichever of the two roots answered. `preman protos`
says a spec came from the checkout only when the link did not hold it too, so the machine the link
was made on prints what it always printed; nothing about what is _written_ changes, including from
the app's method picker.

### Target resolution

The target is selected in this order:

1. `--url`
2. The interpolated request `url`
3. `localhost:<grpc.port>` from `config/application-local.yml`
4. `localhost:9090`

TLS is inferred from a `grpcs` or `https` scheme, port `443`, or a `.zalopay.vn` hostname. Use
`--tls` or `--plaintext` to override the inference.

A target needs a port. The one exception is a `grpcs` or `https` scheme without a port, which
dials `443`; a port written after it is always kept.

### When the call is refused

A non-`OK` status exits `2` and prints the status name, the server's message and the trailers. The
desktop app shows the same three things in place of the response body, under a headline naming what
that status means. An HTTP 4xx or 5xx is not this case: it has a body, and the body is shown as the
server sent it.

### Authentication

gRPC uses the same `auth` block and the same supported types as HTTP, rendered into call metadata.
`bearer` and `basic` become an `authorization` entry; `apikey` becomes an entry named after its key.
Metadata keys are lowercased, since gRPC treats them case-insensitively.

gRPC has no query string, so `apikey` with `in: query` is skipped with a warning. An `authorization`
entry written directly in the request's `metadata` wins over the `auth` block and produces a
warning, mirroring the HTTP header rule.

## HTTP

HTTP requests use the same selectors, variables, scripts, cookie jar, output, and exit codes as
gRPC requests.

### Target and URL

The interpolated request URL must contain an origin. An empty or path-only URL is an error that
names unresolved variables and suggests `--url <origin>`.

For HTTP, `--url` replaces only the scheme, host, and port. The request's path and query remain
unchanged. A path supplied in `--url` is ignored with a warning.

### Headers and query parameters

`headers` and `queryParams` accept either a YAML map or Postman's array of
`{key, value, disabled}` entries. Disabled entries are dropped. A header whose interpolated value
is empty is treated as unset.

When a query key exists in both the URL and `queryParams`, the URL value wins and a warning names
the skipped key.

### Authentication

Supported authentication types are:

- `noauth`
- `bearer`
- `basic`
- `apikey`, in a header or query parameter

Each type reads its own credential keys: `bearer` reads `token`, `basic` reads `username` and
`password`, and `apikey` reads `key`, `value` and `in` — where `in: query` puts it in the query
string and anything else puts it in a header named by `key`. `credentials` is accepted as a map or
as a list of `{key, value}` entries, because a workspace migrated from Postman's cloud is written
in the second shape; the desktop app writes back whichever shape it found.

The `auth` block takes precedence over an authored header, following Postman, whose authorizers
remove the header before adding their own. An enabled `Authorization` header — or, for `apikey`, a
header named by the block's own `key` — is replaced in place under the name the block renders, any
further enabled entry of that name is removed so the wire never carries two, and a warning names
what was replaced. Disabled entries are left alone. `noauth`, an absent block, and a block whose
token renders empty change nothing, so the authored header is sent exactly as written. gRPC does
the same to its metadata, except that a replaced entry moves to the end of the map and takes a
disabled entry of the same name with it. Unsupported authentication types are errors.

Authentication is inherited, following Postman v2.1. A request with no `auth` key inherits from the
nearest ancestor that declares one; a request that must be unauthenticated writes
`auth: {type: noauth}` explicitly. Inherited authentication produces a warning naming its origin,
because silent authentication is how a stale token turns into an unexplained `401`.

### Bodies

A text body is sent verbatim. It is not parsed and serialized again, and a body on `GET` is not
discarded. `content-type` is inferred from `body.type` only when the request does not provide one.

| `body.type`                                                | Source                                  | Wire body                                         | Default content type                                              |
| ---------------------------------------------------------- | --------------------------------------- | ------------------------------------------------- | ----------------------------------------------------------------- |
| absent, `raw`, `json`, `text`, `xml`, `html`, `javascript` | `content`                               | Interpolated text                                 | Inferred for the named text types                                 |
| `urlencoded`                                               | structured `content`, or text `content` | Percent-encoded fields, or authored text verbatim | `application/x-www-form-urlencoded`                               |
| `formdata`                                                 | a list of parts in `content`            | Multipart bytes in authored order                 | `multipart/form-data` with a generated boundary                   |
| `file`                                                     | `file.src`                              | File bytes                                        | Inferred from the extension, otherwise `application/octet-stream` |
| `graphql`                                                  | `graphql`                               | JSON containing `query` and parsed `variables`    | `application/json`                                                |

Unknown body types still send string `content`, but produce a warning and no generated
`content-type`. A mode with no usable source sends no body.

A body is `type` and `content`, as the
[Postman collection format](https://github.com/postmanlabs/postman-plugin/blob/main/skills/collection-schema-v3/reference/http.md#request-body)
writes it. A `urlencoded` body's `content` is a list of fields or a map of key to value:

```yaml
body:
  type: urlencoded
  content:
    - key: clientid
      value: "11"
    - key: sig
      value: "{{sig}}"
```

Each value is interpolated on its own and then percent-encoded, so a resolved variable containing
`+`, `/`, or `=` survives the trip. Fields keep their authored order, and `disabled: true` entries
are dropped. A form with no fields sends no body at all. Structured `content` under a text
`body.type` is an error. A `urlencoded` body written as a string is still sent verbatim.

A `formdata` body's `content` is a list of text and file parts:

```yaml
body:
  type: formdata
  content:
    - key: description
      type: text
      value: "Receipt for {{customer}}"
    - key: receipt
      type: file
      src: ./fixtures/receipt.pdf
      contentType: application/pdf
```

Text values and file paths are interpolated. A file part's `src` may be a list of paths, which
sends one part per file under the same key. File parts infer their content type from common file
extensions when `contentType` is absent. Quotes and backslashes in field names and filenames are
escaped. An explicit request `Content-Type` always wins; for multipart this produces a warning
because an authored header without the generated boundary will break the request.

Earlier versions of preman read the fields from `body.urlencoded` and the parts from
`body.formdata`. Those keys still work and win over `content` with a warning, but Postman drops
them and sends no body, so `preman lint` asks to rename them to `body.content`.

A binary body uses the same path rules and sends the file unchanged:

```yaml
body:
  type: file
  file:
    src: ./fixtures/pixel.png
```

GraphQL variables are a JSON string in the workspace format. They are parsed before the request is
sent, and invalid JSON is an exit-code `1` error naming the request:

```yaml
body:
  type: graphql
  graphql:
    query: "query Receipt($id: ID!) { receipt(id: $id) { id } }"
    variables: '{"id":"{{receipt_id}}"}'
```

#### Files and the working directory

Relative `src` paths resolve from the workspace root by default, independent of the shell's current
directory. `--working-dir <path>` selects a different base. This deliberately differs from newman,
which defaults to the process working directory.

Files outside the working directory are rejected, including symlinks inside it that resolve to an
outside path. Use `--insecure-file-read` for a workspace that intentionally reaches elsewhere.
This safe default is the inverse of newman's permissive `--no-insecure-file-read` behavior.

Uploads are buffered in memory so redirects can replay exactly the same bytes. Upload size is
therefore bounded by available memory. File selection and reading happen before pre-request
scripts, so scripts cannot inspect or change structured multipart fields or the selected upload
file. A script can still replace the whole prepared body by changing `pm.request.body.mode` or
`pm.request.body.raw`.

Binary and multipart request bodies are represented as `<N bytes>` in verbose and JSON reports
rather than decoded as text.

### Cookies, redirects, and compression

Each run has an in-memory cookie jar. Collection runs share it across requests, and
`pm.sendRequest` uses the same jar. Domain and path matching follow RFC 6265. `HttpOnly` cookies are
visible through `pm.cookies`; `Secure` and `SameSite` are recorded but not enforced.

Redirects are followed for up to five hops. `authorization` and `cookie` are removed when the
origin changes. Reaching the limit produces a warning. `--verbose` prints the redirect chain.

`gzip`, `deflate`, and Brotli responses are decoded before scripts receive them.

A response that stops before it is complete is a transport failure, not a short body. Whether the
peer hung up mid-message or the per-request deadline fired while bytes were still arriving, preman
reports no response and exits `2`. A half-read body is never handed to a script to assert against,
and never printed as though it were the whole thing.

### Streaming responses

A `text/event-stream` response is read as it arrives **in the desktop app**, which shows each
server-sent event as its own row while the stream is still open. `preman run` does not: the CLI
buffers the whole response like any other, so `--timeout-request` stays a hard ceiling and a run
that never ends cannot wedge a pipeline. A stream that outlives that deadline is reported as a
timed-out request, not as the part of it that arrived. The same request therefore behaves
differently in the two front ends, deliberately; see
[Decision 052](decisions/052-a-stream-is-a-response-in-parts.md).

Where the app does stream, the per-request deadline stops applying once the response head arrives.
What ends the request is the server closing it, the connection dying, or Cancel. A stream that ends
before the server closed it still reports its status and the bytes it received, and adds a warning
saying why it stopped — unlike a request cancelled before any response, which is a transport
failure.

Two cases are read buffered even in the app, because reading them live would report them wrongly: a
compressed event-stream (`content-encoding` other than `identity`), and the body of a redirect.

Scripts are unaffected. `pm.response.text()` is the whole raw stream, and `afterResponse` runs once
the stream has closed rather than per event.

## TLS and certificates

The certificate options apply to gRPC and HTTP alike, including calls made by `pm.sendRequest`.
They are inert on a cleartext target rather than an error, so a single configuration can cover a
workspace whose environments are a mix of the two.

`--ssl-extra-ca-certs <path>` reads a PEM file and trusts it **in addition to** the roots Node
already trusts. A private CA therefore does not cost you the public ones.

`--ssl-client-cert <path>` and `--ssl-client-key <path>` present a client certificate. When the
certificate file already contains the private key, `--ssl-client-key` may be omitted and the same
file is used for both halves. A key without a certificate is an error, since it cannot identify
anyone on its own. Encrypted keys need `--ssl-client-passphrase <text>`.

Certificate material is read and validated before the first call, so an unreadable path, a
mismatched pair, or a missing passphrase fails with exit code `1` naming the flag that supplied it.

`-k, --insecure` disables verification of the server certificate and nothing else. It is unrelated
to `--plaintext`, which turns TLS off entirely, so `--tls -k` is a valid combination.

A handshake failure exits with code `2` and adds a hint naming the flag that would fix it: an
untrusted chain suggests `--ssl-extra-ca-certs` or `-k`, and a hostname the certificate does not
cover reports both the host dialled and the names on the certificate.

### Workspace configuration

Defaults for a workspace live in `.postman/preman.yaml`:

```yaml
tls:
  extraCaCerts: ca/internal-root.pem
  clientCert: ca/client.pem
  clientKey: ca/client.key
  clientPassphrase: hunter2
  insecure: false
safeEval: true
protos:
  includeDirs:
    - ../third_party/proto
```

Relative paths resolve against `.postman/`, not the current directory. Every key is optional, and a
missing file is not an error. An explicit flag replaces the corresponding value from the file
outright. Run with `--verbose` to see which layer supplied each option.

`protos.includeDirs` adds directories every proto's imports are looked up in, after those derived
from the declared specs and before the bundled google protos; `--import-path` still comes first. A
path under the shared proto root resolves through its link. A directory that is not on disk is
reported by `preman protos`, failed by `preman protos --check` and warned by `preman lint` as
`include-dir-absent`. The app's Protos pane writes this list (**Add include dir…**), changing only
that key (record 090).

## Variables

Variable precedence, from lowest to highest, is:

1. Globals
2. Collection variables
3. Iteration data
4. Environment variables
5. Local variables from `--var` and script writes

`{{name}}` tokens are expanded recursively with cycle detection. Unresolved tokens are errors and
name the missing variables instead of being sent on the wire.

### Collection variables

A collection declares its variables in its own `.resources/definition.yaml`, in the shape Postman's
Local View writes:

```yaml
$kind: collection
name: payments
variables:
  - key: baseUrl
    value: https://api.example.com
  - key: legacyPath
    value: /v1
    disabled: true
```

A row with `disabled: true` or `enabled: false` is skipped. Non-string values are JSON-encoded.
Folders have no variables: a `variables:` block in a folder's definition is ignored, as it is in
Postman. A collection run, and every request inside it, reads the variables of the collection it
belongs to.

`pm.collectionVariables.set` changes a value for the rest of the run only. It is never written back
to the definition, unlike an environment change; to change the stored value, edit the definition.
The desktop app edits it from the collection's Variables tab and from the Variables pane.

### Personal environments

An environment is either shared, under `postman/environments/` and committed with the workspace, or
personal, kept outside the checkout under the user's config directory:

```text
$XDG_CONFIG_HOME/preman/workspaces/<folder>-<hash>/environments/<name>.environment.yaml
```

`$XDG_CONFIG_HOME` defaults to `~/.config`. `<folder>` is the workspace directory's name and
`<hash>` the first 8 hex characters of the SHA-256 of its absolute path, so two checkouts of the
same repository keep separate personal environments, and moving a checkout leaves its old ones
behind.

Personal environments use the same file format and are listed, selected with `-e`, and written back
exactly like shared ones. Names are unique across both kinds: creating one whose name is taken by
either kind is refused, and a name that matches one of each fails with both paths listed. In the
desktop app, the environment picker marks personal environments and creates them with
**New personal environment…**. The Variables pane's **Duplicate environment** menu copies the
selected environment, either as the same kind or as the other one; duplicating a shared environment as personal is how to fill
in private values without committing them. The copy keeps every value and comment and takes the new
name.

The Postman dynamic variable set is supported by category:

| Category              | Variables                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| --------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Common                | `$guid`, `$isoTimestamp`, `$randomInt`, `$randomUUID`, `$timestamp`                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| Text and grammar      | `$randomAdjective`, `$randomIngverb`, `$randomNoun`, `$randomPhrase`, `$randomVerb`, `$randomWord`, `$randomWords`                                                                                                                                                                                                                                                                                                                                                                                                                           |
| Lorem ipsum           | `$randomLoremLines`, `$randomLoremParagraph`, `$randomLoremParagraphs`, `$randomLoremSentence`, `$randomLoremSentences`, `$randomLoremSlug`, `$randomLoremText`, `$randomLoremWord`, `$randomLoremWords`                                                                                                                                                                                                                                                                                                                                     |
| Names and professions | `$randomFirstName`, `$randomFullName`, `$randomJobArea`, `$randomJobDescriptor`, `$randomJobTitle`, `$randomJobType`, `$randomLastName`, `$randomNamePrefix`, `$randomNameSuffix`                                                                                                                                                                                                                                                                                                                                                            |
| Addresses and phone   | `$randomCity`, `$randomCountry`, `$randomCountryCode`, `$randomLatitude`, `$randomLongitude`, `$randomPhoneFormats`, `$randomPhoneNumber`, `$randomPhoneNumberExt`, `$randomStreetAddress`, `$randomStreetName`, `$randomZipCode`                                                                                                                                                                                                                                                                                                            |
| Internet and email    | `$randomDomainName`, `$randomDomainSuffix`, `$randomDomainWord`, `$randomEmail`, `$randomExampleEmail`, `$randomIP`, `$randomIPV6`, `$randomLocale`, `$randomMACAddress`, `$randomPassword`, `$randomProtocol`, `$randomSemver`, `$randomUrl`, `$randomUserAgent`, `$randomUserName`                                                                                                                                                                                                                                                         |
| Finance and business  | `$randomBankAccount`, `$randomBankAccountBic`, `$randomBankAccountIban`, `$randomBankAccountName`, `$randomBitcoin`, `$randomBs`, `$randomBsAdjective`, `$randomBsBuzz`, `$randomBsNoun`, `$randomCatchPhrase`, `$randomCatchPhraseAdjective`, `$randomCatchPhraseDescriptor`, `$randomCatchPhraseNoun`, `$randomCompanyName`, `$randomCompanySuffix`, `$randomCreditCardMask`, `$randomCurrencyCode`, `$randomCurrencyName`, `$randomCurrencySymbol`, `$randomTransactionType`                                                              |
| Commerce              | `$randomDepartment`, `$randomPrice`, `$randomProduct`, `$randomProductAdjective`, `$randomProductMaterial`, `$randomProductName`                                                                                                                                                                                                                                                                                                                                                                                                             |
| Colours and database  | `$randomAbbreviation`, `$randomColor`, `$randomDatabaseCollation`, `$randomDatabaseColumn`, `$randomDatabaseEngine`, `$randomDatabaseType`, `$randomHexColor`                                                                                                                                                                                                                                                                                                                                                                                |
| Dates                 | `$randomDateFuture`, `$randomDatePast`, `$randomDateRecent`, `$randomMonth`, `$randomWeekday`                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| Files and images      | `$randomAbstractImage`, `$randomAnimalsImage`, `$randomAvatarImage`, `$randomBusinessImage`, `$randomCatsImage`, `$randomCityImage`, `$randomCommonFileExt`, `$randomCommonFileName`, `$randomCommonFileType`, `$randomDirectoryPath`, `$randomFashionImage`, `$randomFileExt`, `$randomFileName`, `$randomFilePath`, `$randomFileType`, `$randomFoodImage`, `$randomImageDataUri`, `$randomImageUrl`, `$randomMimeType`, `$randomNatureImage`, `$randomNightlifeImage`, `$randomPeopleImage`, `$randomSportsImage`, `$randomTransportImage` |
| Scalars               | `$randomAlphaNumeric`, `$randomBoolean`, `$randomDigit`, `$randomIntFromInterval`                                                                                                                                                                                                                                                                                                                                                                                                                                                            |

Each occurrence is evaluated independently, including repeated occurrences of the same token.
An unknown dynamic variable fails the run with suggested near-matches. This deliberately differs
from Postman, which leaves an unknown token unchanged, so unresolved braces never reach the server.

## Scripts

Scripts run in a QuickJS sandbox embedded in preman
([record 070](decisions/070-scripts-run-in-quickjs-on-bundled-library-builds.md)), in this order:

| Request event type                                       | When it runs                   |
| -------------------------------------------------------- | ------------------------------ |
| `beforeInvoke`, `prerequest`, `pre-request`              | Before the request             |
| `onMessage`                                              | Once per received gRPC message |
| `afterResponse`, `test`, `postResponse`, `post-response` | After the response             |

### Collection and folder scripts

A collection or folder declares scripts in its `.resources/definition.yaml`, and every descendant
request inherits them — including when that request is run on its own, not as part of a group.

Above the request level the event type must be prefixed with the protocol it applies to, because a
group usually holds both gRPC and HTTP requests:

| Group event type     | Equivalent request event |
| -------------------- | ------------------------ |
| `grpc:beforeInvoke`  | `beforeInvoke`           |
| `grpc:onMessage`     | `onMessage`              |
| `grpc:afterResponse` | `afterResponse`          |
| `http:beforeRequest` | `prerequest`             |
| `http:afterResponse` | `afterResponse`          |

A prefix that names the other protocol is skipped silently — that is the point of the prefix. An
_unprefixed_ type at group level is skipped with a warning, since it cannot be attributed to either
protocol. Request-level types stay unprefixed, and additionally tolerate a prefix.

Within each stage, scripts run outermost first: collection, then each folder from outermost to
innermost, then the request. The chain is not unwound on the way back out.

A throw from an inherited script aborts the whole group, as described in
[collection and folder runs](#collection-and-folder-runs). A throw from a request-level script fails
only that request. A failing `pm.test` never aborts anything, at any level — it is a result, not an
error.

Console lines, test results, and warnings from an inherited script carry their origin, in
`--verbose` and in `--json`:

```text
script log [folder ZAS]: logged in as admin
✓ token is present [collection Admin]
```

Request-level output is untagged.

### Sandbox

The sandbox provides `pm.environment`, `pm.globals`, `pm.collectionVariables`, `pm.iterationData`,
`pm.variables`, `pm.info`, `pm.request`, `pm.expect`, `pm.test`, `pm.cookies`, `pm.sendRequest`, and
the legacy `postman.setEnvironmentVariable` family.

#### Libraries

Scripts can load this fixed library set through either `require(name)` or `pm.require(name)`:

| Name                 | Purpose                                                             |
| -------------------- | ------------------------------------------------------------------- |
| `ajv`                | JSON Schema validation                                              |
| `atob`, `btoa`       | Base64 conversion packages                                          |
| `chai`               | The configured Chai instance also used by `pm.expect`               |
| `cheerio`            | HTML parsing and traversal                                          |
| `crypto-js`          | Hashing, signing, and encryption                                    |
| `csv-parse/lib/sync` | Synchronous CSV parsing; mapped to the package's modern entry point |
| `lodash`             | Collection and object helpers                                       |
| `moment`             | Postman-compatible date parsing and formatting                      |
| `tv4`                | JSON Schema draft-04 validation                                     |
| `uuid`               | UUID parsing and generation                                         |
| `xml2js`             | XML parsing and building                                            |

The libraries are built into preman itself, loaded lazily on first use, and memoised. `require()`
does not search the workspace. Any name outside the table, including `fs`, `node:fs`, and relative
paths, is rejected with the full allow-list. Lodash is additionally available as `_`, and CryptoJS
as `CryptoJS`, matching Postman's bare globals.

The sandbox also provides `Buffer`, `atob`, `btoa`, `TextEncoder`, `TextDecoder`, `URL`,
`URLSearchParams`, `Promise`, `Symbol`, `Map`, `Set`, `WeakMap`, `WeakSet`, and `RegExp` directly.
It deliberately does not expose `Function`, `eval`, `process`, `fetch`, `setInterval`, filesystem
access, or any other module loading. QuickJS has no `Intl`, so the sandbox carries an en-US one:
other locales format as en-US. Each script gets fresh built-ins, so a patched `Array.prototype`
does not reach the next script, and a script that runs past its deadline is stopped, also after an
`await`.

`--safe-eval` (or `safeEval: true` in `.postman/preman.yaml`) adds `eval`, which Postman's shared
library idiom needs:

```js
eval(pm.environment.get("lib_code"));
const key = await lib(pm).getMacKey(pm.variables.get("app_id"));
```

The flag omits the `eval` override rather than injecting the host's, so evaluated code runs in the
same realm as the script around it and sees the same allow-list. `Function` stays absent.

The sandbox is isolation by convention, not a security boundary. Library parsers and `Buffer`
increase what a script can do, and dependencies can have vulnerabilities of their own. Preman runs
the scripts checked into the workspace; trust them the same way you trust the rest of that
repository.

#### Mutable request

`pm.request` is the live request that will be sent. Request variables and dynamic variables are
interpolated first, then auth is rendered, then the pre-request script chain runs. Every script in
the chain receives the same object, so a mutation from a collection script is visible to folder and
request scripts and reaches the wire. Values deliberately written by a script are not interpolated
again.

The protocol-specific fields are:

| Protocol | Fields                                  |
| -------- | --------------------------------------- |
| HTTP     | `url`, `method`, `headers`, `body`      |
| gRPC     | `url`, `methodPath`, `metadata`, `body` |

HTTP requests do not expose `metadata`, and gRPC requests do not expose `headers`. gRPC metadata is
string-only; binary `-bin` values are not supported in scripts.

`pm.request.url` is a mutable URL object. Assigning a string to it reparses the whole URL. It has
`protocol`, `host` (an array of labels), `port`, `path` (an array of segments), `query`, `hash`, and
`toString()`. For example:

```js
pm.request.url = "https://api.example.com/v2/orders";
pm.request.url.query.add({ key: "ts", value: Date.now().toString() });
```

`headers`, `metadata`, `url.query`, `body.urlencoded`, and `body.formdata` are property lists with
these methods:

```text
add  upsert  remove  get  has  count  idx  all
each  map  filter  toObject  toJSON
```

`add` keeps duplicate keys, `upsert` replaces the first matching entry, and `remove` removes every
match. Header and metadata keys compare case-insensitively; query and form keys are case-sensitive.
Entries with `disabled: true` remain visible to scripts but are omitted from the wire.

`pm.request.body` exposes mutable `mode` and `raw` properties. `urlencoded` and `formdata` are
always property lists, including for other bodies, so calling `pm.request.body.formdata.toJSON()` is
safe. A `formdata` entry also carries its part's `type`, `src`, and `contentType`, and `add` and
`upsert` take them in the entry object:

```js
pm.request.body.formdata.upsert({ key: "clientid", value: "2", type: "text" });
pm.request.body.formdata.add({ key: "receipt", type: "file", src: "./fixtures/receipt.pdf" });
```

```js
const fields = {};
pm.request.body.urlencoded.toJSON().forEach((entry) => {
  fields[entry.key] = entry.value;
});
const sig = CryptoJS.SHA256(`${fields.clientid}|${fields.time}`).toString();
pm.request.body.urlencoded.upsert("sig", sig);
pm.request.headers.upsert("X-Signature", sig);
```

Use `pm.variables.replaceIn(text)` when a script intentionally introduces a variable token after
the normal interpolation stage:

```js
pm.request.headers.upsert("Authorization", pm.variables.replaceIn("Bearer {{token}}"));
```

Before post-response scripts run, the request is frozen. They can inspect the exact object used for
the invocation, but attempts to change its URL, method, body, headers, metadata, query, or form
fields fail with `pm.request is read-only after the request has been sent`.

Post-response scripts also receive `pm.response`. For gRPC it contains `code`, `status`, `message`,
`responseTime`, `responseSize`, `metadata`, `headers`, `trailers`, and `messages`; `pm.message`
contains the first received message. For a stream, `afterResponse` runs once at the end and
`pm.response.messages` holds every message the response kept, while each `onMessage` run sees the
message it was run for as `pm.message` and as the one entry of `pm.response.messages`
([Streaming methods](#streaming-methods)). For HTTP it contains `code`, `status`, `message`,
`responseTime`, `responseSize`, `headers`, `text()`, and `json()`.

```js
const message = pm.response.messages.idx(0);
const body = typeof message.data === "string" ? JSON.parse(message.data) : message.data;

pm.test("Transaction status is TRANS_PROCESSING", function () {
  pm.expect(body.transaction.status).to.equal("TRANS_PROCESSING");
});
```

`pm.sendRequest(request[, callback])` makes an extra HTTP request. Callback and `await` forms are
supported. Script `console` output is shown with `--verbose`. A five-second deadline bounds the
complete script, including asynchronous work.

Post-response scripts are skipped when a request receives no response. For gRPC, that means a
transport failure. For HTTP, any received status, including `401`, still runs the script.

## Tests

`pm.expect` uses Chai 5 plus Postman-style response assertions.

```js
pm.response.to.have.status(0);
pm.response.to.have.metadata("content-type", "application/grpc");
pm.response.to.have.trailer("grpc-status-details-bin");
pm.response.messages.to.include({ return_code: "OK" });
```

```js
pm.response.to.have.status(200);
pm.response.to.have.header("content-type", "application/json");

const body = pm.response.json();
pm.test("logged in", () => pm.expect(body.data.token).to.be.a("string"));
```

A failed assertion does not abort the rest of the script. All tests run, and later variable writes
still take effect. Test callbacks must be synchronous; callback-style and `async` tests fail
explicitly. `pm.test.skip` and `pm.test.todo` record skipped tests.

## Environment writeback

Variables changed by scripts are written back after post-response scripts finish. The YAML edit
preserves comments, key order, and quoting. Collection runs write once after the group completes.
Use `--no-save` to disable writeback. Only environment changes are written; collection, global,
and local changes last for the run.

## Engine protocol

The desktop app runs the same engine as the CLI, in a different process. The window holds no
workspace state and cannot call the engine directly: the page (`apps/web`, Dioxus on wasm) asks
the shell (`apps/desktop`, Tauri), and the shell asks the workspace's engine process. The contract
is the `preman-protocol` crate, the only crate the shell and the page share, and no crate of the
engine depends on it ([record 067](decisions/067-the-engine-never-depends-on-a-front-end.md)).
Its JSON is the JSON the Electron app's `protocol.ts` wrote: the same field names, the same
optional fields left out rather than `null`.

One workspace is one engine process: the app's own binary started as
`preman --engine-host <workspace>`, without a window
([record 068](decisions/068-each-workspace-engine-is-a-process-of-the-apps-own-binary.md)). The
shell writes one JSON request per line to its standard input and reads one tagged line per answer
or push from its standard output; standard error is the engine's log. Each call runs on its own
thread, so a slow `git` never holds up a body window. Opening a second workspace starts a second
process and leaves the first running for five minutes, so switching back finds a warm engine. A
process that dies is respawned up to three times before the failure is reported to the window.

The page reaches the shell through Tauri commands (`apps/web/src/bridge.rs`): `catalog` and
`git-status` for the sidebar, `engine` for a question it waits on, and `intent` for something only
an engine can do — send, save, rename, move. Intents are sent one at a time, so a rename never
overtakes the save before it; questions do not queue.

### Requests

An `EngineRequest` carries a caller-chosen `id` and a `kind`. Every request is answered exactly once
by an `EngineResponse` with the same `id`, either `{ id, ok: true, data }` or
`{ id, ok: false, error }`.

`EngineError` is a `PremanError` flattened for the wire — `message`, `details[]`, and `exitCode`.
The details are carried, never dropped: a window that shows only the first line of an engine error
is worse than the CLI.

| Kind                                                     | Resolves to                              | Purpose                                                                              |
| -------------------------------------------------------- | ---------------------------------------- | ------------------------------------------------------------------------------------ |
| `catalog`                                                | `Catalog`                                | The whole tree; pushed again on change                                               |
| `read-node`                                              | `NodeDocument`                           | One request, group, or environment file, raw text and parsed                         |
| `write-node`                                             | `NodeDocument`                           | Apply `FieldEdit[]`; comments and key order survive                                  |
| `write-text`                                             | `NodeDocument`                           | Replace the file from the raw YAML tab                                               |
| `mutate`                                                 | `MutateResult`                           | Create, duplicate, rename, move, delete, reorder                                     |
| `run`                                                    | `{ runId }`                              | Acknowledged before it starts; results arrive as pushes                              |
| `cancel`                                                 | `null`                                   | Cancel a run by `runId`                                                              |
| `variables`, `write-variable`                            | `VariableView`                           | The resolved layers, and a write that returns the re-read view                       |
| `preview`                                                | `TextPreview`                            | What a text becomes on the next run, and the tokens it misses                        |
| `plan-command`                                           | `CommandPlan`                            | A request as a cURL or grpcurl command                                               |
| `run-report`                                             | `RunReportText`                          | A finished run as `json` or `junit` text                                             |
| `list-methods`                                           | `MethodChoices`                          | The declared protos' methods, plus the request's own proto                           |
| `message-skeleton`                                       | `string`                                 | A request's body from the schema Send uses, `{{token}}` filled in                    |
| `check-text`                                             | `TextProblem[]`                          | Where an editor's text fails the parse `preman lint` runs on it                      |
| `specs`, `collect-protos`                                | see `specs.rs`                           | The declared protos and their links; the protos under a directory                    |
| `plan-specs`, `plan-conversion`                          | see `specs.rs`                           | What declaring protos would write, without writing it                                |
| `apply-specs`, `remove-spec`, `link-checkout`            | see `specs.rs`                           | Write a plan, remove a declaration, point a shared link                              |
| `plan-import`                                            | `ImportPlan`                             | What a pasted cURL or grpcurl command would write                                    |
| `grep`                                                   | `GrepResult`                             | Search the workspace                                                                 |
| `git-status`                                             | `GitStatus`                              | The tree's decorations                                                               |
| `body-head`, `-window`, `-search`, `-format`, `-release` | `BodyHead`, `BodyWindow`, …              | Read a response body that never traveled whole                                       |
| `mock-start`, `mock-stop`                                | `MockState`                              | Start or stop the workspace's mock server; a failed start is a `failed` state        |
| `mock-status`, `mock-routes`                             | `MockStatus`, `MockRouteTable`           | The state with the calls kept since it started; the route table                      |
| `mock-call`, `mock-clear`                                | `CapturedCall`, `null`                   | One kept call by `callId`, its bodies cut at 256 KB; forget the kept calls           |
| `save-example`                                           | `SavedExample`                           | Write a response or a captured call as a new example of a request                    |
| `code-mocks`                                             | `CodeMockList`                           | The code mocks and the files that are not one                                        |
| `code-mock-start`, `code-mock-stop`                      | `CodeMockState`                          | Start or stop one code mock, by `mock` key; the shell fills `kept` from the history  |
| `code-mock-status`, `code-mock-call`, `code-mock-clear`  | `CodeMockStatus`, `CapturedCall`, `null` | Its state, calls and log lines; one call; forget the calls                           |
| `code-mock-state-read`, `-delete`, `-clear`              | `MockStateValue[]`, `bool`, count        | Its `pm.state`; `null` from a stopped mock, which the shell answers from the history |
| `code-mock-source`, `code-mock-save`                     | `CodeMockSource`, file                   | Read or write a scenario's script; saving reloads a running mock                     |
| `code-mock-create`, `code-mock-add-scenario`             | `CodeMock`                               | Make a mock folder, or a scenario with a copy of the default script                  |

A response body stays in the engine's body store and is addressed by handle. The page asks for
64KB windows of it, so a 200MB response never crosses into the window whole.

### Pushes

An `EnginePush` is unsolicited and has no `id`; the shell emits it to the page as the
`engine-push` event.

| Push                                | Meaning                                                                                                  |
| ----------------------------------- | -------------------------------------------------------------------------------------------------------- |
| `run-event`                         | One `RunEvent`; see below                                                                                |
| `run-done`                          | The terminal signal for a run, with `warnings`, `cancelled`, and an optional `error`                     |
| `catalog`                           | The tree, re-read after the workspace changed on disk                                                    |
| `external-change`                   | Node ids whose files changed outside the app                                                             |
| `git-status`                        | The decorations, re-read; a branch switch changes every row at once                                      |
| `degraded`                          | The workspace did not open, or the watcher cannot do its job                                             |
| `mock-state`                        | The mock server started, stopped, failed, or reloaded its routes                                         |
| `mock-calls`                        | Calls the mock server answered, in batches of at most 500 every 32 ms; the page gets them without bodies |
| `code-mocks`                        | The code mocks, re-read after a file under `postman/mocks/` changed                                      |
| `code-mock-state`                   | A code mock started, stopped or failed                                                                   |
| `code-mock-calls`, `code-mock-logs` | A code mock's calls and the lines its script wrote outside a call, batched as `mock-calls` is            |
| `code-mock-state-changed`           | One `pm.state` change, which the shell writes to the history                                             |

`run-done` always arrives, and `run-end` does not: a selector that resolves to nothing fails before
the runner emits any event at all. Anything waiting on a run waits for `run-done`.

### Run events

`RunEvent` belongs to `preman-runner`, not to the app — the same type a CLI reporter could consume;
`preman-protocol` re-exports it. Events are ordered by arrival rather than importance, so a window
paints as the run happens instead of staying blank until it ends:

`run-start` → per request `request-start`, `request-sent`, `response-head`, `response-body`,
interleaved `console`, `test`, and `side-request`, then `request-end` → `run-end`.

A streamed response is the one place `response-head` is not the last word about the exchange. It
arrives as soon as the headers do, with `streaming: true` and a `headersMs` timing but no
`durationMs`, because the exchange has not finished yet. Batches of `response-frames` follow, and
`stream-end` closes the sequence with the `durationMs` the head could not carry plus the true frame
`total`. The raw bytes still become one `response-body` afterwards, exactly as for a buffered
response, so nothing downstream has to special-case a stream to read its body.

A gRPC stream uses the same events. Each message is one frame whose event is `sent` or `received`,
whose data is the message as compact JSON and whose id is empty; frames are numbered across both
directions from 1. Its `response-body` is the JSON array of the received messages the response
kept.

`response-frames` is batched by the engine rather than emitted per event: a model streaming tokens
dispatches faster than any window can paint. A batch waits at most 32ms for company and holds at
most 500 frames. Batching changes when a frame arrives, never which, in what order, or after
`stream-end`. A batch that had to be trimmed to stay bounded says so in `dropped`, and
`stream-end.total` remains the number the runner actually dispatched.

Every variant carries `runId`, so two concurrent runs cannot be interleaved by mistake. Every
per-request variant carries `nodeId`, which is the same string as that node's `CatalogNode.id`.

### An engine that stopped

A call whose engine process is gone is answered, not left waiting: the shell answers it with an
`EngineError` whose message is `the engine stopped`, exit code `2`, and details saying the
workspace's engine process is gone and to reopen the workspace. The shell also emits
`host-failure` to the page, so a workspace that was still opening stops showing a skeleton that
will never fill. When the process is respawned, the shell emits `workspace` with the same root and
the page opens it again. After the third respawn the failure is final, and its details carry the
last lines the engine wrote.

A process the app itself released — its workspace closed and the five minutes passed — is not a
failure, and the page hears nothing of it.

Without this a dead engine is a call that never returns, which is indistinguishable from a slow
one. A timeout would answer both with the same sentence; this answers exactly the second.

### Duplicated constants

A few of the engine's constants are declared again in `preman-protocol`: `ORDER_STEP`,
`ORDER_ABSENT`, and `GROUP_DEFINITION_SUFFIX`. The page needs the numbers to plan a reorder or
decorate a row, and it may not depend on the engine crates that own them. `BODY_FORMAT_LIMIT_BYTES`
is re-exported from `preman-runner` rather than declared again.
