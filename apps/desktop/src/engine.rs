//! The stub engine (ADR-030): answers what the page asks through `engine`, and turns a `send`
//! intent into the `engine-push` events a real run would push, so the request editor and the
//! response pane can be driven and measured before the engine round.
//!
//! As the shell's [`Runner`] it plays those events through the run seam, which names the run,
//! batches its frames and posts its `run-done`. Runs replay `fixtures/run-events.jsonl` where a real run was recorded for the node, play the
//! `responses` sample's large body and event stream, and answer anything else with a small OK.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use protocol::run::{EXIT_OK, EXIT_TRANSPORT};
use protocol::sample::{EVENT_STREAM_ID, LARGE_BODY_BYTES, LARGE_BODY_ID, LONG_STREAM_ID};
use protocol::{
    Catalog, CatalogNode, CatalogProtocol, EngineCall, EngineError, EnginePush, EngineRequest, EngineResponse,
    MethodChoice, MethodChoices, ResponseHead, RunEvent, SchemaDescription, SchemaHealth, SentRequest, SseFrame,
    Status, Timings, sample,
};

use preman_runner::{BodyStore, KAFKA_ROWS_PAGE};
use protocol::flow::{
    Canceller, FlowEnvelope, FlowEvent, FlowOutcomeWire, FlowRunRequest, PacketId, PacketRef, StopReason,
};

use crate::flows::FLOW_RUN_PREFIX;
use crate::live::engine_error;
use crate::runs::{Post, Run, Runner};
use crate::workspace::lock;

/// The page's `bridge::ENGINE_PUSH_EVENT`.
pub const PUSH_EVENT: &str = "engine-push";
/// Between two events of a replayed run: long enough for "Running…" to paint, short enough that a
/// suite does not wait on it.
const EVENT_GAP: Duration = Duration::from_millis(40);
/// Between two frames of the sample stream.
const FRAME_GAP: Duration = Duration::from_millis(250);
const STREAM_FRAMES: u64 = 12;
/// The long sample: more frames than the list paints, and as many as the runs store keeps.
const LONG_STREAM_FRAMES: u64 = 1000;
const LONG_STREAM_BURST: u64 = 100;
const STREAM_WORDS: [&str; 6] = ["Hel", "lo", ", ", "wor", "ld", "!"];
const STREAM_DONE: &str = "[DONE]";
const STREAM_EVENT: &str = "delta";
const STREAM_TYPE: &str = "text/event-stream";
const JSON_TYPE: &str = "application/json";
/// The one proto the sample's gRPC requests read.
const SAMPLE_SPEC: &str = "src/main/proto/echo/echo.proto";
const SAMPLE_ORIGIN: &str = "http://127.0.0.1:8080";
const SAMPLE_AUTHORITY: &str = "127.0.0.1:50051";
const UNSUPPORTED: &str = "the stub engine does not do this yet";

/// One event and how long to wait before it.
pub struct Step {
    pub delay: Duration,
    pub push: EnginePush,
}

pub struct Engine {
    bodies: Arc<Mutex<BodyStore>>,
    recorded: Vec<EnginePush>,
}

fn unsupported(kind: &str) -> EngineError {
    EngineError {
        message: format!("{UNSUPPORTED}: {kind}"),
        details: vec!["the engine round replaces this stub behind the same command".to_owned()],
        exit_code: 1,
    }
}

fn answer<T: serde::Serialize>(id: u64, result: Result<T, EngineError>) -> EngineResponse {
    match result {
        Ok(data) => EngineResponse::ok(id, &data),
        Err(error) => EngineResponse::err(id, error),
    }
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64() * 1000.0)
}

fn event(push: RunEvent) -> EnginePush {
    EnginePush::RunEvent { event: push }
}

fn done(run_id: &str) -> EnginePush {
    EnginePush::RunDone {
        run_id: run_id.to_owned(),
        warnings: Vec::new(),
        cancelled: false,
        error: None,
    }
}

fn timings(duration_ms: f64) -> Timings {
    Timings(vec![("durationMs".to_owned(), duration_ms)])
}

/// A JSON array of records, pretty-printed, at least `bytes` long.
fn large_json(bytes: usize) -> Vec<u8> {
    let mut out = String::with_capacity(bytes + 256);
    out.push_str("[\n");
    let mut id = 0_u64;
    while out.len() < bytes {
        if id > 0 {
            out.push_str(",\n");
        }
        out.push_str(&format!(
            "  {{\n    \"id\": {id},\n    \"name\": \"record {id:07}\",\n    \"tags\": [\"alpha\", \"beta\"],\n    \"price\": {}.5,\n    \"active\": {}\n  }}",
            id % 1000,
            id.is_multiple_of(2)
        ));
        id += 1;
    }
    out.push_str("\n]\n");
    out.into_bytes()
}

