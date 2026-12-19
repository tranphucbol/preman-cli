# Running from the terminal

```text
preman list
preman lint [--strict]              report authored fields preman will not honour
preman run [<collection/request>]   run one request
preman run <collection|folder>      run every request in order
preman env show
preman env set <key> <value>
preman protos                       list the declared .proto files and the links they need
preman protos --check               compile each declared .proto and list its methods
preman protos link <name> <dir>     point a shared link at a checkout on this machine
preman protos unlink [<name>]       name protos in this workspace relative again, not via a link
preman import [curl|grpcurl] [--into <collection>]
                                    turn a pasted curl or grpcurl into a request
preman import [--into <collection>] -- <pasted command>
preman copy <collection/request>    print that request as a curl or grpcurl command
preman migrate --list               list the Postman cloud workspaces in reach
preman migrate --workspace <id|name> --out <dir>
preman open [<dir>]                 open the workspace in the desktop app (macOS)
preman flow run <flow>              run a Postman flow; see Flows below
preman mock [<request or folder>]   answer calls with saved examples (mock.md)
preman mock calls [<id>]            the calls the mock server kept
preman --version                    print the version
```

`preman` searches upward from the current directory for `.postman/resources.yaml` or a
`postman/collections` directory. Use `-d <path>` to point it at another repository.

## Common options

