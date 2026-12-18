//! A streaming gRPC call: each message a frame as it comes, `onMessage` once per received
//! message, and the received messages as the body when the stream ends (plan 037, decisions 4-9).

use std::collections::VecDeque;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use indexmap::IndexMap;
use preman_errors::PremanError;
use preman_grpc::client::stream::BoxFuture;
use preman_grpc::client::{
    GrpcStreamSink, InvokeOptions, InvokeResult, Outgoing, StreamDeadline, StreamOptions,
};
use preman_grpc::message::parse_message_body;
use preman_grpc::schema::ResolvedMethod;
use preman_grpc::target::GrpcTarget;
use preman_http::headers::KeyValue;
use preman_scripts::chain::MESSAGE_SCRIPT_TYPES;
use preman_scripts::live::LiveRequest;
use preman_scripts::sandbox::ScriptResponse;
use preman_vars::interpolate::interpolate_strict;
use preman_vars::store::VariableStore;
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

use crate::emit::{Emitter, RequestEvents, timings};
use crate::events::flatten_metadata;
use crate::faker::SharedFaker;
use crate::outcome::GrpcStreamOutcome;
use crate::runner::{Machine, RunOptions};
use crate::scripts::{ScriptSink, ThrowPolicy};
use crate::wire::{FailureStage, SseFrame, Status};

/// The most received messages a stream's body keeps, newest last (decision 5).
const STREAM_BODY_MESSAGES: usize = 10_000;
/// The most bytes of compact JSON a stream's body keeps.
const STREAM_BODY_BYTES: usize = 10 * 1024 * 1024;
const LEFT_OUT_WARNING: &str = "earlier messages were left out of the response";
const CANCELLED_WARNING: &str = "the stream was cancelled after";
const SENT_EVENT: &str = "sent";
const RECEIVED_EVENT: &str = "received";
const HEADERS_TIMING: &str = "headersMs";
const DURATION_TIMING: &str = "durationMs";
/// The status a stream shows between its headers and its end.
const OPEN_STATUS: &str = "OK";
const OPEN_CODE: i64 = 0;
const CANCELLED_NAME: &str = "CANCELLED";
/// How a stream's body is rendered for the body store.
const BODY_CONTENT_TYPE: &str = "application/json";
const BODY_INDENT: usize = 2;
/// A gRPC frame has no SSE id.
const NO_FRAME_ID: &str = "";
/// A frame's `at` when the clock is before 1970, which no frame list sorts on.
const NO_TIME: f64 = 0.0;
/// Messages sent by hand that may wait for the socket; past it a send is refused, not queued.
const OPEN_STREAM_BACKLOG: usize = 256;
const TYPED_LABEL: &str = "message";
const TYPED_BODY_LABEL: &str = "the message is not valid JSON";
const BACKLOG_FULL: &str =
    "the stream is not taking messages yet; send again once it has caught up";
const STREAM_CLOSED: &str = "the stream no longer takes messages";
const SERIALIZE_FAILURE: &str = "Request message serialization failure: ";

/// A message sent by hand into an open stream, and where the run says whether it went.
pub struct StreamMessage {
    /// One message, or an array of them, written as the message editor holds it: variables
    /// resolve against the run's store, as the authored message's did.
    pub text: String,
    /// Answered once the message is checked and queued, or refused; the stream goes on either way.
    pub done: std::sync::mpsc::Sender<Result<(), PremanError>>,
}

/// Where a run hands a client or bidi stream it keeps open after the authored messages
/// (decision 13). Only the window's Send passes one: everywhere else a stream half-closes.
pub trait StreamPort: Send + Sync {
    /// The stream is open. `inbox` takes messages until the stream ends; dropping every sender of
    /// it half-closes the stream, which is End streaming.
    fn opened(&self, inbox: mpsc::UnboundedSender<StreamMessage>);
}

/// What a stream needs that the unary path also resolved.
pub(crate) struct StreamCall<'a> {
    pub(crate) target: &'a GrpcTarget,
    pub(crate) method: &'a ResolvedMethod,
    pub(crate) metadata: &'a [KeyValue],
    pub(crate) message: &'a Value,
}