impl Engine {
    /// The stub, keeping bodies in `bodies`: the store the run seam publishes into and the
    /// `body-*` calls read, real engine or not.
    pub fn new(bodies: Arc<Mutex<BodyStore>>) -> Self {
        Self {
            bodies,
            recorded: sample::recorded_pushes(),
        }
    }

    pub fn answer(
        &self,
        catalog: Option<&Catalog>,
        git: Option<protocol::GitStatus>,
        request: EngineRequest,
    ) -> EngineResponse {
        let id = request.id;
        let mut bodies = lock(&self.bodies);
        match request.call {
            EngineCall::Catalog => EngineResponse::ok(id, &catalog),
            EngineCall::GitStatus => EngineResponse::ok(id, &git),
            EngineCall::ReadNode { node_id } => answer(
                id,
                catalog
                    .and_then(|catalog| sample::document(catalog, &node_id))
                    .ok_or_else(|| EngineError {
                        message: format!("no request {node_id} in this workspace"),
                        details: Vec::new(),
                        exit_code: 1,
                    }),
            ),
            EngineCall::ListMethods { .. } => EngineResponse::ok(id, &methods(catalog)),
            EngineCall::ReflectMethods { .. } => EngineResponse::ok(id, &reflected(catalog)),
            EngineCall::DescribeSchema { proto, .. } => EngineResponse::ok(id, &schema(catalog, proto.as_deref())),
            EngineCall::MessageSkeleton { .. } => EngineResponse::ok(id, &"{\n  \"text\": \"\"\n}"),
            EngineCall::MessageShape { .. } => EngineResponse::ok(id, &sample::message_shape()),
            // The sample checks nothing, so a spec's screenshot of a sample body never changes
            // with the checkers; the live suite proves them.
            EngineCall::CheckText { .. } => EngineResponse::ok(id, &Vec::<protocol::TextProblem>::new()),
            EngineCall::FlowKinds => EngineResponse::ok(id, &sample::flow_kinds()),
            EngineCall::SqlConnections { .. } => EngineResponse::ok(id, &sample::sql_connections()),
            EngineCall::SqlTarget { connection, .. } => EngineResponse::ok(id, &sample::sql_target(&connection)),
            // The sample's catalog holds no SQL request.
            EngineCall::SqlBrands { .. } => {
                EngineResponse::ok(id, &std::collections::BTreeMap::<String, Option<String>>::new())
            }
            // Formatting reads no workspace, so the sample formats as the engine does.
            EngineCall::SqlFormat { text, .. } => answer(
                id,
                preman_api::sql::format_for(&text, None).map_err(crate::live::engine_error),
            ),
            // The sample holds no transaction: whatever it is asked, that is how it ended.
            EngineCall::SqlFinish { commit, .. } => {
                EngineResponse::ok(id, &if commit { "committed" } else { "rolled-back" })
            }
            EngineCall::SqlConnectionPlaces { .. } => EngineResponse::ok(id, &sample::sql_connection_places()),
            EngineCall::SqlConnectionRead { name, .. } => match sample::sql_connection(&name) {
                Some(detail) => EngineResponse::ok(id, &detail),
                None => EngineResponse::err(
                    id,
                    EngineError {
                        message: format!("no connection named \"{name}\""),
                        details: Vec::new(),
                        exit_code: 1,
                    },
                ),
            },
            // The sample writes no file: a save, a copy or a delete is answered as done.
            EngineCall::SqlConnectionSave { .. } | EngineCall::SqlConnectionDelete { .. } => {
                EngineResponse::ok(id, &())
            }
            EngineCall::SqlConnectionDuplicate { name } => EngineResponse::ok(id, &format!("{name}_copy")),
            EngineCall::SqlConnectionTest { url, .. } => EngineResponse::ok(id, &sample::sql_connection_test(&url)),
            EngineCall::SqlConnectionUsedBy { .. } => {
                EngineResponse::ok(id, &Vec::<protocol::connection::ConnectionUse>::new())
            }
            EngineCall::SqlConnectionMovePassword { name, url, .. } => {
                EngineResponse::ok(id, &sample::sql_moved_password(&name, &url))
            }
            EngineCall::SqlConnectionSources { url, environment } => {
                EngineResponse::ok(id, &sample::sql_connection_sources(&url, environment.as_deref()))
            }
            EngineCall::Variables { environment, .. } => {
                EngineResponse::ok(id, &sample::variables(environment.as_deref()))
            }
            EngineCall::DynamicVariables => EngineResponse::ok(id, &preman_api::variables::dynamic_variable_names()),
            EngineCall::FlowSchemaFromExample { json } => answer(id, crate::flows::schema_from_example(&json)),
            // The sample has no `.postman/preman.yaml` to write: it answers as if it had one
            // holding just this setting.
            EngineCall::FlowScriptsWrite { value, .. } => EngineResponse::ok(
                id,
                &protocol::flow::ScriptsWrite {
                    flow: value,
                    workspace: None,
                },
            ),
            EngineCall::FlowDefaults => EngineResponse::ok(id, &protocol::flow::FlowDefaults::default()),
            EngineCall::SetFlowDefaults { scripts_write } => {
                EngineResponse::ok(id, &protocol::flow::FlowDefaults { scripts_write })
            }
            EngineCall::BodyHead { handle } => answer(id, bodies.head(&handle).map_err(engine_error)),
            EngineCall::BodyWindow { handle, offset, length } => answer(
                id,
                bodies
                    .window(&handle, offset, length.unwrap_or(protocol::BODY_WINDOW_BYTES))
                    .map_err(engine_error),
            ),
            EngineCall::BodySearch { handle, query, limit } => {
                answer(id, bodies.search(&handle, &query, limit).map_err(engine_error))
            }
            EngineCall::BodyFormat { handle } => answer(id, bodies.format(&handle).map_err(engine_error)),
            EngineCall::BodyRelease { handle } => {
                bodies.release(&handle);
                EngineResponse::ok(id, &())
            }
            EngineCall::KafkaRows { handle, before, limit } => answer(
                id,
                bodies
                    .kafka_rows(
                        &handle,
                        before,
                        limit.map_or(KAFKA_ROWS_PAGE, |limit| usize::try_from(limit).unwrap_or(usize::MAX)),
                    )
                    .map_err(engine_error),
            ),
            EngineCall::KafkaRecord { handle, seq } => {
                answer(id, bodies.kafka_record(&handle, seq).map_err(engine_error))
            }
            other => EngineResponse::err(id, unsupported(&kind(&other))),
        }
    }

