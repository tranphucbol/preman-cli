# 122: One local listener mocks examples and captures calls

Status: Accepted

## Decision

preman gains a local HTTP listener that does two jobs at once: it answers calls from the
workspace's saved examples, and it captures every call it receives, matched or not. A webhook is a
captured call that no example answers.

- **What answers.** Postman v3 `http-example` files at
  `<dir>/.resources/<Request>.resources/examples/*.example.yaml`, read as they are. The catalog
  already skips `.resources` (`crates/preman-api/src/catalog.rs:158`), so examples never appear as
  requests. preman reads them; the mock server never writes to the workspace. The one write is an
  explicit "Save as example", which creates one new file atomically (record 069).
- **What matches.** Method, then path segments exactly (one trailing slash dropped, case kept),
  then the example's query parameters as a subset. A `{{var}}` left unresolved and a `:name`
  segment match one segment. The most specific route wins: literal segments over wildcards, then
  more required query parameters. `x-mock-response-name` and `x-mock-response-code` narrow first,
  as in Postman. Within one request the first example by `order` is the default. Between requests,
  equal specificity is an answer of `500` with `x-preman-mock: ambiguous` and the candidates in the
  body, and a conflict in the routes list before any call arrives. The server never picks one.
  Every answer names its source in `x-preman-mock` and, for an example, `x-preman-mock-route`; a
  miss lists the near routes (another method, another case, one more segment).
- **What tests read.** The listener serves its own recent calls under the reserved prefix
  `/__preman/` (`GET /__preman/calls` with `method`, `path`, `since` and a `wait` that holds the
  answer until a call arrives; `DELETE` clears it), to loopback peers only. A test waits for a
  webhook with one `pm.sendRequest` and no sleep.