/// Where a stream's scripts run: the request's store, its read-only request and its sink.
pub(crate) struct StreamScripts<'s, 'a> {
    pub(crate) sink: &'s ScriptSink<'a>,
    pub(crate) store: &'s mut VariableStore,
    pub(crate) live: &'s mut LiveRequest,
}

/// How a stream ended, for the shared tail of the gRPC run.
pub(crate) struct Streamed {
    pub(crate) invoke: InvokeResult,
    pub(crate) stream: GrpcStreamOutcome,
}

/// A client- or bidi-streaming method sends an array element by element; any other method
/// sends the message as it is, so an array fails as it always did (decision 2).
pub(crate) fn outgoing(method: &ResolvedMethod, message: &Value) -> Vec<Value> {
    match message {
        Value::Array(items) if method.definition.request_stream => items.clone(),
        other => vec![other.clone()],
    }
}

/// The warnings a stream's outcome carries beyond the call's own.
pub(crate) fn stream_warnings(stream: &GrpcStreamOutcome) -> Vec<String> {
    let mut warnings = Vec::new();
    if stream.left_out > 0 {
        warnings.push(format!(
            "{} {LEFT_OUT_WARNING}; scripts and the report see the newest {}",
            stream.left_out,
            stream.kept.len()
        ));
    }
    if stream.cancelled {
        warnings.push(format!(
            "{CANCELLED_WARNING} {} {}",
            stream.received,
            if stream.received == 1 {
                "message"
            } else {
                "messages"
            }
        ));
    }
    warnings
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(NO_TIME, |since| since.as_secs_f64() * 1000.0)
}

fn compact(value: &Value) -> String {
    preman_protobuf::json::stringify(value, 0)
}

fn header_values(
    map: &IndexMap<String, String>,
) -> IndexMap<String, preman_scripts::send::HeaderValue> {
    map.iter()
        .map(|(key, value)| {
            (
                key.clone(),
                preman_scripts::send::HeaderValue::One(value.clone()),
            )
        })
        .collect()
}

fn whole_ms(duration_ms: f64) -> u64 {
    duration_ms.max(0.0).round() as u64
}

/// What the call reports, in the order it happened, to the loop that runs the scripts.
enum Happened {
    Headers(IndexMap<String, String>),
    Sent(Value),
    /// The call waits on `resume` before it reads again (decision 7).
    Received(Value, oneshot::Sender<()>),
}

/// The call's side of the stream: it runs inside the runtime, where no script may.
struct Relay {
    happened: mpsc::UnboundedSender<Happened>,
}

impl GrpcStreamSink for Relay {
    fn headers(&mut self, metadata: &IndexMap<String, String>) {
        // A closed receiver means the run already gave up on the call; nothing to tell.
        let _ = self.happened.send(Happened::Headers(metadata.clone()));
    }

    fn sent(&mut self, _seq: u64, message: &Value) {
        let _ = self.happened.send(Happened::Sent(message.clone()));
    }

    fn received(&mut self, _seq: u64, message: Value) -> BoxFuture<'_, ()> {
        let (resume, resumed) = oneshot::channel();
        let _ = self.happened.send(Happened::Received(message, resume));
        Box::pin(async move {
            let _ = resumed.await;
        })
    }
}

/// The run's side of the stream: frames out, scripts run, messages kept.
struct Receiver<'e> {
    events: Option<&'e Emitter>,
    started: Instant,
    headers: Option<IndexMap<String, String>>,
    frames: u64,
    frame_bytes: u64,
    kept: VecDeque<(Value, usize)>,
    kept_bytes: usize,
    left_out: u64,
}