    /// The events one send of `node_id` pushes as `run_id`, with fresh body handles.
    pub fn steps(&self, run_id: &str, node_id: &str, node: Option<&CatalogNode>) -> Vec<Step> {
        let name = node.map_or_else(|| node_id.to_owned(), |node| node.name.clone());
        let pushes = match node_id {
            LARGE_BODY_ID => self.large_body(run_id, node_id, &name),
            EVENT_STREAM_ID => return self.stream(run_id, node_id, &name, STREAM_FRAMES, 1, FRAME_GAP),
            LONG_STREAM_ID => {
                return self.stream(run_id, node_id, &name, LONG_STREAM_FRAMES, LONG_STREAM_BURST, EVENT_GAP);
            }
            _ => self.replay(run_id, node_id).unwrap_or_else(|| {
                let grpc = node.is_some_and(|node| node.protocol == Some(CatalogProtocol::Grpc));
                self.small_ok(run_id, node_id, &name, grpc)
            }),
        };
        pushes.into_iter().map(|push| Step { delay: EVENT_GAP, push }).collect()
    }

    fn opening(run_id: &str, node_id: &str, name: &str, sent: SentRequest, target: String) -> Vec<EnginePush> {
        vec![
            event(RunEvent::RunStart {
                run_id: run_id.to_owned(),
                total: 1,
            }),
            event(RunEvent::RequestStart {
                run_id: run_id.to_owned(),
                node_id: node_id.to_owned(),
                name: name.to_owned(),
                iteration: 0,
            }),
            event(RunEvent::RequestSent {
                run_id: run_id.to_owned(),
                node_id: node_id.to_owned(),
                target,
                sent,
            }),
        ]
    }

    fn closing(run_id: &str, node_id: &str) -> Vec<EnginePush> {
        vec![
            event(RunEvent::RequestEnd {
                run_id: run_id.to_owned(),
                node_id: node_id.to_owned(),
                exit_code: EXIT_OK,
                return_code: None,
            }),
            event(RunEvent::RunEnd {
                run_id: run_id.to_owned(),
                exit_code: EXIT_OK,
            }),
            done(run_id),
        ]
    }

    fn http_get(path: &str) -> (SentRequest, String) {
        let url = format!("{SAMPLE_ORIGIN}/{path}");
        (
            SentRequest::Http {
                method: "GET".to_owned(),
                url: url.clone(),
                headers: vec![("accept".to_owned(), "*/*".to_owned())],
                body: None,
            },
            format!("GET {url}"),
        )
    }

    fn head(
        run_id: &str,
        node_id: &str,
        status: Status,
        content_type: &str,
        duration_ms: f64,
        streaming: bool,
    ) -> EnginePush {
        event(RunEvent::ResponseHead {
            run_id: run_id.to_owned(),
            node_id: node_id.to_owned(),
            head: ResponseHead {
                status,
                headers: vec![("content-type".to_owned(), content_type.to_owned())],
                timings: if streaming {
                    Timings(vec![("headersMs".to_owned(), duration_ms)])
                } else {
                    timings(duration_ms)
                },
            },
            streaming,
        })
    }