| Option                           | Purpose                                                                                                 |
| -------------------------------- | ------------------------------------------------------------------------------------------------------- |
| `-d, --dir <path>`               | Select a workspace                                                                                      |
| `-e, --env <name>`               | Select an environment                                                                                   |
| `--url <target>`                 | Override the gRPC target or HTTP origin                                                                 |
| `--var <key=value>`              | Override a variable; repeatable                                                                         |
| `--tls` / `--plaintext`          | Force TLS or cleartext                                                                                  |
| `--ssl-extra-ca-certs <path>`    | Trust an extra CA on top of the public roots                                                            |
| `--ssl-client-cert <path>`       | Client certificate for mutual TLS                                                                       |
| `--ssl-client-key <path>`        | Private key for that certificate                                                                        |
| `--ssl-client-passphrase <text>` | Passphrase for an encrypted key                                                                         |
| `-k, --insecure`                 | Skip server certificate verification                                                                    |
| `--working-dir <path>`           | Resolve request file paths from this directory; defaults to the workspace root                          |
| `--insecure-file-read`           | Allow request files outside the working directory                                                       |
| `-n, --iteration-count <n>`      | Run a collection or folder multiple times                                                               |
| `--iteration-data <path>`        | Load iteration rows from a JSON or CSV file                                                             |
| `--delay-request <ms>`           | Wait between collection requests                                                                        |
| `--timeout <ms>`                 | Set the whole-run budget when used with `--timeout-request`; `0` is unbounded                           |
| `--timeout-request <ms>`         | Set each request deadline; defaults to `600000`                                                         |
| `--timeout-script <ms>`          | Set each script deadline; defaults to `5000`                                                            |
| `--no-save`                      | Do not write script changes back to the environment                                                     |
| `--save-example <name>`          | Keep the response of one HTTP request as a new example of it ([Mock server](mock.md#saving-an-example)) |
| `--safe-eval`                    | Let scripts call `eval`; also `safeEval: true` in `.postman/preman.yaml`                                |
| `--bail`                         | Stop a collection run after the first failure                                                           |
| `-r, --reporter <name>`          | Select `cli`, `json`, or `junit`; repeat or comma-separate                                              |
| `--reporter-json-export <path>`  | Write the JSON report to a file                                                                         |
| `--reporter-junit-export <path>` | Write the JUnit report to a file                                                                        |
| `--json`                         | Alias for `--reporter json`                                                                             |
| `--proto <file>`                 | gRPC only: send with this `.proto` for one run; nothing is written                                      |
| `--descriptor`                   | gRPC only: send with the request's embedded descriptor instead of its `.proto`                          |
| `--import-path <dir>`            | gRPC only: where `--proto` and its imports are looked up; repeatable                                    |
| `--repoint`                      | `protos link` only: move a link that already points elsewhere                                           |
| `--check`                        | `protos` only: compile each declared proto; exit `1` if any fails                                       |
| `--into <group>`                 | `import` only: the collection or folder to write into; optional with one collection                     |
| `--format <name>`                | `import` only: `curl` or `grpcurl`, when the paste does not say                                         |
| `--dry-run`                      | `import` and `migrate` only: print what would be written, write nothing                                 |
| `--name <name>`                  | `import` only: name the request instead of taking the proposed one                                      |
| `--from <path>`                  | `import` only: read the pasted command from a file instead of the fence                                 |
| `-v, --verbose`                  | Show request, response, script, and transport details                                                   |
| `-h, --help`                     | Show the help                                                                                           |
| `--version`                      | Print the version                                                                                       |

Run `preman --help` for every option.

`--timeout` used to be the deadline of each call. On its own, without `--timeout-request`, it still
is, and the run keeps its default budget; preman prints a warning that says to use
`--timeout-request` instead.

`import` also takes the format as a word before its options, so `preman import curl --into acme`
reads the paste as curl, as `--format curl` does. `--into` can be left out when the workspace has
one collection.

## Colour

preman colours its output when standard output is a terminal whose `TERM` is not `dumb`, on
Windows, and when `CI` or `FORCE_COLOR` is set. A non-empty `NO_COLOR` turns colour off, whatever
else is set.

## In CI

Print the normal report while writing JUnit XML for the CI test tab:

```sh
preman run payment -r cli,junit --reporter-junit-export junit.xml
```

A collection run exits with the worst outcome it saw: `0` ok, `1` usage or config, `2` transport,
`3` a business `return_code`, `4` a failed `pm.test`. See [exit codes](../reference.md#exit-codes).

`preman run` keeps each request it sends in the history the desktop app shows. A CI job has no use
for it; set `PREMAN_HISTORY=off` to send without writing it. See [History](history.md#runs-from-the-command-line).

## Flows

A Postman flow saved in `postman/flows`, or in a folder of it, runs from the terminal too. Name it
by its path, its file name or its name; a name that flows in two folders share is an error that
lists both:

```sh
preman flow list                                   # each flow, its inputs, scenarios and problems
preman flow lint                                   # exit 1 when a flow would not run
preman flow run login-profile --input user=admin   # by file name, id, path or unique name
preman flow run login-profile -e QC                # against the QC environment
preman flow run login-profile --scenario admin -r cli,junit --reporter-junit-export flow.xml
preman flow run orders --until output --log run.ndjson
preman flow runs                                   # the kept runs, newest first
preman flow log last --node Login                  # one run read back, one node's lines
preman flow log <run-id> --follow                  # a run still going, read until it ends
preman flow kinds                                  # the node kinds preman runs
```

A run prints one line as each node's firing ends, a line every 5 s for a node that has waited
longer, and the reason it stopped last:

```text
+0.001  Start    http_url=http://127.0.0.1:18765 user=admin    ok
+0.019  Login    POST http://127.0.0.1:18765/login  200 · 2 ms  2 tests passed
+0.025  Profile  GET http://127.0.0.1:18765/profile?tab=main&page=2  200 · 0 ms  1 test passed
Completed in 25 ms. 5 nodes, 5 firings.
```

It exits as a collection run does: `1` when the flow does not compile or a node failed to read or
wire, `2` transport (also a timeout or a cancel), `3` a business `return_code`, `4` a failed test.
`--timeout` (5 minutes) bounds the run, `--idle` (30 s) ends a run whose listeners hear nothing,
`--until output` ends it at the first packet an Output node gets, and `--max-loop` (1000) is how many
times a block on a polling cycle may run. A firing inside a For or Repeat loop ends its line with its
pass, `[3/10]`.

A Request block whose "Allow scripts to update environment variables" is on writes what its scripts
set to the environment file, as `preman run` does, and prints `saved …` under its line. A block
without the setting takes the flow's default, then the workspace's, both in `.postman/preman.yaml`,
then on. When the answer is off it prints
`not saved order_no=o-42: scripts may not update the environment (from the flow)` instead.
`--no-save` turns writing off for the run, whatever any of them says.

`--log` writes every event as one JSON line as it happens. The run is kept in [History](history.md)
unless `PREMAN_HISTORY=off`, and `preman flow log` reads it back: `--node` keeps the lines of one
node, by title or id, and `--follow` keeps reading a run that is still going until it ends. The
logic and loop blocks are in [the reference](../reference.md#logic-and-loop-blocks), and
[Flows](flows.md) covers the canvas. `preman flow --help` lists every option.

## gRPC protos

A gRPC request is sent with the `.proto` its `schema.location` names. These commands work on that:

```sh
preman protos                                  # what is declared, and which links are missing
preman protos --check                          # compile each declared proto; exit 1 if one fails
preman protos link zas-spec ~/repos/zas-spec   # point a link, then compile what it serves
preman protos unlink                           # name this workspace's own protos relative, not via a link
preman run "payment/Echo" --proto echo/echo.proto --import-path src/main/proto
```

`preman protos` itself exits `0` and names the `preman protos link` commands that would repair the
missing links. `--check` and `protos link` print each failure with its `file:line:column`, and exit
`1` when a proto does not compile; `protos link` writes the link first. `--proto` tries another
`.proto` for one run and writes nothing; it cannot be combined with `--descriptor`. `--reflect` asks
the server for the schema instead, for one run, and writes nothing either; it cannot be combined
with `--proto` or `--descriptor`. A run's target line ends in `schema proto-file`, `schema
descriptor` when it fell back to the embedded descriptor, or `schema reflection`. See
[Protos](protos.md) and [Server reflection](../reference.md#server-reflection).

## What runs

- gRPC, unary and streaming, using the request's `.proto` file, its embedded descriptor or the
  server's reflection. A stream's received messages are printed as they arrive, a client or
  bidirectional stream sends the request's messages in order and then ends its side,
  `--timeout-request` covers the whole call, and Ctrl-C ends the stream with what it received so
  far. See [Streaming methods](../reference.md#streaming-methods)
- HTTP requests, including multipart form-data uploads, structured `urlencoded`, binary, and
  GraphQL bodies
- Server-sent event streams, shown event by event as they arrive in the app and buffered by the CLI
- Kafka produce from a Postman `kafka-request` in producer mode: `text`, `json`, `hex` and
  `base64` keys and values, plus protobuf and Avro (with a schema registry) through a message's
  `preman` key; the key's partition as the Java client picks it, headers, SASL `PLAIN` and
  `SCRAM`, and TLS from the same certificate options. `afterProduce` scripts read the written
  records through `pm.response.json()` and `pm.response.messages`. For a producer and a consumer
  alike, connecting waits at most 10 seconds, or the request timeout when it is shorter, and a
  refused login exits `2` at once with the broker's reason
- Kafka reads from a `kafka-request` in consumer mode, without a consumer group and without
  committing an offset: Postman's `topics`, `startPosition` and `stopAfter`, plus preman's own
  `preman` key for a read from the start of the run, a key or value filter, a read that never
  stops on a count, and protobuf or Avro decoding. `afterConsume` scripts and tests run once the
  read stops and see the newest kept records that fit 10,000 records and 10 MiB as
  `pm.response.json()`; `pm.response.read` counts the ones left out, and the summary line names
  them. A read that keeps nothing before its time is up exits `2`
- SQL requests on MySQL, TiDB, Postgres and SQLite, one statement each, through the connections in
  `.postman/connections.yaml`. A table of the rows is printed; a request with `mutationsEnabled`
  rolls back unless `--commit` is passed. See [Querying a database](sql.md)
- Collections and folders in Postman order
- Repeated collection runs with JSON or CSV iteration data
- Postman environments, globals, collection variables, and the
  [dynamic variable set](../reference.md#variables)
- Pre-request, post-response, and gRPC `onMessage` scripts, which run once per received message
- Collection- and folder-level scripts and authentication, inherited by descendant requests
- `bearer`, `basic`, and `apikey` authentication for both HTTP and gRPC
- `pm.test`, `pm.expect`, cookies, `pm.sendRequest`, mutable `pm.request`, and sandbox `require()`
- Postman's common script libraries, including Lodash, CryptoJS, Moment, Cheerio, XML2JS, and UUID
- Private certificate authorities and mutual TLS, from flags or `.postman/preman.yaml`
- Environment writeback and JSON output for CI
- JUnit reports for GitLab, Jenkins, and other CI test-report consumers

Request kinds other than gRPC, HTTP, Kafka and SQL are not supported. Unsupported items in a collection
run are reported instead of being executed.

See [the reference](../reference.md) for selection rules, variable precedence, protocol behavior,
scripts, assertions, exit codes, and schema resolution.
