//! One workspace's engine process (ADR-016): `preman --engine-host <root>`, the Electron utility
//! process `main/hosts.ts` forks, here the app's own binary started without a window.
//!
//! It holds the workspace's `Live` host, the run seam and the body store, and answers the shell
//! over its standard streams, one line per message:
//!
//! - in, from the shell: a [`HostRequest`] as JSON;
//! - out, to the shell: `R <id> <json>` an answer, `C <id> <bytes>` a catalog, `X <id> <json>` the
//!   reason a catalog is not there, `K <json>` a catalog push, `P <json>` an engine push.
//!
//! Every answer is one line because JSON writes no raw newline. Calls run on their own thread, so
//! a slow git or a large catalog never holds up a body window, as Tauri's thread pool gave them
//! before. The process exits when its input closes; stderr carries its log lines, tagged with
//! their level for the shell to read off (`diagnostics::tag_line`).

use std::io::{self, BufRead, Write};
use std::sync::{Arc, Mutex, PoisonError};

use preman_api::mock::{ExampleAnswer, ExampleCall, received_answer, save_example};
use preman_runner::BodyStore;
use protocol::mock::{ExampleSource, SavedExample};
use protocol::{
    EngineCall, EngineError, EnginePush, EngineRequest, EngineResponse, Intent, RunAcknowledgement, RunArgs,
};
use serde::{Deserialize, Serialize};

use crate::code_mock::CodeMockHost;
use crate::diagnostics::{Level, tag_line};
use crate::engine::Engine;
use crate::flows::FlowRuns;
use crate::live::{Live, Outgoing, engine_error};
use crate::mock::MockHost;
use crate::run_live::LiveRunner;
use crate::runs::{Post, Runs};
use crate::workspace::lock;

/// The flag that starts the binary as an engine rather than as the app.
pub const ENGINE_HOST_FLAG: &str = "--engine-host";
pub const ANSWER: char = 'R';
pub const CATALOG: char = 'C';
pub const CATALOG_ERROR: char = 'X';
pub const CATALOG_PUSH: char = 'K';
pub const PUSH: char = 'P';
const CLEAN_EXIT: i32 = 0;
const USAGE_EXIT: i32 = 1;
const PANIC_LABEL: &str = "the engine panicked: ";

/// What the shell asks an engine. The four engine commands, with the page's own shapes inside.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "call", rename_all = "kebab-case")]
pub enum HostCall {
    Catalog,
    GitStatus,
    Intent { intent: Intent },
    Engine { request: EngineRequest },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostRequest {
    pub id: u64,
    #[serde(flatten)]
    pub call: HostCall,
}

/// The process's stdout, one whole line at a time whichever thread writes it.
#[derive(Clone)]
struct Out(Arc<Mutex<io::Stdout>>);

impl Out {
    fn line(&self, kind: char, id: Option<u64>, body: &[u8]) {
        let mut out = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let head = match id {
            Some(id) => format!("{kind} {id} "),
            None => format!("{kind} "),
        };
        let written = out
            .write_all(head.as_bytes())
            .and_then(|()| out.write_all(body))
            .and_then(|()| out.write_all(b"\n"))
            .and_then(|()| out.flush());
        if let Err(error) = written {
            eprintln!(
                "{}",
                tag_line(Level::Error, &format!("could not answer the shell: {error}"))
            );
        }
    }

    fn json<T: Serialize>(&self, kind: char, id: Option<u64>, value: &T) {
        match serde_json::to_vec(value) {
            Ok(body) => self.line(kind, id, &body),
            Err(error) => eprintln!("{}", tag_line(Level::Error, &format!("unserializable answer: {error}"))),
        }
    }
}

struct Served {
    root: String,
    live: Live,
    engine: Arc<Engine>,
    runner: Arc<LiveRunner>,
    runs: Arc<Runs>,
    flows: Arc<FlowRuns>,
    bodies: Arc<Mutex<BodyStore>>,
    mock: Arc<MockHost>,
    code_mocks: Arc<CodeMockHost>,
}

/// An answer line's kind and body.
type Line = (char, Vec<u8>);

fn respond<T: Serialize>(id: u64, answer: Result<T, protocol::EngineError>) -> EngineResponse {
    match answer {
        Ok(data) => EngineResponse::ok(id, &data),
        Err(error) => EngineResponse::err(id, error),
    }
}

fn json_line<T: Serialize>(kind: char, value: &T) -> Option<Line> {
    match serde_json::to_vec(value) {
        Ok(body) => Some((kind, body)),
        Err(error) => {
            eprintln!("{}", tag_line(Level::Error, &format!("unserializable answer: {error}")));
            None
        }
    }
}

impl Served {
    /// `root` served in this process: the workspace's pushes to `outgoing`, the runs' to `post`.
    fn new(root: &str, outgoing: impl Fn(Outgoing) + Send + Sync + 'static, post: Post) -> Option<Self> {
        let mock = MockHost::new(root, Arc::clone(&post));
        let code_mocks = CodeMockHost::new(root, Arc::clone(&post));
        let reloads = Arc::downgrade(&mock);
        let code_reloads = Arc::downgrade(&code_mocks);
        // Every catalog the watcher publishes is a change the mock's routes may need (decision 18),
        // and a code mock's manifest or scripts may be what changed (record 126, decision 19).
        let live = Live::for_root(root, move |message| {
            let changed = matches!(message, Outgoing::Catalog(_));
            outgoing(message);
            if changed && let Some(mock) = reloads.upgrade() {
                mock.reload();
            }
            if changed && let Some(code_mocks) = code_reloads.upgrade() {
                code_mocks.reload();
            }
        });
        let bodies = Arc::new(Mutex::new(BodyStore::default()));
        let engine = Arc::new(Engine::new(Arc::clone(&bodies)));
        let host = live.host()?;
        let runner = Arc::new(LiveRunner::new(host, live.reports()));
        Some(Self {
            root: root.to_owned(),
            live,
            engine,
            runner: Arc::clone(&runner),
            flows: Arc::new(FlowRuns::new(root, Arc::clone(&bodies), Arc::clone(&post))),
            runs: Arc::new(Runs::new(runner, Arc::clone(&bodies), post)),
            bodies,
            mock,
            code_mocks,
        })
    }