- **What answers can do.** Example bodies are filled with Postman's own template forms
  (`{{$body 'path'}}`, `{{$queryParams 'k'}}`, `{{$headers 'k'}}`, `{{$pathSegments 'n'}}`, a
  wildcard's name, dynamic variables); `x-preman-mock-delay` slows one answer. A captured call opens
  as a draft request or prints as `curl`, which is how a webhook is replayed.
- **Where it runs.** A new crate, `crates/preman-mock`, in three layers. With no features it is
  the capture types alone (`CapturedCall`, `AnswerKind`), which `preman-protocol` and
  `preman-history` take, so the page never reaches `preman-workspace`. Feature `engine` adds the
  route table, matcher, conflicts, answers and templates, on `preman-workspace`, `preman-vars`,
  `preman-json` and `preman-errors` only. Feature `server` (the default) adds the listener and the
  journal, on `hyper` 1 (`server`, `http1`) with its own thread and current-thread runtime. The
  CLI runs it in its own process (`preman mock`). The desktop runs it inside the workspace's engine
  host (record 068), which holds the catalog, watcher and variables the routes need, and pins that
  host while it listens.
- **Where it listens.** `127.0.0.1` by default, port chosen by the OS unless given. A `Host` header
  that is not a loopback name or the bound address is refused with `421`. No TLS, no auth token,
  HTTP/1.1 only.
- **What is kept.** Captures go to `history.sqlite` (record 095) in new `mock_calls` and
  `mock_bodies` tables, schema version 3: 1000 calls and 64 MiB per workspace, a body clipped at
  1 MiB, with the answer it got. The process that runs the front end writes them; `preman-mock`
  reports through a `CaptureSink` port, on a thread of its own so a slow sink never holds an
  answer, and knows nothing of history. The page gets summaries batched on the 32 ms tick
  (record 052) and fetches one body on selection through the body store (record 013).
- **gRPC.** Out. The listener speaks HTTP/1.1, Postman's files define no gRPC example, and a gRPC
  answer needs an HTTP/2 server with trailers and protobuf encoding through the request's
  descriptor. The route table carries a transport field so it can be added without a new crate.

## Rationale

The engine host is the process that already knows the workspace: its catalog, its environment and
the watcher that tells it an example changed. Record 092 put the MCP server in the desktop's main
process because it is one port for every workspace and must not depend on which host is alive; a
mock is the opposite, one port per workspace whose routes are that workspace's files. Running it in
the main process would mean the shell reading request files and resolving variables, which records
067 and 068 keep out of it.

A new crate rather than a module of `preman-http` or `preman-api`: `preman-http` is the client and
its Postman byte-parity rules (record 071) do not apply to a server; `preman-api` is what front
ends call, and the listener is a long-lived resource with its own runtime. A separate crate also
lets `preman-protocol` take the types with `default-features = false`, so `hyper` and tokio's `net`
never reach the page's wasm budget (records 106, 111, 121).

`hyper` over a hand-written server or `axum`. `hyper` 1 is already in `Cargo.lock` through
`preman-grpc` and gets chunked bodies, keep-alive and `Expect: 100-continue` right; a hand-written
server is a parser to maintain for no parity benefit. `axum` adds a router this feature does not
use, since routing is the matcher.

Exact matching over Postman's scoring. Postman starts every URL at 100 and subtracts for a trailing
slash, a case difference, a removed id or "document distance", then breaks ties by id. Tried by hand
on 2026-12-13 against a throwaway collection in Postman 12.40.4, it answered `GET /users/42` with
the `/users` list example, `role=guest` with the `role=admin` example, an empty `POST /orders` with
the `409` example because another call's body had steered the scores, and two requests on
`GET /profile` with the same one every time, never saying which. preman's rule (`AGENTS.md`) is that ambiguity is an error listing
the candidates; a mock that guesses makes a test pass against the wrong response. The cost is that
a call Postman's mock would answer with a near match gets a `404` from preman; the near routes in
that `404` are what is left of the convenience.

A journal on the mock's own port over a second admin port or a new `pm` API. WireMock
(`/__admin/`) and MockServer (`/mockserver/`) put theirs on the same port, and research for this
record ranked "assert that a call arrived" first among what developers want from both mock servers
and webhook tools. A `pm.mock` API would need the runner to reach a listener in another process,
through a port the engine does not have; an HTTP endpoint is reachable from `pm.sendRequest`, a
flow's HTTP node, Jest and CI alike. The cost is that paths under `/__preman/` cannot be mocked.

Postman's template forms over a language of preman's own (Handlebars as Mockoon and WireMock use).
Examples written in Postman already contain `{{$body ...}}` and `{{$randomUUID}}`; reading the same
file and answering the literal braces would break the promise that a Postman workspace mocks the
same in preman. The cost is a small, fixed set of helpers with no conditionals.

`history.sqlite` over memory only or a separate file. Memory only loses every webhook when the
window or terminal closes, and the CLI's `preman mock calls` could not exist. A second SQLite file
would need its own writer, retention and settings, all of which record 095 already built. The cost
is a schema migration and a second retention budget inside the same file.

Rejected as well: a committed mock definition file in the workspace (no team has asked for one, and
it is a new file kind to lint and splice; the settings stay in the profile until sequences need a
shared setting), a public URL or tunnel (preman has no service to host it; `cloudflared`, `ngrok`,
`stripe listen` and `gh webhook forward` point at the local port), a stateful CRUD store (a second
source of truth beside the example files), and OpenAPI-driven mocks (preman is collection-first and
its specs are `.proto`). Signature checks, forwarding with record, sequences and capture diffs are
later plans; this record leaves room for each.

## Consequences

- `crates/preman-mock` is new; `preman-protocol` and `preman-history` depend on it with no
  features, `preman-api` with `engine`. `preman-golden/tests/layering.rs` holds its engine
  dependencies to `preman-errors`, `preman-json`, `preman-vars` and `preman-workspace`.
- `history.sqlite` moves to schema version 3. Nothing in `entries` changes.
- The CLI handles a signal for the first time: Ctrl-C stops `preman mock`, drains for 2 s, exits
  `0`; a busy port is exit `2`. `preman mock` keeps its help in `apps/cli/src/mock.rs`, so the
  recorded top-level help and the 741 cases are unchanged.
- A running mock pins its engine host past the idle reap, which counts toward the 350 MB idle RSS
  gate (record 079) while it runs. The gate is measured with the mock stopped.
- A tie between requests answers `500` until the user names an example or narrows the selection.
  The fixture already has three requests on `GET /profile`, so this is common, not a corner case.
- Unmatched calls answer `404` by default; webhook senders that retry on non-2xx need the user to
  set the unmatched answer to `200`.
- The listener is reachable only from this machine unless the user binds another address, and then
  it serves every example to the network without auth.
- MCP gains `mock_status`, `list_mock_calls`, `read_mock_call` (Read) and `start_mock`, `stop_mock`
  (Run).
- Paths under `/__preman/` are preman's on a running mock; an example there is skipped with a
  warning.
- A workspace that relied on Postman's loose matching gets `404`s for calls Postman answered (wrong
  case, an id it stripped, a query value it ignored) until the examples say what they mean.

