<div align="center">

<img src="apps/desktop/icons/icon.png" alt="preman logo" width="128">

# preman

**A lightweight API client that keeps your requests in Git**

Send gRPC, HTTP, Kafka and SQL requests from a desktop app or the terminal. Requests, environments
and tests are plain files in your repository, so you share them with a commit and review them in a
pull request. It needs no server and no account.

[![Release](https://img.shields.io/github/v/release/tranphucbol/preman-cli?color=orange)](https://github.com/tranphucbol/preman-cli/releases/latest)
[![npm](https://img.shields.io/npm/v/preman?color=cb3837&logo=npm)](https://www.npmjs.com/package/preman)
[![License](https://img.shields.io/github/license/tranphucbol/preman-cli?color=blue)](LICENSE)
[![Built with Rust](https://img.shields.io/badge/Built_with-Rust-B7410E?logo=rust&logoColor=white)](https://www.rust-lang.org)
[![Built with Tauri](https://img.shields.io/badge/Built_with-Tauri-24C8D8?logo=tauri&logoColor=white)](https://tauri.app)
[![CI](https://github.com/tranphucbol/preman-cli/actions/workflows/ci.yml/badge.svg)](https://github.com/tranphucbol/preman-cli/actions/workflows/ci.yml)

[Why](#why) · [Features](#features) · [Install](#install) · [Quick start](#quick-start) ·
[Documentation](#documentation) · [Contributing](CONTRIBUTING.md) · [License](#license)

<img src="docs/media/send.gif" alt="Opening a request in the preman desktop app, sending it, and reading its tests" width="900">

</div>

## Why

Many API clients keep your requests on their own server. You need an account to share them, and the
copy there drifts away from the code it tests.

preman keeps requests next to the code. The app and the CLI read and write the same files, and Git
does the rest: history, branches and review. There is nothing to host and nothing to sign in to.

## Features

- [gRPC](docs/guide/protos.md), unary and streaming, from a `.proto` or server reflection
- [HTTP](docs/guide/cli.md#what-runs), Kafka, and [SQL](docs/guide/sql.md) on MySQL, TiDB,
  Postgres and SQLite
- [Scripts and tests](docs/reference.md#scripts) in JavaScript, with the `pm` API
- [CI reports](docs/guide/cli.md#in-ci) in JSON and JUnit, and exit codes that tell a network error
  from a failed test
- [Flows](docs/guide/flows.md) that chain requests, on a canvas or with `preman flow run`
- [A mock server](docs/guide/mock.md) that answers from saved examples and records webhooks
- [A linter](docs/guide/lint.md) that finds fields preman ignores, before you send anything
- [Import a pasted `curl` or `grpcurl`](docs/guide/import-and-copy.md), or copy a request as one
- [History](docs/guide/history.md) of every request sent, from the app, the CLI or an agent
- [MCP](docs/guide/mcp.md), so a coding agent can list, run and edit your requests

<img src="docs/media/flow.gif" alt="Running a flow on the canvas, reading the Login block's output and the run log" width="900">

## Coming from Postman

preman reads the folder layout that Postman's Local View writes (`.postman/` and `postman/`), so an
existing workspace opens as it is and its scripts run unchanged. To bring a cloud workspace onto
disk, see [Migrating from Postman cloud](docs/guide/migrate.md).

## Install

CLI, for macOS, Linux and Windows:

```sh
npm install -g preman
```

Or download an archive from the [latest release](https://github.com/tranphucbol/preman-cli/releases/latest)
and put it on your `PATH`, with `vendor/` kept beside the binary.

The desktop app for macOS 14.5+, Windows (x64) and Linux (x64) is on the same
[release page](https://github.com/tranphucbol/preman-cli/releases/latest). It updates itself and can
put the CLI on your `PATH` for you (Settings → Command line → **Install**). The macOS build is not
notarized, so clear the quarantine flag once after moving it to `/Applications`:

```sh
xattr -dr com.apple.quarantine /Applications/preman.app
```

[Install](docs/guide/install.md) has the details and how to build from source.

## Quick start

In a repository with a workspace:

```sh
preman list
preman run "payment/Order"
```

```text
payment/Order  →  pe.aev2.ExchangeService.Exchange
target localhost:9095 [plaintext] (request url) · schema proto-file

✓ OK / OK 563ms
{
  "return_code": "OK",
  "transaction": { ... }
}

✓ Transaction status is TRANS_PROCESSING
1 test · 1 passed
```

preman looks for `.postman/` or `postman/collections` from the current directory upward, and `-d`
points it somewhere else. `preman run <folder>` runs every request in the folder, and `-e` picks the
environment. In the app, **Open workspace…** shows the same requests, or you can create an empty
workspace and start there.

## How it works

preman is written in Rust. One engine sends every request, and the CLI and the desktop app (Tauri,
with a Dioxus page) are two front ends to it that share nothing but the files on disk. An edit
changes only the value you touched, so comments and formatting in the YAML stay as they were.
[The reference](docs/reference.md) describes the behaviour, and
[the decision records](docs/decisions/README.md) say why it is built this way.

## Documentation

**Using preman**

- [Install](docs/guide/install.md): the CLI, the desktop app, updates, building from source.
- [Running from the terminal](docs/guide/cli.md): commands, options and CI reports.
- [Linting](docs/guide/lint.md): fields preman ignores, found without sending a request.
- [Protos](docs/guide/protos.md): a request's `.proto`, the method picker, shared links.
- [Importing and copying commands](docs/guide/import-and-copy.md): `curl` and `grpcurl`, in and out.
- [Migrating from Postman cloud](docs/guide/migrate.md): a cloud workspace onto disk.
- [Flows](docs/guide/flows.md): building, running and reading back flows.
- [Mock server](docs/guide/mock.md): saved examples, webhooks, and checking a call arrived.
- [Querying a database](docs/guide/sql.md): connections, SQL requests and transactions.

**The desktop app**

- [The desktop app](docs/guide/desktop.md): workspaces, requests, tabs, environments and shortcuts.
- [Agents over MCP](docs/guide/mcp.md): letting a coding agent list, run and edit requests.
- [History](docs/guide/history.md): what preman sent, and where it is kept.
- [The log and debugging](docs/guide/diagnostics.md): what the log holds, and where to find it.

**Reference**

- [Reference](docs/reference.md): selection, variables, protocols, scripts, exit codes.
- [Decisions](docs/decisions/README.md): the architecture decision records.
- [Performance](docs/performance.md): the budgets the test suite checks.
- [Migration](docs/migration/README.md): the archived record of the port from TypeScript to Rust.

## Contributing

Bug reports and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) explains the setup
and the checks a change needs.

## License

preman is free software under the [GNU General Public License v3.0 or later](LICENSE); see
[NOTICE](NOTICE). Releases before the change stayed MIT.

preman is inspired by Postman and reads the file layout of Postman's Local View. It is not
affiliated with, endorsed or sponsored by Postman, Inc. Postman is a trademark of Postman, Inc.

Database logos come from [Simple Icons](https://simpleicons.org) (CC0). The names and logos are
trademarks of their owners, shown only to say which database a connection is; their use implies
no endorsement.