    fn body(&self, run_id: &str, node_id: &str, bytes: Vec<u8>, content_type: &str) -> EnginePush {
        event(RunEvent::ResponseBody {
            run_id: run_id.to_owned(),
            node_id: node_id.to_owned(),
            body: lock(&self.bodies).publish(bytes, Some(content_type.to_owned())),
        })
    }

    fn large_body(&self, run_id: &str, node_id: &str, name: &str) -> Vec<EnginePush> {
        let (sent, target) = Self::http_get("large-body");
        let mut pushes = Self::opening(run_id, node_id, name, sent, target);
        pushes.push(Self::head(run_id, node_id, Status::Code(200), JSON_TYPE, 182.4, false));
        pushes.push(self.body(run_id, node_id, large_json(LARGE_BODY_BYTES), JSON_TYPE));
        pushes.extend(Self::closing(run_id, node_id));
        pushes
    }

    fn small_ok(&self, run_id: &str, node_id: &str, name: &str, grpc: bool) -> Vec<EnginePush> {
        let (sent, target, status, body) = if grpc {
            let message = serde_json::json!({ "text": "hello" });
            (
                SentRequest::Grpc {
                    method_path: "test.echo.EchoService.Echo".to_owned(),
                    metadata: Vec::new(),
                    message,
                },
                format!("grpc://{SAMPLE_AUTHORITY}/test.echo.EchoService.Echo"),
                Status::Name("OK".to_owned()),
                "{\n  \"text\": \"hello\",\n  \"return_code\": \"OK\"\n}",
            )
        } else {
            let (sent, target) = Self::http_get(&name.to_lowercase().replace(' ', "-"));
            (sent, target, Status::Code(200), "{\"ok\":true}")
        };
        let mut pushes = Self::opening(run_id, node_id, name, sent, target);
        pushes.push(Self::head(run_id, node_id, status, JSON_TYPE, 12.3, false));
        pushes.push(self.body(run_id, node_id, body.as_bytes().to_vec(), JSON_TYPE));
        pushes.extend(Self::closing(run_id, node_id));
        pushes
    }

    /// `frames` events, `burst` to a push and `gap` between pushes, the last one `[DONE]`.
    fn stream(&self, run_id: &str, node_id: &str, name: &str, frames: u64, burst: u64, gap: Duration) -> Vec<Step> {
        let (sent, target) = Self::http_get("event-stream");
        let quick = |push| Step { delay: EVENT_GAP, push };
        let mut steps: Vec<Step> = Self::opening(run_id, node_id, name, sent, target)
            .into_iter()
            .map(quick)
            .collect();
        steps.push(quick(Self::head(
            run_id,
            node_id,
            Status::Code(200),
            STREAM_TYPE,
            8.1,
            true,
        )));
        let mut raw = String::new();
        let started = now_ms();
        let mut pending = Vec::new();
        for seq in 1..=frames {
            let data = if seq == frames {
                STREAM_DONE.to_owned()
            } else {
                let word = STREAM_WORDS[usize::try_from(seq).unwrap_or(0) % STREAM_WORDS.len()];
                serde_json::json!({ "delta": word }).to_string()
            };
            raw.push_str(&format!("event: {STREAM_EVENT}\ndata: {data}\n\n"));
            #[expect(clippy::cast_precision_loss, reason = "at most a thousand frames")]
            let at = started + ((seq / burst) as f64) * gap.as_secs_f64() * 1000.0;
            pending.push(SseFrame {
                seq,
                at,
                event: STREAM_EVENT.to_owned(),
                data,
                id: String::new(),
            });
            if seq % burst == 0 || seq == frames {
                steps.push(Step {
                    delay: gap,
                    push: event(RunEvent::ResponseFrames {
                        run_id: run_id.to_owned(),
                        node_id: node_id.to_owned(),
                        frames: std::mem::take(&mut pending),
                        dropped: 0,
                        byte_length: u64::try_from(raw.len()).unwrap_or(u64::MAX),
                    }),
                });
            }
        }
        steps.push(quick(event(RunEvent::StreamEnd {
            run_id: run_id.to_owned(),
            node_id: node_id.to_owned(),
            total: frames,
            duration_ms: 3012.6,
            cut_short: None,
        })));
        steps.push(quick(self.body(run_id, node_id, raw.into_bytes(), STREAM_TYPE)));
        steps.extend(Self::closing(run_id, node_id).into_iter().map(quick));
        steps
    }