### What was built

- `preman mock [selector] [-e env] [--port n|auto] [--host addr] [--delay ms] [--unmatched status]
[--unmatched-body file]`, `preman mock routes`, `preman mock calls [--follow] [--limit n]`,
  `preman mock calls <id> [--as-command]`, and `preman run <request> --save-example <name>`.
  The routes reload when a file changes; a failed reload keeps the table it had.
- The listener: exact matching with near routes, `x-mock-response-name`, `x-mock-response-code`,
  `x-mock-match-request-body` and `x-mock-match-request-headers`; Postman's template forms;
  `x-preman-mock-delay` up to 60 s; `421` for a foreign `Host`, `413` past 32 MiB, `403` for the
  journal from another machine; CORS preflights answered unless an example routes `OPTIONS`.
- The journal: `GET /__preman/calls` (`method`, `path` with a trailing `*`, `since`, `wait` up to
  30 s, `limit`), `DELETE /__preman/calls`, and `GET /__preman/routes`.
- `history.sqlite` version 3 with `mock_calls` and `mock_bodies`; a version 2 file opens and is
  migrated in place. `PREMAN_HISTORY=off` keeps captures in memory only.
- The desktop: a Mock server section in the sidebar, a pane with Calls and Routes, Copy as curl,
  Open as request (a draft that sends the call again, with no auth inherited from its folder) and
  Save as example from a captured call or from a response, the one workspace write (record 069).
- MCP: `mock_status`, `list_mock_calls`, `read_mock_call`, `start_mock` and `stop_mock`, the last
  two in the Run group. A secret header is masked and a body cut as `read_body` cuts it.

Built otherwise than proposed: `x-preman-mock` also says `refused`, `preflight` and `journal`; the
desktop keeps a workspace's mock settings in `state.json` with the unmatched answer as a status
only; switching workspaces leaves a running mock running, and forgetting the workspace or quitting
stops it; a received call's draft carries no auth, since the call's own `authorization` header is
among its headers.

### What it cost

- About 12,500 lines across `crates/` and `apps/`, tests included, and no new third-party
  crate in `Cargo.lock`.
- The page's wasm grows by 225,515 B (+5.2%) and the whole page by 225,702 B. On the lint work's
  page that put the whole page 9,239 B over the line record 121 set, and
  [125](125-the-page-budget-takes-the-mock-pane.md) raises it to 5.5 MiB; the wasm still fits.
- Building the routes for 1000 saved examples takes 79-88 ms against a 100 ms budget, on up to
  eight reader threads; one thread took 180 ms. Matching a call against 1000 routes takes 4.5 µs.
- `history.sqlite` has a second retention budget inside the same file. The migration adds tables
  and changes none, so an older preman still opens a version 3 file and leaves the captures alone.
- The CLI now handles a signal and carries a `hyper` server; the recorded help and cases are
  unchanged.
