//! `requestEvents`: the run events of one request, with `runId` and `nodeId` already stamped, so
//! no emission site has to know either id and the whole feature costs one `None` check when
//! nobody is listening.

use std::cell::RefCell;
use std::sync::{Arc, Mutex, PoisonError};

use crate::wire::{
    FailureLocation, FailureStage, HeaderPairs, KafkaMessageRow, KafkaPartitionCount,
    ResponseFailure, ResponseHead, RunEvent, SentRequest, SseFrame, Status, Timings,
};
use preman_errors::{Exit, PremanError};
use preman_kafka::consume::KeptRead;
use preman_scripts::TestResult;
use preman_scripts::sandbox::{ConsoleLine, ScriptObserver, SideRequestRecord};
use preman_workspace::collections::RequestEntry;
use preman_workspace::paths::node_id_for;

use crate::bodies::BodyStore;
use crate::events::{self, RunEventSink};
use crate::outcome::GrpcCallHeading;

/// The parser hands over every frame it dispatches; only a coalescer downstream ever drops one.
const NOTHING_DROPPED: u64 = 0;

/// Where one request's events go.
#[derive(Clone)]
pub(crate) struct Emitter {
    sink: Arc<dyn RunEventSink>,
    run_id: String,
    node_id: String,
    bodies: Option<Arc<Mutex<BodyStore>>>,
}

/// `RequestEvents`; `None` is `NO_REQUEST_EVENTS`.
pub(crate) type RequestEvents = Option<Emitter>;

pub(crate) fn request_events(
    sink: Option<&Arc<dyn RunEventSink>>,
    bodies: Option<&Arc<Mutex<BodyStore>>>,
    root: &str,
    entry: &RequestEntry,
) -> RequestEvents {
    let sink = sink?;
    Some(Emitter {
        sink: Arc::clone(sink),
        run_id: sink.run_id().to_owned(),
        node_id: node_id_for(root, &entry.file_path),
        bodies: bodies.cloned(),
    })
}

/// An exit code as the events carry it.
pub(crate) fn wire_exit(exit: Exit) -> u8 {
    u8::try_from(exit.code()).unwrap_or(u8::MAX)
}

pub(crate) fn timings(name: &str, value: f64) -> Timings {
    Timings(vec![(name.to_owned(), value)])
}

impl Emitter {
    fn emit(&self, event: RunEvent) {
        self.sink.emit(event);
    }

    fn ids(&self) -> (String, String) {
        (self.run_id.clone(), self.node_id.clone())
    }

    pub(crate) fn streams_http(&self) -> bool {
        self.sink.streams_http()
    }

    pub(crate) fn start(&self, name: &str, iteration: u32) {
        let (run_id, node_id) = self.ids();
        self.emit(RunEvent::RequestStart {
            run_id,
            node_id,
            name: name.to_owned(),
            iteration: u64::from(iteration),
        });
    }

    pub(crate) fn sent(&self, target: String, sent: SentRequest) {
        let (run_id, node_id) = self.ids();
        self.emit(RunEvent::RequestSent {
            run_id,
            node_id,
            target,
            sent,
        });
    }

    pub(crate) fn grpc_stream_opening(&self, call: &GrpcCallHeading) {
        self.sink.grpc_stream_opening(&self.node_id, call);
    }

    pub(crate) fn head(
        &self,
        status: Status,
        headers: HeaderPairs,
        timings: Timings,
        streaming: bool,
    ) {
        let (run_id, node_id) = self.ids();
        self.emit(RunEvent::ResponseHead {
            run_id,
            node_id,
            head: ResponseHead {
                status,
                headers,
                timings,
            },
            streaming,
        });
    }

    /// One chunk's worth of parsed frames, with the raw bytes read so far.
    pub(crate) fn frames(&self, frames: Vec<SseFrame>, byte_length: u64) {
        let (run_id, node_id) = self.ids();
        self.emit(RunEvent::ResponseFrames {
            run_id,
            node_id,
            frames,
            dropped: NOTHING_DROPPED,
            byte_length,
        });
    }

    /// Records a Kafka read kept since the last batch.
    pub(crate) fn kafka_messages(
        &self,
        messages: Vec<KafkaMessageRow>,
        skipped: u64,
        scanned: u64,
        matched: u64,
        partitions: Vec<KafkaPartitionCount>,
    ) {
        let (run_id, node_id) = self.ids();
        self.emit(RunEvent::KafkaMessages {
            run_id,
            node_id,
            messages,
            skipped,
            scanned,
            matched,
            partitions,
        });
    }

    /// The read opened; what it keeps goes into the body store, so the window can page through
    /// it and read whole records back while the read runs and after.
    pub(crate) fn kafka_read_start(&self, kept: &KeptRead, partitions: Vec<KafkaPartitionCount>) {
        let handle = self.bodies.as_ref().map(|bodies| {
            bodies
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .publish_read(kept.clone())
        });
        let (run_id, node_id) = self.ids();
        self.emit(RunEvent::KafkaReadStart {
            run_id,
            node_id,
            handle,
            partitions,
        });
    }