    /// The recorded run `node_id` first appears in, as one run of that node alone.
    fn replay(&self, run_id: &str, node_id: &str) -> Option<Vec<EnginePush>> {
        let source = self.recorded.iter().find_map(|push| match push {
            EnginePush::RunEvent { event } if event.node_id() == Some(node_id) => Some(event.run_id().to_owned()),
            _ => None,
        })?;
        let alone = self.recorded.iter().any(|push| {
            matches!(push, EnginePush::RunEvent { event: RunEvent::RunStart { run_id, total } } if *run_id == source && *total == 1)
        });
        let mut pushes = Vec::new();
        let mut exit = EXIT_OK;
        for push in &self.recorded {
            match push {
                EnginePush::RunEvent { event } if event.run_id() == source => {
                    if !alone && event.node_id() != Some(node_id) {
                        continue;
                    }
                    if let RunEvent::RequestEnd { exit_code, .. } = event {
                        exit = *exit_code;
                    }
                    pushes.push(EnginePush::RunEvent {
                        event: self.rebased(event, run_id),
                    });
                }
                EnginePush::RunDone {
                    run_id: done_id,
                    warnings,
                    cancelled,
                    error,
                } if *done_id == source && alone => pushes.push(EnginePush::RunDone {
                    run_id: run_id.to_owned(),
                    warnings: warnings.clone(),
                    cancelled: *cancelled,
                    error: error.clone(),
                }),
                _ => {}
            }
        }
        if !alone {
            pushes.insert(
                0,
                event(RunEvent::RunStart {
                    run_id: run_id.to_owned(),
                    total: 1,
                }),
            );
            pushes.push(event(RunEvent::RunEnd {
                run_id: run_id.to_owned(),
                exit_code: exit,
            }));
            pushes.push(done(run_id));
        }
        Some(pushes)
    }

    /// `event` moved to `run_id`, with any body published again under a fresh handle.
    fn rebased(&self, event: &RunEvent, run_id: &str) -> RunEvent {
        let mut value = serde_json::to_value(event).unwrap_or_default();
        value["runId"] = serde_json::Value::from(run_id);
        let mut rebased: RunEvent = serde_json::from_value(value).unwrap_or_else(|_| event.clone());
        if let RunEvent::ResponseBody { body, .. } = &mut rebased {
            let published = lock(&self.bodies).publish(body.preview.clone().into_bytes(), body.content_type.clone());
            body.handle = published.handle;
        }
        rebased
    }
}

/// Plays [`Engine::steps`] through the seam; a replayed `run-done` becomes the run's result.
impl Runner for Engine {
    fn run(&self, run: &Run) -> Result<Vec<String>, EngineError> {
        for step in self.steps(run.run_id(), &run.args().node_id, run.node()) {
            if !run.wait(step.delay) {
                return Ok(Vec::new());
            }
            match step.push {
                EnginePush::RunEvent { event } => run.emit(event),
                EnginePush::RunDone { warnings, error, .. } => return error.map_or(Ok(warnings), Err),
                _ => {}
            }
        }
        Ok(Vec::new())
    }
}

