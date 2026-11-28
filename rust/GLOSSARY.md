# Glossary

Each domain term of the original, what it means, and its name in Rust. Units add terms as they
land; a unit names a thing the way this file does.

| Term | Meaning | TypeScript | Rust |
| --- | --- | --- | --- |
| Workspace | A Postman filesystem workspace: `.postman/` plus `postman/` | `workspace/` | `core::workspace::Workspace` |
| Collection | A folder of requests under `postman/collections/` | `workspace/collections.ts` | `core::workspace::Collection` |
| Group | A folder inside a collection, with its own definition file | `readGroupDefinition` | `core::workspace::Group` |
| Request file | One `*.request.yaml`: `$kind` `grpc-request` or `http-request` | `workspace/request-file.ts` | `core::workspace::RequestFile` |
| Request header | Name, kind, order, label and auth type, read without validating the whole file | `readRequestHeader` | `core::workspace::RequestHeader` (port: `rust/read-request-header-rs`) |
| Label | The method shown in lists: HTTP verb, or the last segment of a gRPC method path | `readLabel` | `RequestHeader::label` |
| Method path | `package.Service.Method` of a gRPC request | `methodPath` | `core::grpc::MethodPath` |
| Environment | A named set of variables in `postman/environments/` | `workspace/environments.ts` | `core::workspace::Environment` |
| Spec / resources | A `.proto` declared in `.postman/resources.yaml` | `workspace/resources.ts`, `api/specs.ts` | `core::workspace::Spec` |
| Proto root, links | The shared directory and symlinks a spec resolves through (repo ADRs 038, 042) | `workspace/links.ts` | `core::workspace::links` |
| Scope | One layer of variables: globals, collection, environment, data, local | `vars/` | `core::vars::Scope` |
| Token | A `{{name}}` reference interpolated from the scopes | `vars/` | `core::vars::Token` |
| Dynamic variable | `{{$guid}}`, `{{$timestamp}}`, faker-backed values | `vars/dynamic/` | `core::vars::dynamic` |
| Sandbox | Where pre-request and test scripts run | `scripts/sandbox.ts` (`node:vm`) | `core_scripts_rs::Sandbox` (rquickjs, ADR-009) |
| pm shim | The `pm` and legacy `postman` objects scripts see | `scripts/` | `rust/core-scripts-rs/js/pm.ts` bundled + host functions in `sandbox.rs` |
| Sandbox module | One of the 12 libraries a script may `require` | `scripts/module-names.ts` | bundled JS, `core_scripts_rs::modules::BUNDLES` |
| HttpPort | What `pm.sendRequest` needs from the HTTP client | `scripts/` -> `http/` | `core_scripts_rs::send::HttpPort` (implemented by the `http/` port) |
| YAML core | Parse (strict and lenient, `yaml`'s own errors), emit at lineWidth 0, splice edits, zod-compatible checker | `yaml` + `zod` uses across core | `core::yaml` (crate `rust/core-yaml-rs`) |
| Rendered auth | An auth block resolved against the variables, with its warnings | `auth/renderAuth` | `core::auth::{render_auth, RenderedAuth, RenderedAuthResult}` (crate `rust/core-auth-rs`) |
| Workspace types | Entries, groups, run targets, resources, environments, shared links, injected file reader | `workspace/` | `core::workspace::{RequestEntry, GroupDefinition, RequestGroup, RunTarget, Resources, EnvironmentEntry, SharedLink, FileReader}` (crate `rust/core-workspace-rs`) |
| FakerSource | Faker-backed dynamic values for `{{$randomX}}` | `vars/dynamic/` faker | `core_scripts_rs::FakerSource` (a `DynamicSource`) |
| Live request | `pm.request` as scripts mutate it | `scripts/live-request.ts` | `core_scripts_rs::live::LiveRequest` (ADR-032) |
| Outcome | The result of running one request: response, tests, timing, warnings | `runner.ts` | `core_runner_rs::RunOutcome` (enum Grpc/Http) |
| Return code | The business `return_code` in a gRPC response; nonzero is exit 3 | `runner.ts` | `core_runner_rs` (exit mapping in the runner) |
| Exit code | 0 ok, 1 usage/config, 2 transport, 3 business, 4 failed `pm.test` | `errors.ts` `EXIT` | `core::errors::Exit` |
| PremanError | An error with an exit code and actionable `details[]` | `errors.ts` | `core::errors::PremanError` |
| Selection | What the user asked to run: a request, a group, a collection | `api/select.ts` | `core_api_rs::select` |
| Selection port | Asks the user to pick when a selection is ambiguous; the CLI's is a TTY prompt | `SelectionPort` | `core_api_rs::select::SelectionPort` (trait) |
| Ambiguity | More than one candidate matches; an error that lists them | `failOnAmbiguity` | `core::api::Ambiguity` |
| Catalog | The desktop's list of every request in a workspace | `api/catalog.ts` | `core::api::Catalog` |
| Lint warning | A runner warning restated without sending a request (repo ADR 057) | `api/lint.ts` | `core::api::lint` |
| Reporter | Writes outcomes as cli, json or junit | `cli/src/reporters/` | `cli::reporters::Reporter` |
| Comment mask | Blanks JSON comments without moving offsets (repo ADRs 023, 047) | `json/comments.ts` | `core::json::mask_comments` |
| Body store | The engine's store of large response bodies, read in windows | `api/bodies.ts` | `core_runner_rs::BodyStore` (ADR-039; the app crate's `bodies.rs` copy goes) |
| Draft | An unsaved edit to a request kept by the desktop app | `main/store.ts` | `desktop::store::Draft` |
| Density, theme tokens | The design-system values `apply.ts` writes to the page | `renderer/appearance/` | `preman_appearance` (crate `rust/desktop/appearance`); UI crate `preman-ui`, Tauri app `preman-desktop` |
| Intent | A typed request for engine work (run, save, rename, move...) the page hands the shell through the one `intent` command; a logging stub until the engine round | `window.preman.*` calls | `preman_protocol::Intent` |
| Sample catalog | Fixture catalog the UI shows without an engine, picked with `PREMAN_SAMPLE_CATALOG=ws\|http-ws\|big\|big:N` | - | `preman_protocol` feature `sample` |
| Stub engine | The app crate's stand-in behind the `intent` and `engine` commands until the engine round: answers lookups from sample data, plays runs back as `engine-push` events, writes no files | `engine/` utility process | `preman-desktop` `engine` command + `bodies.rs` |
| Recorded run | The pushes one real `runSelection` run produced, kept as JSONL so the stub replays them and serde round trips are checked byte for byte | - | `rust/desktop/protocol/fixtures/run-events.jsonl` |
| preman-protocol | Serde mirror of `engine/protocol.ts` (catalog, nodes, tabs, operations), same JSON | `engine/protocol.ts` | crate `rust/desktop/protocol` |
| Live engine | The app crate's real engine, opened when `PREMAN_WORKSPACE` names a workspace: `core-api-rs` host behind the `engine` and `intent` commands | `engine/host.ts` | `preman-desktop` `live.rs` + `core_api_rs::host` |
| Sample shell | The app without `PREMAN_WORKSPACE`: answers from `protocol::sample` so e2e runs with no files | - | `preman-desktop` sample mode |
| Postman migration | fetch a cloud or Desktop workspace, plan it, write it as files | `postman/` | `core_postman_rs::port::{fetch_cloud_workspace, plan_workspace, apply_plan, harvest_token}` |
| gRPC engine | resolves and sends one unary gRPC call | `grpc/` | `core_grpc_rs::{resolve_grpc_call, GrpcEngine}` (`SharedChannels`/`FreshChannels` from `core_grpc_client_rs`) |
| Trailers-only | a gRPC response whose single header block carries the status and ends the stream | grpc-js | `core_grpc_client_rs` |
| Proto-file vs descriptor schema | a schema loaded from `.proto` vs a descriptor set: differ in enum alias names and camelCase of bundled google fields | `grpc/schema.ts` | `core_protobuf_rs` |
| HTTP engine | `pm.sendRequest`'s port: invokes HTTP for a script with the shared cookie jar | `http/invoke.ts` + `scripts/` send | `core_http_rs::port::engine::HttpEngine` (implements `send::HttpPort`) |
| HTTP invoke | One HTTP exchange with redirects, cookies, decompression, SSE sink | `invokeHttp`, `HttpInvokeResult` | `core_http_rs::port::invoke` |
| Cookie jar | Cookies kept across requests in a run | `http/cookies.ts` `CookieJar` | `core_http_rs::port::cookies::CookieJar` |
| SSE parser | Splits a text/event-stream into frames | `http/sse.ts` | `core_http_rs::port::sse::{SseParser, SseFrame}` |
| Stream sink, abort | Where a streamed body goes; cancellation of an exchange | `HttpStreamSink`, `AbortSignal` | `core_http_rs::port::transport` |
| TLS client config | `--ssl-*` options resolved into one rustls config (CAs, identity, `-k`), for HTTP and gRPC | `secureContextOptions`, `httpsRequestOptions`, `grpcChannelCredentials` | `core_tls_rustls_rs::{TlsCertOptions, client_config}` |
| Run selection | Resolve a selection and run it, returning outcome or group, exit code and warnings | `api/run.ts` `runSelection` | `core_runner_rs::{run_selection, RunSelectionArgs, RunSelectionResult}` |
| Run ports | What a front end hands a run: selection port, event sink, body store, abort signal | `runSelection` options | `core_runner_rs::RunPorts` |
| Run event sink | Receives a run's events (`run_id` + `emit`) as `preman_protocol::run::RunEvent` | `api/events.ts` | `core_runner_rs::RunEventSink` (trait) |
| Environment choice | Unchosen / no environment / a named one (undefined / null / name in TS) | `RunSelectionOptions.environment` | `core_runner_rs::EnvironmentChoice` |
| Connection pool | HTTP keep-alive sockets owned by a run thread's tokio runtime | Node's agent | `core_http_rs` `ConnectionPool` via `HttpInvokeOptions.pool` |
| Lint report | The runner's warnings restated per request without sending anything | `api/lint.ts` | `core_api_rs::lint::{lint_workspace, LintReport}` |
| Workspace snapshot | What `list` prints: requests, groups, environments, specs | `api/inspect.ts` | `core_api_rs::inspect::{describe_workspace, WorkspaceSnapshot}` |
| Spec plan | Declaring a `.proto`: links, load check, the `resources.yaml` write | `api/specs.ts` | `core_api_rs::specs::{plan_specs, apply_spec_plan, SpecPlan}` |
| Proto cache | Method index and request skeletons over the declared specs, reloaded on mtime | `api/protos.ts` | `core_api_rs::protos::{ProtoCache, ProtoIndex, ProtoMethod}` |
| Import plan | A pasted `curl`/`grpcurl` planned as a request file, then written | `api/import.ts`, `import/` | `core_api_rs::import::ImportPlan`; parsers `core_import_rs` |
| Command plan | A request copied back out as `curl`/`grpcurl`, scripts unrun | `api/command.ts`, `command/` | `core_api_rs::command::{plan_command, plan::CommandPlan}` |
| Cloud migration | Postman cloud workspace through Desktop's proxy, written as files | `api/migrate.ts` | `core_api_rs::migrate::migrate_cloud_workspace` (async) |
| Run seam | Where the desktop engine hands a run to a runner: events batched to the page, bodies stored, cancel | `engine/host.ts` runs | `preman-desktop` `runs.rs` `Runner` trait + `Runs` |
| Run thread | The desktop's warm `preman-run` thread per workspace (runtime, sandbox, keep-alive pool); overlapping runs get a cold one | Node's process-wide module cache and agent | `core_runner_rs::RunThread` |
| Live runner | The desktop runner for a real workspace: builds the selector and arguments as Electron's `startRun` | `engine/host.ts` `startRun` | `preman-desktop` `run_live.rs` `LiveRunner` |
| CLI | The `preman` terminal front end: argument parsing, renderers, reporters, picker | `packages/cli/src/` | `cli_rs::run` (behind `rust/app`) |
| Report | A run's JSON or JUnit file | `core/src/report/` | `core_report_rs::{to_json_report, to_group_json_report, to_junit_report}` |
| Held report | The newest 20 run results the desktop keeps for export | `engine/host.ts` `remember(runId, result)` | `preman-desktop` `reports.rs` `ReportWriter` / `CoreWriter` |
| Dialog ask | A native open/save/confirm dialog the page asks the app for | `main/` dialog IPC | `preman_protocol::dialog::DialogAsk` + `dialog` command |
| Command aside | The copy-as-cURL/grpcurl panel beside the editor | renderer command aside | `preman-ui` `command_pane.rs` |
| Library surface | Everything `@preman/core` exports | `core/src/index.ts` | `preman_core` (`rust/core-rs`) |
| npm launcher | The `preman` npm command that runs the platform binary | `packages/cli/src/bin.ts` | `rust/npm/launcher.cjs` + `@preman/cli-<os>-<cpu>` (`rust/npm/pack.mjs`) |
| Engine host | One open workspace's engine process | `main/hosts.ts` utilityProcess | `preman --engine-host <root>`, `preman-desktop` `engine_host.rs` |
| Hosts | The shell's registry of engine hosts | `main/hosts.ts` | `preman-desktop` `hosts.rs` |
| Throwaway profile | An app data directory used for one test launch; logs go under it | `test/app/harness.ts` | `PREMAN_PROFILE_DIR`, `rust/desktop/e2e/launch.ts` |
| Session snapshot | A workspace's open tabs, drafts, folds and environment in `state.json` | `renderer/stores/session.ts` | `preman_protocol::session::SessionSnapshot`, written by `ui/src/persist.rs` |
| Orphaned tab | A tab whose file was deleted on disk; it stays open with a warning and saving writes the file back | `ui/DocumentChrome.tsx` | `ui/src/request_editor.rs`, `ui/src/model/tabs.rs` |
| Updater | The app replacing itself from a signed manifest (repo ADR 054) | `main/update/` | `rust/desktop/update` (`preman-update`: manifest, eligibility, swap, updater) + `app/src/updates.rs` |