impl Receiver<'_> {
    fn frame(&mut self, event: &str, data: String) {
        self.frames += 1;
        self.frame_bytes += data.len() as u64;
        if let Some(events) = self.events {
            let frame = SseFrame {
                seq: self.frames,
                at: now_ms(),
                event: event.to_owned(),
                data,
                id: NO_FRAME_ID.to_owned(),
            };
            events.frames(vec![frame], self.frame_bytes);
        }
    }

    fn keep(&mut self, message: Value, bytes: usize) {
        self.kept.push_back((message, bytes));
        self.kept_bytes += bytes;
        // The newest message stays even alone over the byte cap: a body of nothing says less.
        while self.kept.len() > 1
            && (self.kept.len() > STREAM_BODY_MESSAGES || self.kept_bytes > STREAM_BODY_BYTES)
        {
            if let Some((_, bytes)) = self.kept.pop_front() {
                self.kept_bytes -= bytes;
                self.left_out += 1;
            }
        }
    }

    fn handle(
        &mut self,
        machine: &mut Machine,
        scripts: &mut StreamScripts<'_, '_>,
        happened: Happened,
    ) -> Result<(), PremanError> {
        match happened {
            Happened::Headers(metadata) => {
                if let Some(events) = self.events {
                    events.head(
                        Status::Name(OPEN_STATUS.to_owned()),
                        flatten_metadata(&metadata),
                        timings(HEADERS_TIMING, self.elapsed_ms()),
                        true,
                    );
                }
                self.headers = Some(metadata);
            }
            Happened::Sent(message) => {
                self.frame(SENT_EVENT, compact(&message));
            }
            Happened::Received(message, resume) => {
                let data = compact(&message);
                let bytes = data.len();
                self.frame(RECEIVED_EVENT, data);
                let response = ScriptResponse::Grpc {
                    code: OPEN_CODE,
                    code_name: OPEN_STATUS.to_owned(),
                    message: String::new(),
                    duration_ms: whole_ms(self.elapsed_ms()),
                    response: Some(message.clone()),
                    messages: None,
                    metadata: header_values(self.headers.as_ref().unwrap_or(&IndexMap::new())),
                    trailers: IndexMap::new(),
                };
                self.keep(message, bytes);
                let ran = scripts.sink.run(
                    machine,
                    scripts.store,
                    scripts.live,
                    &MESSAGE_SCRIPT_TYPES,
                    Some(&response),
                    ThrowPolicy::Record,
                );
                // The call reads on only now, whatever the script did.
                let _ = resume.send(());
                ran?;
            }
        }
        Ok(())
    }

    fn elapsed_ms(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.0
    }
}

enum Step {
    Happened(Happened),
    /// A message sent by hand, or `None` once the port let go of the inbox.
    Typed(Option<StreamMessage>),
    Ended(Box<Result<preman_grpc::client::StreamResult, String>>),
}

/// The stream's side of an open inbox: the next message, or never once it closed.
async fn next_typed(
    inbox: &mut Option<mpsc::UnboundedReceiver<StreamMessage>>,
) -> Option<StreamMessage> {
    match inbox {
        Some(inbox) => inbox.recv().await,
        None => std::future::pending().await,
    }
}

/// Checks a message sent by hand as Send checks the authored one, then queues each of its
/// messages; a refused message leaves the stream as it was.
fn queue_typed(
    text: &str,
    store: &mut VariableStore,
    method: &ResolvedMethod,
    more: &mpsc::Sender<Value>,
) -> Result<(), PremanError> {
    let raw = interpolate_strict(text, store, TYPED_LABEL, &mut Vec::new(), &mut SharedFaker)?;
    let messages = outgoing(method, &parse_message_body(&raw, TYPED_BODY_LABEL)?);
    for message in &messages {
        method
            .definition
            .serialize(message)
            .map_err(|cause| PremanError::new(format!("{SERIALIZE_FAILURE}{cause}")))?;
    }
    if more.capacity() < messages.len() {
        return Err(PremanError::new(BACKLOG_FULL));
    }
    for message in messages {
        more.try_send(message)
            .map_err(|_| PremanError::new(BACKLOG_FULL))?;
    }
    Ok(())
}