/// The sample's flow runs: a run of `SAMPLE_FLOW_ID` plays the recorded run of it an event per
/// [`EVENT_GAP`], whatever its inputs, its bodies republished so the response viewer can open them.
/// A cancel ends it as the engine does, with a cancelled `run-end`; `flow-done` is always last.
pub struct SampleFlows {
    bodies: Arc<Mutex<BodyStore>>,
    post: Post,
    next: AtomicU64,
    live: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl SampleFlows {
    pub fn new(bodies: Arc<Mutex<BodyStore>>, post: Post) -> Self {
        Self {
            bodies,
            post,
            next: AtomicU64::new(1),
            live: Mutex::new(HashMap::new()),
        }
    }

    pub fn start(self: &Arc<Self>, request: &FlowRunRequest) -> Result<String, EngineError> {
        if request.node_id != sample::SAMPLE_FLOW_ID {
            return Err(EngineError {
                message: format!("the stub engine runs {} only", sample::SAMPLE_FLOW_ID),
                details: Vec::new(),
                exit_code: 1,
            });
        }
        let run_id = format!("{FLOW_RUN_PREFIX}{}", self.next.fetch_add(1, Ordering::Relaxed));
        let cancelled = Arc::new(AtomicBool::new(false));
        lock(&self.live).insert(run_id.clone(), Arc::clone(&cancelled));
        let flows = Arc::clone(self);
        let id = run_id.clone();
        std::thread::spawn(move || flows.play(&id, &cancelled));
        Ok(run_id)
    }

    pub fn cancel(&self, run_id: &str) {
        if let Some(cancelled) = lock(&self.live).get(run_id) {
            cancelled.store(true, Ordering::Relaxed);
        }
    }

    fn play(&self, run_id: &str, cancelled: &AtomicBool) {
        let started = Instant::now();
        let mut firings = 0;
        let mut handles = HashMap::new();
        for mut envelope in sample::recorded_flow_run(run_id) {
            std::thread::sleep(EVENT_GAP);
            if cancelled.load(Ordering::Relaxed) {
                let seq = envelope.seq;
                let at_ms = started.elapsed().as_secs_f64() * 1000.0;
                envelope = FlowEnvelope {
                    run_id: run_id.to_owned(),
                    seq,
                    t_ms: at_ms,
                    event: FlowEvent::RunEnd {
                        outcome: FlowOutcomeWire {
                            outputs: Vec::new(),
                            nodes: 0,
                            firings,
                        },
                        exit_code: EXIT_TRANSPORT,
                        stop: StopReason::Cancelled {
                            by: Canceller::User,
                            at_ms,
                        },
                    },
                };
            }
            match &mut envelope.event {
                FlowEvent::FiringEnd { .. } => firings += 1,
                FlowEvent::Emit { packet, .. } => self.republish(run_id, packet, &mut handles),
                FlowEvent::FiringStart { inputs, .. } => {
                    for packet in inputs {
                        self.republish(run_id, packet, &mut handles);
                    }
                }
                FlowEvent::Resolved { values, .. } => {
                    for packet in values.iter_mut().filter_map(|value| value.value.as_mut()) {
                        self.republish(run_id, packet, &mut handles);
                    }
                }
                FlowEvent::Request {
                    event: RunEvent::ResponseBody { body, .. },
                    ..
                } => {
                    let published =
                        lock(&self.bodies).publish(body.preview.clone().into_bytes(), body.content_type.clone());
                    body.handle = published.handle;
                }
                _ => {}
            }
            let last = matches!(envelope.event, FlowEvent::RunEnd { .. });
            (self.post)(EnginePush::FlowEvent { events: vec![envelope] });
            if last {
                break;
            }
        }
        lock(&self.live).remove(run_id);
        (self.post)(EnginePush::FlowDone {
            run_id: run_id.to_owned(),
            error: None,
        });
    }

    /// A recorded packet longer than its preview gets its whole JSON into the body store, once
    /// per run, so the page reads it by handle as it would a live run's.
    fn republish(&self, run_id: &str, packet: &mut PacketRef, handles: &mut HashMap<PacketId, Option<String>>) {
        if packet.body_handle.is_none() {
            return;
        }
        let handle = handles.entry(packet.id).or_insert_with(|| {
            let whole = sample::recorded_flow_packet(packet.id).unwrap_or_else(|| packet.preview.clone());
            lock(&self.bodies).keep(run_id, whole.into_bytes(), Some(JSON_TYPE.to_owned()))
        });
        packet.body_handle.clone_from(handle);
    }
}

fn kind(call: &EngineCall) -> String {
    serde_json::to_value(call)
        .ok()
        .and_then(|value| value.get("kind").and_then(|kind| kind.as_str().map(str::to_owned)))
        .unwrap_or_default()
}

/// The sample's one proto, loading: the chip's healthy state, with the methods the picker lists.
/// A chosen file is taken as it is, so a spec can choose one without a disk behind it.
fn schema(catalog: Option<&Catalog>, proto: Option<&str>) -> SchemaDescription {
    let spec = proto.unwrap_or(SAMPLE_SPEC);
    SchemaDescription {
        health: SchemaHealth::Ok,
        location: Some(spec.to_owned()),
        file: Some(spec.to_owned()),
        label: Some(spec.to_owned()),
        declared: proto.is_none(),
        fallback: false,
        methods: methods(catalog).methods.into_iter().map(|m| m.method_path).collect(),
        request_streams: Vec::new(),
        failure: None,
    }
}

/// Every method path the workspace's requests name, as the picker lists them.
fn methods(catalog: Option<&Catalog>) -> MethodChoices {
    let mut methods: Vec<MethodChoice> = Vec::new();
    for node in catalog.iter().flat_map(|catalog| catalog.nodes.iter()) {
        let Some(document) = catalog.and_then(|catalog| sample::document(catalog, &node.id)) else {
            continue;
        };
        let Some(path) = document.data.get("methodPath").and_then(|path| path.as_str()) else {
            continue;
        };
        if methods.iter().any(|method| method.method_path == path) {
            continue;
        }
        let (service, method) = path.rsplit_once('.').unwrap_or(("", path));
        methods.push(MethodChoice {
            method_path: path.to_owned(),
            service_name: service.to_owned(),
            method_name: method.to_owned(),
            spec: SAMPLE_SPEC.to_owned(),
            spec_label: "echo.proto".to_owned(),
            request_type: format!("{service}Request"),
            response_type: format!("{service}Response"),
            streaming: false,
            request_stream: false,
            response_stream: false,
            schema_location: None,
            undeclared: false,
        });
    }
    let protos = vec![protocol::MethodSource {
        spec_label: "echo.proto".to_owned(),
        origin: protocol::ProtoOrigin::Declared,
        health: protocol::SpecHealth {
            spec: SAMPLE_SPEC.to_owned(),
            state: protocol::SpecState::Ok,
            methods: methods.len(),
            failure: None,
            import_roots: Vec::new(),
            used_by: Vec::new(),
        },
    }];
    MethodChoices {
        methods,
        warnings: Vec::new(),
        protos,
        reflection: None,
    }
}

/// The sample's methods as a server that answers reflection would serve them.
fn reflected(catalog: Option<&Catalog>) -> MethodChoices {
    MethodChoices {
        protos: Vec::new(),
        reflection: Some(protocol::ReflectionSource {
            authority: SAMPLE_AUTHORITY.to_owned(),
            failure: None,
        }),
        ..methods(catalog)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine() -> Engine {
        Engine::new(Arc::new(Mutex::new(BodyStore::default())))
    }

    fn send(engine: &Engine, catalog: &Catalog, node_id: &str) -> (String, Vec<Step>) {
        let node = catalog.nodes.iter().find(|node| node.id == node_id);
        ("run-1".to_owned(), engine.steps("run-1", node_id, node))
    }

    fn types(steps: &[Step]) -> Vec<String> {
        steps
            .iter()
            .map(|step| match &step.push {
                EnginePush::RunEvent { event } => serde_json::to_value(event).unwrap()["type"]
                    .as_str()
                    .unwrap()
                    .to_owned(),
                EnginePush::RunDone { .. } => "done".to_owned(),
                _ => "other".to_owned(),
            })
            .collect()
    }

    #[test]
    fn given_a_recorded_node_when_sent_then_its_events_replay_as_one_run() {
        let engine = engine();
        let catalog = sample::named("http-ws").unwrap();
        let (run_id, steps) = send(&engine, &catalog, "postman/collections/admin/Login.request.yaml");
        assert_eq!(
            types(&steps),
            [
                "run-start",
                "request-start",
                "request-sent",
                "response-head",
                "response-body",
                "test",
                "test",
                "request-end",
                "run-end",
                "done"
            ]
        );
        let EnginePush::RunEvent {
            event: RunEvent::ResponseBody {
                run_id: owner, body, ..
            },
        } = &steps[4].push
        else {
            panic!("not a body");
        };
        assert_eq!(owner, &run_id);
        let window = lock(&engine.bodies).window(&body.handle, 0, 1024).unwrap();
        assert!(window.text.contains("jwt-123"));
    }

    #[test]
    fn given_a_failing_grpc_node_when_sent_then_its_whole_run_replays() {
        let engine = engine();
        let catalog = sample::named("ws").unwrap();
        let (_, steps) = send(&engine, &catalog, "postman/collections/payment/Echo.request.yaml");
        assert!(types(&steps).contains(&"response-failure".to_owned()));
        assert_eq!(types(&steps).last().unwrap(), "done");
    }

    #[test]
    fn given_the_responses_sample_when_sent_then_a_large_body_and_a_stream_come_back() {
        let engine = engine();
        let catalog = sample::responses();
        let (_, steps) = send(&engine, &catalog, LARGE_BODY_ID);
        let body = steps.iter().find_map(|step| match &step.push {
            EnginePush::RunEvent {
                event: RunEvent::ResponseBody { body, .. },
            } => Some(body.clone()),
            _ => None,
        });
        let body = body.unwrap();
        assert!(body.truncated);
        assert!(body.byte_length >= u64::try_from(LARGE_BODY_BYTES).unwrap());
        let (_, steps) = send(&engine, &catalog, EVENT_STREAM_ID);
        let frames = types(&steps).iter().filter(|kind| *kind == "response-frames").count();
        assert_eq!(frames, usize::try_from(STREAM_FRAMES).unwrap());
    }

    #[test]
    fn given_engine_requests_when_answered_then_documents_and_windows_come_back() {
        let engine = engine();
        let catalog = sample::named("ws").unwrap();
        let read = EngineRequest {
            id: 7,
            call: EngineCall::ReadNode {
                node_id: "postman/collections/payment/Ping.request.yaml".to_owned(),
            },
        };
        let document: protocol::NodeDocument = engine.answer(Some(&catalog), None, read).into_result().unwrap();
        assert!(document.text.contains("Ping"));
        let missing = EngineRequest {
            id: 8,
            call: EngineCall::BodyHead {
                handle: "body-99".to_owned(),
            },
        };
        let error = engine
            .answer(Some(&catalog), None, missing)
            .into_result::<protocol::BodyHead>()
            .unwrap_err();
        assert!(error.message.contains("body-99"));
        let methods: MethodChoices = engine
            .answer(
                Some(&catalog),
                None,
                EngineRequest {
                    id: 9,
                    call: EngineCall::ListMethods {
                        node_id: None,
                        draft: None,
                    },
                },
            )
            .into_result()
            .unwrap();
        assert!(methods.methods.iter().any(|method| method.method_name == "Echo"));
        let schema: SchemaDescription = engine
            .answer(
                Some(&catalog),
                None,
                EngineRequest {
                    id: 10,
                    call: EngineCall::DescribeSchema {
                        node_id: "n".to_owned(),
                        draft: None,
                        proto: None,
                    },
                },
            )
            .into_result()
            .unwrap();
        assert_eq!(schema.health, SchemaHealth::Ok);
        assert_eq!(
            schema.methods,
            methods.methods.into_iter().map(|m| m.method_path).collect::<Vec<_>>()
        );
    }

    fn sample_flows() -> (Arc<SampleFlows>, std::sync::mpsc::Receiver<EnginePush>) {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = Mutex::new(sender);
        let post: Post = Arc::new(move |push| {
            let _ = lock(&sender).send(push);
        });
        let flows = Arc::new(SampleFlows::new(Arc::new(Mutex::new(BodyStore::default())), post));
        (flows, receiver)
    }

    fn until_done(receiver: &std::sync::mpsc::Receiver<EnginePush>) -> Vec<FlowEnvelope> {
        let mut events = Vec::new();
        loop {
            match receiver.recv_timeout(Duration::from_secs(10)).expect("the run ends") {
                EnginePush::FlowEvent { events: batch } => events.extend(batch),
                EnginePush::FlowDone { .. } => return events,
                _ => {}
            }
        }
    }

    #[test]
    fn given_the_sample_flow_when_run_then_the_recording_plays_to_its_run_end_and_flow_done() {
        let (flows, receiver) = sample_flows();
        let run_id = flows
            .start(&FlowRunRequest::new(sample::SAMPLE_FLOW_ID.to_owned()))
            .unwrap();
        let events = until_done(&receiver);
        assert_eq!(events.len(), sample::recorded_flow_run(&run_id).len());
        assert!(events.iter().all(|envelope| envelope.run_id == run_id));
        assert!(matches!(
            events.last().map(|envelope| &envelope.event),
            Some(FlowEvent::RunEnd { exit_code: EXIT_OK, .. })
        ));
    }

    #[test]
    fn given_a_long_packet_in_the_sample_flow_when_played_then_its_handle_reads_its_whole_json() {
        let bodies = Arc::new(Mutex::new(BodyStore::default()));
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = Mutex::new(sender);
        let post: Post = Arc::new(move |push| {
            let _ = lock(&sender).send(push);
        });
        let flows = Arc::new(SampleFlows::new(Arc::clone(&bodies), post));
        flows
            .start(&FlowRunRequest::new(sample::SAMPLE_FLOW_ID.to_owned()))
            .unwrap();
        let events = until_done(&receiver);
        let mut handles = Vec::new();
        for envelope in &events {
            match &envelope.event {
                FlowEvent::Emit { packet, .. } => handles.extend(packet.body_handle.clone().map(|h| (packet.id, h))),
                FlowEvent::FiringStart { inputs, .. } => {
                    handles.extend(inputs.iter().filter_map(|p| p.body_handle.clone().map(|h| (p.id, h))));
                }
                _ => {}
            }
        }
        assert!(!handles.is_empty());
        for (id, handle) in handles {
            let whole = sample::recorded_flow_packet(id).unwrap();
            let window = lock(&bodies).window(&handle, 0, whole.len() as u64).unwrap();
            assert!(window.eof);
            assert_eq!(window.text, whole);
        }
    }

    #[test]
    fn given_the_sample_flow_when_cancelled_then_it_ends_cancelled_by_you() {
        let (flows, receiver) = sample_flows();
        let run_id = flows
            .start(&FlowRunRequest::new(sample::SAMPLE_FLOW_ID.to_owned()))
            .unwrap();
        flows.cancel(&run_id);
        let events = until_done(&receiver);
        assert!(matches!(
            events.last().map(|envelope| &envelope.event),
            Some(FlowEvent::RunEnd {
                exit_code: EXIT_TRANSPORT,
                stop: StopReason::Cancelled {
                    by: Canceller::User,
                    ..
                },
                ..
            })
        ));
    }

    #[test]
    fn given_another_flow_when_run_on_the_stub_then_it_is_refused() {
        let (flows, _receiver) = sample_flows();
        let error = flows
            .start(&FlowRunRequest::new("postman/flows/nested.flow".to_owned()))
            .unwrap_err();
        assert!(error.message.contains(sample::SAMPLE_FLOW_ID), "{}", error.message);
    }
}