    fn node(&self, node_id: &str) -> Option<protocol::CatalogNode> {
        self.live.node(node_id)
    }

    fn reply(&self, call: HostCall) -> Option<Line> {
        match call {
            HostCall::Catalog => match self.live.catalog_bytes() {
                Some(Ok(bytes)) => Some((CATALOG, bytes)),
                Some(Err(error)) => json_line(CATALOG_ERROR, &error),
                None => Some((CATALOG, b"null".to_vec())),
            },
            HostCall::GitStatus => json_line(ANSWER, &self.live.git_status()),
            HostCall::Intent { intent } => {
                let answer = self.live.intent(&intent);
                match &intent {
                    Intent::Send {
                        node_id,
                        environment,
                        draft,
                        interactive,
                    } => {
                        let mut args = RunArgs::new(node_id.clone());
                        args.environment.clone_from(environment);
                        args.draft.clone_from(draft);
                        args.interactive = *interactive;
                        self.runs.start(args, self.node(node_id));
                    }
                    Intent::Cancel { run_id } => self.runs.cancel(run_id),
                    _ => {}
                }
                json_line(ANSWER, &answer)
            }
            HostCall::Engine { request } => json_line(ANSWER, &self.engine_answer(request)),
        }
    }

    fn engine_answer(&self, request: EngineRequest) -> EngineResponse {
        match &request.call {
            EngineCall::Run { args } => {
                let run_id = self.runs.start(args.clone(), self.node(&args.node_id));
                return EngineResponse::ok(request.id, &RunAcknowledgement { run_id });
            }
            EngineCall::Cancel { run_id } => {
                self.runs.cancel(run_id);
                return EngineResponse::ok(request.id, &serde_json::Value::Null);
            }
            // On this request's own thread: it waits for the run to check the message.
            EngineCall::StreamSend { run_id, message } => {
                return match self.runs.send(run_id, message.clone()) {
                    Ok(()) => EngineResponse::ok(request.id, &serde_json::Value::Null),
                    Err(error) => EngineResponse::err(request.id, error),
                };
            }
            EngineCall::StreamClose { run_id } => {
                return match self.runs.close(run_id) {
                    Ok(()) => EngineResponse::ok(request.id, &serde_json::Value::Null),
                    Err(error) => EngineResponse::err(request.id, error),
                };
            }
            EngineCall::FlowRun { args } => {
                return match self.flows.start(args) {
                    Ok(run_id) => EngineResponse::ok(request.id, &RunAcknowledgement { run_id }),
                    Err(error) => EngineResponse::err(request.id, error),
                };
            }
            EngineCall::FlowCancel { run_id } => {
                self.flows.cancel(run_id);
                return EngineResponse::ok(request.id, &serde_json::Value::Null);
            }
            EngineCall::SaveExample { node_id, name, from } => {
                return match self.save_example(node_id, name, from) {
                    Ok(saved) => EngineResponse::ok(request.id, &saved),
                    Err(error) => EngineResponse::err(request.id, error),
                };
            }
            // On this request's own thread: a broker that does not answer holds only this call.
            EngineCall::KafkaTopics { args } => {
                return match self.runner.kafka_topics(args) {
                    Ok(topics) => EngineResponse::ok(request.id, &topics),
                    Err(error) => EngineResponse::err(request.id, error),
                };
            }
            // On this request's own thread too: a server that does not answer holds only this.
            EngineCall::ReflectMethods { args, fresh } => {
                return respond(request.id, self.runner.reflect_methods(args, *fresh));
            }
            EngineCall::MessageShape {
                node_id,
                draft,
                environment,
            } if self.runner.reflects(node_id, draft.as_ref()) => {
                return respond(
                    request.id,
                    self.runner
                        .reflected_shape(node_id, draft.as_ref(), environment.as_deref()),
                );
            }
            EngineCall::MessageSkeleton {
                node_id: Some(node_id),
                draft,
                environment,
                ..
            } if self.runner.reflects(node_id, draft.as_ref()) => {
                return respond(
                    request.id,
                    self.runner
                        .reflected_skeleton(node_id, draft.as_ref(), environment.as_deref()),
                );
            }
            _ => {}
        }
        if let Some(answer) = self
            .mock
            .answer(&request.call)
            .or_else(|| self.code_mocks.answer(&request.call))
        {
            return match answer {
                Ok(data) => EngineResponse::ok(request.id, &data),
                Err(error) => EngineResponse::err(request.id, error),
            };
        }
        match self.live.answer(&request) {
            Some(response) => response,
            // The body store's windows: only runs fill it, and it lives here with them.
            None => self.engine.answer(None, None, request),
        }
    }