/// Runs the call to its end. Scripts never run inside `block_on`: a `pm.sendRequest` blocks on
/// the same runtime, so the loop leaves the runtime for each message and enters it again.
pub(crate) fn run_grpc_stream(
    machine: &mut Machine,
    options: &RunOptions<'_>,
    call: &StreamCall<'_>,
    mut scripts: StreamScripts<'_, '_>,
    events: &RequestEvents,
) -> Result<Streamed, PremanError> {
    let engine = machine.grpc.clone();
    let (happened, mut happenings) = mpsc::unbounded_channel();
    let mut relay = Relay { happened };
    let mut receiver = Receiver {
        events: events.as_ref(),
        started: Instant::now(),
        headers: None,
        frames: 0,
        frame_bytes: 0,
        kept: VecDeque::new(),
        kept_bytes: 0,
        left_out: 0,
    };
    let deadline: StreamDeadline = options.stream_deadline;
    let first = outgoing(call.method, call.message);
    let port = options
        .streams
        .as_ref()
        .filter(|_| call.method.definition.request_stream);
    let (mut more, mut inbox, sending) = match port {
        Some(port) => {
            let (more, waiting) = mpsc::channel(OPEN_STREAM_BACKLOG);
            let (inbox, typed) = mpsc::unbounded_channel();
            port.opened(inbox);
            (
                Some(more),
                Some(typed),
                Outgoing::Open {
                    first,
                    more: waiting,
                },
            )
        }
        None => (None, None, Outgoing::Fixed(first)),
    };
    let ended = {
        let mut stream = Box::pin(engine.invoke_stream(
            StreamOptions {
                call: InvokeOptions {
                    authority: &call.target.authority,
                    tls: call.target.tls,
                    method: &call.method.definition,
                    message: call.message,
                    metadata: call.metadata,
                    timeout_ms: options.timeout_ms,
                    tls_certs: &options.tls_certs,
                    signal: options.signal.as_ref(),
                },
                outgoing: sending,
                deadline,
            },
            &mut relay,
        ));
        loop {
            let step = machine.runtime.block_on(async {
                tokio::select! {
                    biased;
                    Some(happened) = happenings.recv() => Step::Happened(happened),
                    typed = next_typed(&mut inbox) => Step::Typed(typed),
                    ended = &mut stream => Step::Ended(Box::new(ended)),
                }
            });
            match step {
                Step::Happened(happened) => receiver.handle(machine, &mut scripts, happened)?,
                Step::Typed(Some(typed)) => {
                    let queued = match &more {
                        Some(more) => queue_typed(&typed.text, scripts.store, call.method, more),
                        None => Err(PremanError::new(STREAM_CLOSED)),
                    };
                    // The caller may have stopped waiting; the stream does not care.
                    let _ = typed.done.send(queued);
                }
                // End streaming: what is queued still goes, then the request half-closes.
                Step::Typed(None) => {
                    inbox = None;
                    more = None;
                }
                Step::Ended(ended) => break *ended,
            }
        }
    };
    // What the call reported before it ended, a message a cancel cut off included.
    while let Ok(happened) = happenings.try_recv() {
        receiver.handle(machine, &mut scripts, happened)?;
    }
    let result = ended.map_err(PremanError::new)?;
    let invoke = result.status;
    let cancelled = !invoke.ok
        && invoke.code_name == CANCELLED_NAME
        && options
            .signal
            .as_ref()
            .is_some_and(preman_http::transport::AbortSignal::aborted);
    let kept: Vec<Value> = receiver.kept.into_iter().map(|(value, _)| value).collect();

    if let Some(events) = events {
        let opened = receiver.headers.is_some();
        // The open head said OK; a stream that ended otherwise, or never opened, says so here.
        if !invoke.ok || !opened {
            events.head(
                Status::Name(invoke.code_name.clone()),
                flatten_metadata(&invoke.metadata),
                timings(DURATION_TIMING, invoke.duration_ms),
                true,
            );
        }
        let finished = invoke.ok || cancelled;
        let cut_short = (!finished).then(|| invoke.message.clone());
        events.stream_end(receiver.frames, invoke.duration_ms, cut_short);
        if finished {
            events.body(|| {
                let json =
                    preman_protobuf::json::stringify(&Value::Array(kept.clone()), BODY_INDENT);
                (json.into_bytes(), Some(BODY_CONTENT_TYPE.to_owned()))
            });
        } else {
            events.failure(
                FailureStage::Transport,
                &invoke.message,
                &invoke.warnings,
                flatten_metadata(&invoke.trailers),
            );
        }
    }

    Ok(Streamed {
        stream: GrpcStreamOutcome {
            sent: result.sent,
            received: result.received,
            kept,
            left_out: receiver.left_out,
            cancelled,
        },
        invoke,
    })
}