    pub(crate) fn kafka_read_end(&self, reason: &str, scanned: u64, matched: u64) {
        let (run_id, node_id) = self.ids();
        self.emit(RunEvent::KafkaReadEnd {
            run_id,
            node_id,
            reason: reason.to_owned(),
            scanned,
            matched,
        });
    }

    /// The stream closed. Carries the duration the early `head` could not.
    pub(crate) fn stream_end(&self, total: u64, duration_ms: f64, cut_short: Option<String>) {
        let (run_id, node_id) = self.ids();
        self.emit(RunEvent::StreamEnd {
            run_id,
            node_id,
            total,
            duration_ms,
            cut_short,
        });
    }

    /// Lazy on purpose: encoding a 50MB response for a run nobody shows is the cost this seam
    /// exists to avoid, and without a store there is nowhere to hand it.
    pub(crate) fn body(&self, produce: impl FnOnce() -> (Vec<u8>, Option<String>)) {
        let Some(bodies) = &self.bodies else {
            return;
        };
        let (bytes, content_type) = produce();
        let body = match bodies.lock() {
            Ok(mut store) => store.publish(bytes, content_type),
            Err(poisoned) => poisoned.into_inner().publish(bytes, content_type),
        };
        let (run_id, node_id) = self.ids();
        self.emit(RunEvent::ResponseBody {
            run_id,
            node_id,
            body,
        });
    }

    pub(crate) fn failure(
        &self,
        stage: FailureStage,
        message: &str,
        details: &[String],
        trailers: HeaderPairs,
    ) {
        let (run_id, node_id) = self.ids();
        self.emit(RunEvent::ResponseFailure {
            run_id,
            node_id,
            failure: ResponseFailure {
                stage,
                message: message.to_owned(),
                details: details.to_vec(),
                trailers,
                location: None,
                suggestion: None,
            },
        });
    }

    /// A failure built by the protocol, for one that points somewhere `failure` cannot say.
    pub(crate) fn failure_with(&self, failure: ResponseFailure) {
        let (run_id, node_id) = self.ids();
        self.emit(RunEvent::ResponseFailure {
            run_id,
            node_id,
            failure,
        });
    }

    /// A failure preman raised before anything was sent, with the place it points at.
    pub(crate) fn build_failure(&self, error: &PremanError) {
        let (run_id, node_id) = self.ids();
        self.emit(RunEvent::ResponseFailure {
            run_id,
            node_id,
            failure: ResponseFailure {
                stage: FailureStage::Build,
                message: error.message.clone(),
                details: error.details.clone(),
                trailers: HeaderPairs::new(),
                location: error.location().map(|at| FailureLocation {
                    file: at.file.clone(),
                    line: at.line,
                    column: at.column,
                    excerpt: None,
                }),
                suggestion: error.suggestion().map(str::to_owned),
            },
        });
    }

    pub(crate) fn end(&self, exit_code: Exit, return_code: Option<&str>) {
        let (run_id, node_id) = self.ids();
        self.emit(RunEvent::RequestEnd {
            run_id,
            node_id,
            exit_code: wire_exit(exit_code),
            return_code: return_code.map(str::to_owned),
        });
    }
}

/// `scriptSink`'s `collect`: what the scripts produced, gathered as they produce it rather than
/// from what `run` returns, because a script that throws returns nothing and the lines and
/// assertions it managed first are what explain the failure. Each is passed on to the window
/// as it arrives.
#[derive(Default)]
pub(crate) struct Collector {
    pub(crate) console_lines: RefCell<Vec<ConsoleLine>>,
    pub(crate) tests: RefCell<Vec<TestResult>>,
    pub(crate) side_requests: RefCell<Vec<SideRequestRecord>>,
    events: Option<Emitter>,
}

impl Collector {
    pub(crate) fn new(events: RequestEvents) -> Self {
        Self {
            events,
            ..Self::default()
        }
    }
}

impl ScriptObserver for Collector {
    fn on_log(&self, line: &ConsoleLine) {
        self.console_lines.borrow_mut().push(line.clone());
        if let Some(events) = &self.events {
            let (run_id, node_id) = events.ids();
            events.emit(RunEvent::Console {
                run_id,
                node_id,
                line: events::console_line(line),
            });
        }
    }

    fn on_test(&self, result: &TestResult) {
        self.tests.borrow_mut().push(result.clone());
        if let Some(events) = &self.events {
            let (run_id, node_id) = events.ids();
            events.emit(RunEvent::Test {
                run_id,
                node_id,
                result: events::test_result(result),
            });
        }
    }

    fn on_side_request(&self, record: &SideRequestRecord) {
        self.side_requests.borrow_mut().push(record.clone());
        if let Some(events) = &self.events {
            let (run_id, node_id) = events.ids();
            events.emit(RunEvent::SideRequest {
                run_id,
                node_id,
                summary: events::side_request(record),
            });
        }
    }
}