    /// Save as example: the kept call or the stored response body is here, beside the listener,
    /// which answers with the new example at once rather than after the watcher's next batch.
    fn save_example(&self, node_id: &str, name: &str, from: &ExampleSource) -> Result<SavedExample, EngineError> {
        let saved = match from {
            ExampleSource::MockCall { call_id, status } => {
                let call = self.mock.whole_call(*call_id)?;
                let mut answer = received_answer(&call);
                if let Some(status) = status {
                    answer.status = *status;
                }
                save_example(&self.root, node_id, name, ExampleCall::Received(&call), &answer)
            }
            ExampleSource::Response {
                status,
                status_text,
                headers,
                body,
            } => {
                let body = match body {
                    Some(handle) => Some(
                        lock(&self.bodies)
                            .window(handle, 0, u64::MAX)
                            .map_err(engine_error)?
                            .text,
                    ),
                    None => None,
                };
                let answer = ExampleAnswer {
                    status: *status,
                    status_text: status_text.clone(),
                    headers: headers.clone(),
                    body,
                };
                save_example(&self.root, node_id, name, ExampleCall::Sent, &answer)
            }
        }
        .map_err(engine_error)?;
        self.mock.reload();
        Ok(SavedExample {
            file: saved.example.file,
            name: saved.example.name,
            request: saved.request,
        })
    }
}

/// An engine host in the test's own process, answering as the shell would read it.
#[cfg(test)]
pub struct InProcess(Served);

#[cfg(test)]
impl InProcess {
    pub fn new(root: &str, post: Post) -> Option<Self> {
        let pushes = Arc::clone(&post);
        let outgoing = move |outgoing| {
            if let Outgoing::Push(push) = outgoing {
                pushes(push);
            }
        };
        Served::new(root, outgoing, post).map(Self)
    }

    pub fn call(&self, call: HostCall) -> Option<crate::hosts::Reply> {
        let (kind, body) = self.0.reply(call)?;
        crate::hosts::reply(kind, &body)
    }
}

/// Serves `root` until the shell closes this process's input; the exit code.
pub fn serve(args: &[String]) -> i32 {
    let Some(root) = args.first().filter(|root| !root.is_empty()) else {
        eprintln!("{}", tag_line(Level::Error, "usage: preman --engine-host <workspace>"));
        return USAGE_EXIT;
    };
    // Electron's host is a Node process, whose death the shell learns of with a Node diagnostic
    // report. A Rust host has no report to write; it says what panicked, at `fatal`, one tagged
    // line per line so the shell's log keeps the level for all of it.
    std::panic::set_hook(Box::new(|info| {
        for line in format!("{PANIC_LABEL}{info}").lines() {
            eprintln!("{}", tag_line(Level::Fatal, line));
        }
    }));
    let out = Out(Arc::new(Mutex::new(io::stdout())));
    let pushes = out.clone();
    let posts = out.clone();
    let post: Post = Arc::new(move |push: EnginePush| posts.json(PUSH, None, &push));
    let Some(served) = Served::new(
        root,
        move |outgoing| match outgoing {
            Outgoing::Catalog(json) => pushes.line(CATALOG_PUSH, None, json.as_bytes()),
            Outgoing::Push(push) => pushes.json(PUSH, None, &push),
        },
        post,
    ) else {
        return USAGE_EXIT;
    };
    let served = Arc::new(served);
    for line in io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        match serde_json::from_str::<HostRequest>(&line) {
            Ok(request) => {
                let served = Arc::clone(&served);
                let out = out.clone();
                std::thread::spawn(move || {
                    if let Some((kind, body)) = served.reply(request.call) {
                        out.line(kind, Some(request.id), &body);
                    }
                });
            }
            Err(error) => eprintln!("{}", tag_line(Level::Warn, &format!("unreadable request: {error}"))),
        }
    }
    served.mock.stop();
    served.code_mocks.stop_all();
    served.live.dispose();
    CLEAN_EXIT
}
