<div align="center">

<img src="apps/desktop/icons/icon.png" alt="preman logo" width="128">

# preman

**Run a Postman Local View workspace, unary gRPC included, from the terminal or a desktop app**

A CLI and a desktop app that read the `.postman/` and `postman/` files checked into your repository
and run them locally: HTTP and unary gRPC, Postman scripts and tests, environments, and CI reports,
without the paid Postman runner.

[![Release](https://img.shields.io/github/v/release/tranphucbol/preman-cli?color=orange)](https://github.com/tranphucbol/preman-cli/releases/latest)
[![npm](https://img.shields.io/npm/v/preman?color=cb3837&logo=npm)](https://www.npmjs.com/package/preman)
[![License](https://img.shields.io/github/license/tranphucbol/preman-cli?color=blue)](LICENSE)
[![Built with Rust](https://img.shields.io/badge/Built_with-Rust-B7410E?logo=rust&logoColor=white)](https://www.rust-lang.org)
[![Built with Tauri](https://img.shields.io/badge/Built_with-Tauri-24C8D8?logo=tauri&logoColor=white)](https://tauri.app)
[![CI](https://github.com/tranphucbol/preman-cli/actions/workflows/ci.yml/badge.svg)](https://github.com/tranphucbol/preman-cli/actions/workflows/ci.yml)

**[Releases](https://github.com/tranphucbol/preman-cli/releases)** ·
**[Documentation](#documentation)** ·
**[Contributing](CONTRIBUTING.md)** ·
**[Report a bug](https://github.com/tranphucbol/preman-cli/issues/new)**

[Why](#why) · [Highlights](#highlights) · [Install](#install) · [Quick start](#quick-start) ·
[Flows](#flows) · [How it works](#how-it-works) · [Reference](docs/reference.md) · [License](#license)

<img src="docs/media/send.gif" alt="Opening a request in the preman desktop app, sending it, and reading its tests" width="900">

</div>

## Why

[Local View and Native Git](https://learning.postman.com/docs/use/native-git/overview/) keep
collections, environments, specs, and tests in the same Git repository as the application code.
Postman Desktop remains a good place to edit them. The free Postman CLI can run HTTP collections,
but [gRPC collection runs require a paid plan](https://learning.postman.com/docs/postman-cli/postman-cli-run-collection/):

```text
$ postman collection run postman/collections/payment
Error: This collection contains gRPC requests. Please upgrade your plan to run collections with gRPC protocol support.
Visit https://www.postman.com/pricing/ for more details.
```

preman reads the checked-in files directly and runs those requests locally. It is a small
alternative runner for Postman's filesystem format, not a replacement for the full Postman CLI.

## Highlights

- [Unary gRPC and HTTP](docs/guide/cli.md#what-runs): a request's `.proto` or embedded descriptor;
  multipart, `urlencoded`, binary and GraphQL bodies; server-sent events.
- [Postman's scripts, as written](docs/reference.md#scripts): pre-request, post-response and
  `onMessage`, `pm.test`, `pm.sendRequest`, and Lodash, CryptoJS, Moment and the other common
  libraries.
- [Made for CI](docs/guide/cli.md#in-ci): JSON and JUnit reports, iteration data, environment
  writeback, and exit codes that tell a transport failure from a failed test.
- [A linter for silent mistakes](docs/guide/lint.md): fields that parse but are never read, found
  without sending a request.
- [Protos that resolve on every machine](docs/guide/protos.md): each request names its own `.proto`,
  shown and chosen from the method bar; protos in the workspace stay relative, ones outside it go
  through one shared link per repository, and `preman protos --check` compiles them all.
- [Flows](#flows): Postman's `.flow` files, run from the terminal or drawn and run on a canvas,
  with every run kept as an event log to read again.
- [Paste a curl or grpcurl](docs/guide/import-and-copy.md#importing-a-pasted-command): it becomes a
  request file, and every flag that could not be kept is named.
- [Copy a request as a command](docs/guide/import-and-copy.md#copying-a-request-as-a-command): the
  `curl` or `grpcurl` that would send it, with what it cannot carry listed.
- [Migrate from Postman cloud](docs/guide/migrate.md): a cloud workspace onto disk, gRPC included,
  borrowing Postman Desktop's session.
- [A desktop app on the same files](docs/guide/desktop.md): edit and run requests in a window; the
  CLI sees every change, and `git status` stays clean.
- [Agents over MCP](docs/guide/mcp.md): turn it on in the app, and a coding agent can list, run and
  edit requests, open and edit tabs in the window, and the window shows which agent did what. What
  an agent writes stays a draft until you save it into the collection.
- [History](docs/guide/history.md): every request preman sent, from the app, MCP or the CLI, yours and your agents', kept as sent
  with what came back, to read again, compare or send again.
- [Mutual TLS and private CAs](docs/reference.md#tls-and-certificates): from flags or
  `.postman/preman.yaml`.

In the app, `Cmd+K` opens any request by name, and a script's `pm.environment.set` carries a login
token into the next request:

<img src="docs/media/palette.gif" alt="Opening Login and Profile from the command palette and sending both" width="900">

A pasted `curl` becomes a request file you can send straight away:

<img src="docs/media/import.gif" alt="Importing a curl command as a request and sending it" width="900">

## Install

**CLI**: one native binary for macOS (arm64, x64), Linux (x64, arm64) and Windows (x64). The npm
package carries all five and runs the one for your machine:

```sh
npm install -g preman
```

Without npm, download `preman-<version>-<target>.tar.gz` (`.zip` on Windows) from the
[latest release](https://github.com/tranphucbol/preman-cli/releases/latest) and put the extracted
directory on your `PATH`; keep `vendor/`, the Google protos, beside the binary.

**Desktop app**: download it from the
[latest release](https://github.com/tranphucbol/preman-cli/releases/latest). Once installed, the app
[updates itself](docs/guide/install.md#updates). It carries the CLI too: Settings → Command line →
**Install** puts `preman` on your `PATH`, and every app update brings it along
([details](docs/guide/install.md#the-cli-from-the-app)).

| Platform              | Download                                                               |
| :-------------------- | :--------------------------------------------------------------------- |
| macOS (Apple silicon) | `preman-desktop-<version>-aarch64-apple-darwin.dmg`                    |
| macOS (Intel)         | `preman-desktop-<version>-x86_64-apple-darwin.dmg`                     |
| Windows (x64)         | `preman-desktop-<version>-x86_64-pc-windows-msvc-setup.exe`            |
| Linux (x64)           | `preman-desktop-<version>-x86_64-unknown-linux-gnu.AppImage` or `.deb` |

macOS needs 14.5 or later. The app is ad-hoc signed rather than notarized, so macOS calls the
download _damaged_ the first time. Drag `preman.app` to `/Applications` and clear the quarantine
attribute:

```sh
xattr -dr com.apple.quarantine /Applications/preman.app
```

See [Install](docs/guide/install.md) for why, for Windows and Linux, and for building from source.

## Quick start

From a repository connected to Postman Local View:

```sh
preman list
preman run "payment/Long Chau"
```

```text
payment/Long Chau  →  pe.aev2.ExchangeService.Exchange
target localhost:9095 [plaintext] (request url) · schema proto-file

✓ OK / OK 563ms
{
  "return_code": "OK",
  "transaction": { ... }
}

✓ Transaction status is TRANS_PROCESSING
1 test · 1 passed
```

1. `preman` searches upward from the current directory for `.postman/resources.yaml` or a
   `postman/collections` directory; `-d <path>` points it at another repository.
2. `preman run <collection>` runs every request in a collection or folder in Postman order;
   `-e <name>` picks the environment.
3. If a gRPC request cannot find its schema, `preman protos` names the link that is missing,
   `preman protos --check` compiles every declared proto, and
   `preman run <request> --proto <file> --import-path <dir>` tries one for a single run.
4. In the app, **Open workspace…** on the same repository shows the same requests; on macOS,
   `preman open` opens it there from the terminal.

## Flows

A flow is a Postman Flows file, `postman/flows/<name>.flow`, checked in beside the collections:
blocks that send requests from those collections, wired so one request's response feeds the next.
preman reads the file Postman writes and runs it locally, no Postman account involved:

```sh
preman flow run login-profile -e QC --scenario admin --input http_url=http://127.0.0.1:18765
```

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

The last line says why the run stopped, in a sentence: which block failed and how, which input a
stuck block was still waiting for, or that it completed. The exit code follows the same rules as
`preman run`, so a refused connection is `2` and a failed test `4`. `preman flow list` shows every
flow with its inputs and scenarios, and `preman flow lint` wires every flow without sending
anything and names what would stop it from running.

In the app, a flow opens on a canvas from the **Flows** section of the sidebar. Its blocks are
Postman's: a request block names its collection and request, the variables it takes, and where each
one comes from. Drag a block, wire an output to an input, or add a block from **+ Block**; the edit
is written to the `.flow` file at once, and `Cmd+Z` undoes it. **Run** streams the run onto the
cards, each one turning to its status as it fires, and selecting a card shows the packets it took
and gave.

<img src="docs/media/flow.gif" alt="Running a flow on the canvas, reading the Login block's output and the run log" width="900">

Beside requests, a flow can branch and loop. If and Condition pick a path with a TypeScript or FQL
expression, Evaluate computes a value, Validate checks one against a JSON Schema, Delay waits and OR
joins two branches. For and Repeat run the blocks after them once per item, and Collect gathers the
answers back into a list in order. A branch not taken is skipped, so a run ends when its work is
done, and a wire may lead back to poll a request until its answer changes, bounded by `--max-loop`.
Postman's Data blocks are there too: String, Number, Bool, Null, dates, List and Record hold values
edited on the card, Select picks a path out of a packet, Template writes text from variables,
Create and Get Variable carry a value across the canvas, and Get Configuration reads the flow's
settings with `{{variables}}` from the environment.

<img src="docs/media/polling.gif" alt="A flow polling an order's status: the request runs four times, its pass picker steps back through the answers, and the timeline shows each wait" width="900">

Every run, from the app, the CLI or an agent, is kept as an event log in the history file. The run
drawer under the canvas reads it as a log or a timeline; scrubbing the timeline replays the canvas
at that moment, and a packet's **Where this came from** lights its path back to the start.
`preman flow runs` lists the runs and `preman flow log last` prints one again. See
[Running from the terminal](docs/guide/cli.md#flows) and [the reference](docs/reference.md#flows).

## How it works

preman is written in Rust, as one Cargo workspace. The engine is a set of libraries under
`crates/`: it discovers the workspace, resolves variables, runs scripts in a QuickJS sandbox, and
sends the request over rustls. The `preman` CLI (`apps/cli`) and the desktop app (`apps/desktop`)
are two front ends to it, and both read and write the same files, so the workspace on disk is the
only state they share. The desktop app is a Tauri shell that owns the window and holds no workspace
state; each open workspace gets its own engine process, and the window is a Dioxus page compiled to
WebAssembly (`apps/web`) that reaches that engine only through the shell. Response bodies stay in
the engine, and an edit splices only the value it changes into the YAML, so comments and formatting
survive. [The reference](docs/reference.md) describes the behaviour in full, and
[docs/decisions](docs/decisions/README.md) records why it is built this way.

preman was first written in TypeScript and Electron; [docs/migration](docs/migration/README.md) is
the record of the port.

## Documentation

**Using preman**

- [Install](docs/guide/install.md): the CLI, the desktop app, opening the unsigned macOS app,
  updates, and building from source.
- [Running from the terminal](docs/guide/cli.md): commands, options, CI reports, and what runs.
- [Linting](docs/guide/lint.md): finding fields preman will not honour, without sending a request.
- [Protos](docs/guide/protos.md): a request's `.proto`, the method picker, declaring protos, links.
- [Importing and copying commands](docs/guide/import-and-copy.md): `curl` and `grpcurl`, in and out.
- [Migrating from Postman cloud](docs/guide/migrate.md): a cloud workspace onto disk.

**The desktop app**

- [The desktop app](docs/guide/desktop.md): workspaces, requests, environments, auth, bodies and
  responses.
- [Agents over MCP](docs/guide/mcp.md): letting a coding agent list, run and edit requests.
- [History](docs/guide/history.md): what preman sent, from the app or the CLI, yours and your agents', and where it is kept.
- [The log and debugging](docs/guide/diagnostics.md): what the log holds, and where to find it.

**Reference**

- [Reference](docs/reference.md): selection rules, variable precedence, protocol behaviour, scripts,
  assertions, exit codes, schema resolution, and the engine protocol.
- [Decisions](docs/decisions/README.md): the architecture decision records.
- [Performance](docs/performance.md): the budgets the test suite asserts.
- [Migration](docs/migration/README.md): the archived record of the port from TypeScript to Rust.

## Not supported

- Streaming gRPC (client, server or bidirectional), gRPC server reflection, WebSocket and other
  request kinds; a collection run reports them instead of executing them.
- Linux arm64 and Windows arm64 builds of the desktop app.

## Contributing

Bug reports and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) covers setting up and
which checks a change needs; [AGENTS.md](AGENTS.md) is the full reference for commands and
conventions.

## License

[MIT](LICENSE)
