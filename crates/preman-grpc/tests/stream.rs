//! `invoke_stream` against a real HTTP/2 peer: the fake server's `test.echo.StreamService`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use indexmap::IndexMap;
use preman_grpc::client::status::{CANCELLED, DEADLINE_EXCEEDED, INTERNAL};
use preman_grpc::client::{
    BoxFuture, FreshChannels, GrpcStreamSink, InvokeOptions, Outgoing, StreamDeadline,
    StreamOptions, StreamResult, invoke_stream,
};
use preman_grpc_fake::{FakeGrpc, FakeOptions};
use preman_http::headers::KeyValue;
use preman_http::transport::AbortSignal;
use preman_protobuf::Method;
use preman_tls::certs::TlsCertOptions;
use serde_json::{Value, json};
use tokio::sync::mpsc;

const SERVICE: &str = "test.echo.StreamService";
const TIMEOUT_MS: u64 = 5_000;
const SHORT_TIMEOUT_MS: u64 = 150;
const SLOW_GAP_MS: &str = "100";
const GRPC_TIMEOUT: &str = "grpc-timeout";
const HANDLED_BY: (&str, &str) = ("x-handled-by", "test-server");
/// Large enough that a few dozen messages fill HTTP/2's default stream window.
const BIG_TEXT_LEN: usize = 64 * 1024;
const MANY: u64 = 1_000;
const SINK_STALL: Duration = Duration::from_millis(300);

fn proto_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/ws/src/main/proto")
}

fn method(name: &str) -> Method {
    let root = proto_root();
    let file = root.join("echo/streaming.proto");
    let schema = preman_protobuf::load_proto_file(
        &file.to_string_lossy(),
        &[root.to_string_lossy().into_owned()],
    )
    .expect("the streaming fixture loads");
    let service = schema.service(SERVICE).expect("the stream service");
    schema.method(&service, name).expect("the method")
}

fn fake() -> FakeGrpc {
    FakeGrpc::start(FakeOptions::default()).expect("the fake server starts")
}

fn metadata(entries: &[(&str, &str)]) -> Vec<KeyValue> {
    entries
        .iter()
        .map(|(key, value)| KeyValue {
            key: (*key).into(),
            value: (*value).into(),
            disabled: None,
        })
        .collect()
}

fn text(value: &str) -> Value {
    json!({ "text": value })
}

/// What a test can do when a message arrives.
type OnReceived = Box<dyn FnMut(u64) + Send>;

/// Every event in the order it happened.
#[derive(Default)]
struct Recorder {
    events: Vec<String>,
    received: Vec<Value>,
    headers: Option<IndexMap<String, String>>,
    stall_first: Option<Duration>,
    on_received: Option<OnReceived>,
}

impl GrpcStreamSink for Recorder {
    fn headers(&mut self, metadata: &IndexMap<String, String>) {
        self.events.push("headers".to_owned());
        self.headers = Some(metadata.clone());
    }

    fn sent(&mut self, seq: u64, message: &Value) {
        self.events.push(format!("sent {seq} {}", message["text"]));
    }

    fn received(&mut self, seq: u64, message: Value) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.events
                .push(format!("received {seq} {}", message["text"]));
            self.received.push(message["text"].clone());
            if seq == 1
                && let Some(stall) = self.stall_first
            {
                tokio::time::sleep(stall).await;
            }
            if let Some(on_received) = &mut self.on_received {
                on_received(seq);
            }
        })
    }
}

struct Call<'a> {
    fake: &'a FakeGrpc,
    method: &'a Method,
    metadata: &'a [KeyValue],
    outgoing: Outgoing,
    deadline: StreamDeadline,
    timeout_ms: u64,
    signal: Option<&'a AbortSignal>,
}

impl<'a> Call<'a> {
    fn new(fake: &'a FakeGrpc, method: &'a Method, outgoing: Outgoing) -> Self {
        Self {
            fake,
            method,
            metadata: &[],
            outgoing,
            deadline: StreamDeadline::WholeCall,
            timeout_ms: TIMEOUT_MS,
            signal: None,
        }
    }

    async fn run(self, sink: &mut Recorder) -> StreamResult {
        let certs = TlsCertOptions::default();
        let options = StreamOptions {
            call: InvokeOptions {
                authority: &self.fake.authority,
                tls: false,
                method: self.method,
                message: &Value::Null,
                metadata: self.metadata,
                timeout_ms: self.timeout_ms,
                tls_certs: &certs,
                signal: self.signal,
            },
            outgoing: self.outgoing,
            deadline: self.deadline,
        };
        invoke_stream(options, sink, &FreshChannels)
            .await
            .expect("the metadata is legal")
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn given_a_server_stream_when_invoked_then_each_message_reaches_the_sink_in_order() {
    let fake = fake();
    let download = method("Download");
    let mut sink = Recorder::default();

    let result = Call::new(&fake, &download, Outgoing::Fixed(vec![text("hi")]))
        .run(&mut sink)
        .await;

    assert!(result.status.ok, "{:?}", result.status);
    assert_eq!(result.status.response, None);
    assert_eq!((result.sent, result.received), (1, 3));
    // The request may still be going out when the response headers arrive.
    let answer: Vec<&str> = sink
        .events
        .iter()
        .map(String::as_str)
        .filter(|event| !event.starts_with("sent "))
        .collect();
    assert_eq!(
        answer,
        [
            "headers",
            "received 1 \"hi\"",
            "received 2 \"hi\"",
            "received 3 \"hi\"",
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn given_a_client_stream_when_three_messages_are_sent_then_the_server_answers_once() {
    let fake = fake();
    let upload = method("Upload");
    let mut sink = Recorder::default();
    let messages = vec![text("one"), text("two"), text("three")];

    let result = Call::new(&fake, &upload, Outgoing::Fixed(messages))
        .run(&mut sink)
        .await;

    assert!(result.status.ok, "{:?}", result.status);
    assert_eq!((result.sent, result.received), (3, 1));
    assert_eq!(sink.received, [json!("one two three")]);
}

#[tokio::test(flavor = "multi_thread")]
async fn given_a_bidi_stream_when_messages_are_sent_then_each_echo_arrives_before_the_next_is_sent()
{
    let fake = fake();
    let chat = method("Chat");
    let (more, receiver) = mpsc::channel(1);
    let mut more = Some(more);
    let mut next = ["two", "three"].into_iter();
    let mut sink = Recorder {
        // Each echo sends the next message; the last one half-closes.
        on_received: Some(Box::new(move |_| match next.next() {
            Some(message) => {
                if let Some(more) = &more {
                    let _ = more.try_send(text(message));
                }
            }
            None => more = None,
        })),
        ..Recorder::default()
    };
    let outgoing = Outgoing::Open {
        first: vec![text("one")],
        more: receiver,
    };

    let result = Call::new(&fake, &chat, outgoing).run(&mut sink).await;

    assert!(result.status.ok, "{:?}", result.status);
    assert_eq!((result.sent, result.received), (3, 3));
    let exchange: Vec<&str> = sink
        .events
        .iter()
        .map(String::as_str)
        .filter(|event| *event != "headers")
        .collect();
    assert_eq!(
        exchange,
        [
            "sent 1 \"one\"",
            "received 1 \"one\"",
            "sent 2 \"two\"",
            "received 2 \"two\"",
            "sent 3 \"three\"",
            "received 3 \"three\"",
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn given_until_headers_when_the_stream_outlives_the_timeout_then_it_is_not_cut() {
    let fake = fake();
    let download = method("Download");
    let knobs = metadata(&[("x-delay-ms", SLOW_GAP_MS)]);
    let mut sink = Recorder::default();
    let mut call = Call::new(&fake, &download, Outgoing::Fixed(vec![text("slow")]));
    call.metadata = &knobs;
    call.deadline = StreamDeadline::UntilHeaders;
    call.timeout_ms = SHORT_TIMEOUT_MS;

    let result = call.run(&mut sink).await;

    assert!(result.status.ok, "{:?}", result.status);
    assert_eq!(result.received, 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn given_whole_call_when_the_stream_outlives_the_timeout_then_deadline_exceeded() {
    let fake = fake();
    let download = method("Download");
    let knobs = metadata(&[("x-delay-ms", SLOW_GAP_MS)]);
    let mut sink = Recorder::default();
    let mut call = Call::new(&fake, &download, Outgoing::Fixed(vec![text("slow")]));
    call.metadata = &knobs;
    call.timeout_ms = SHORT_TIMEOUT_MS;

    let result = call.run(&mut sink).await;

    assert_eq!(result.status.code, DEADLINE_EXCEEDED, "{:?}", result.status);
    assert!(result.received < 3, "{result:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn given_until_headers_when_invoked_then_no_grpc_timeout_header_is_sent() {
    let fake = fake();
    let download = method("Download");
    for deadline in [StreamDeadline::UntilHeaders, StreamDeadline::WholeCall] {
        let mut call = Call::new(&fake, &download, Outgoing::Fixed(vec![text("hi")]));
        call.deadline = deadline;
        call.run(&mut Recorder::default()).await;
    }

    let sent_timeout: Vec<bool> = fake
        .calls()
        .iter()
        .map(|call| call.headers.iter().any(|(name, _)| name == GRPC_TIMEOUT))
        .collect();
    assert_eq!(sent_timeout, [false, true]);
}

#[tokio::test(flavor = "multi_thread")]
async fn given_an_open_stream_when_cancelled_then_cancelled_after_the_messages_already_read() {
    let fake = fake();
    let download = method("Download");
    let knobs = metadata(&[("x-count", "2"), ("x-never-end", "1")]);
    let signal = AbortSignal::new();
    let aborter = signal.clone();
    let mut sink = Recorder {
        on_received: Some(Box::new(move |seq| {
            if seq == 2 {
                aborter.abort();
            }
        })),
        ..Recorder::default()
    };
    let mut call = Call::new(&fake, &download, Outgoing::Fixed(vec![text("hi")]));
    call.metadata = &knobs;
    call.deadline = StreamDeadline::UntilHeaders;
    call.signal = Some(&signal);

    let result = call.run(&mut sink).await;

    assert_eq!(result.status.code, CANCELLED, "{:?}", result.status);
    assert_eq!(result.status.message, "Cancelled on client");
    assert_eq!(result.received, 2);
    assert_eq!(sink.received.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn given_a_failure_after_two_messages_then_the_two_are_kept_and_the_status_is_internal() {
    let fake = fake();
    let download = method("Download");
    let knobs = metadata(&[("x-count", "5"), ("x-fail-after", "2")]);
    let mut sink = Recorder::default();
    let mut call = Call::new(&fake, &download, Outgoing::Fixed(vec![text("hi")]));
    call.metadata = &knobs;

    let result = call.run(&mut sink).await;

    assert_eq!(result.status.code, INTERNAL, "{:?}", result.status);
    assert_eq!(result.status.message, "failed after 2 messages");
    assert_eq!(
        result.status.trailers.get(HANDLED_BY.0).map(String::as_str),
        Some(HANDLED_BY.1)
    );
    assert_eq!(result.received, 2);
    assert_eq!(sink.received, [json!("hi"), json!("hi")]);
}

#[tokio::test(flavor = "multi_thread")]
async fn given_an_ok_stream_with_trailers_then_the_trailers_are_kept() {
    let fake = fake();
    let download = method("Download");
    let knobs = metadata(&[("x-count", "1")]);
    let mut sink = Recorder::default();
    let mut call = Call::new(&fake, &download, Outgoing::Fixed(vec![text("hi")]));
    call.metadata = &knobs;

    let result = call.run(&mut sink).await;

    assert!(result.status.ok, "{:?}", result.status);
    assert_eq!(
        result.status.trailers,
        IndexMap::from([
            (HANDLED_BY.0.to_owned(), HANDLED_BY.1.to_owned()),
            ("x-messages".to_owned(), "1".to_owned()),
        ])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn given_an_open_outgoing_when_the_receiver_closes_then_the_request_half_closes() {
    let fake = fake();
    let upload = method("Upload");
    let (more, receiver) = mpsc::channel(1);
    let typed = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        more.send(text("typed")).await.expect("the call is reading");
    });
    let outgoing = Outgoing::Open {
        first: vec![text("authored")],
        more: receiver,
    };
    let mut sink = Recorder::default();

    let result = Call::new(&fake, &upload, outgoing).run(&mut sink).await;
    typed.await.expect("the typing task");

    assert!(result.status.ok, "{:?}", result.status);
    assert_eq!(result.sent, 2);
    assert_eq!(sink.received, [json!("authored typed")]);
}

#[tokio::test(flavor = "multi_thread")]
async fn given_a_slow_sink_when_the_server_sends_fast_then_memory_stays_under_the_window() {
    let fake = Arc::new(fake());
    let download = method("Download");
    let count = MANY.to_string();
    let knobs = metadata(&[("x-count", &count)]);
    let signal = AbortSignal::new();
    let aborter = signal.clone();
    let watched = Arc::clone(&fake);
    let streamed_while_stalled = Arc::new(std::sync::Mutex::new(None));
    let seen = Arc::clone(&streamed_while_stalled);
    let mut sink = Recorder {
        stall_first: Some(SINK_STALL),
        // Read once the first message has held the read for a while, then stop.
        on_received: Some(Box::new(move |_| {
            if let Ok(mut seen) = seen.lock() {
                seen.get_or_insert(watched.streamed());
            }
            aborter.abort();
        })),
        ..Recorder::default()
    };
    let big = "x".repeat(BIG_TEXT_LEN);
    let mut call = Call::new(&fake, &download, Outgoing::Fixed(vec![text(&big)]));
    call.metadata = &knobs;
    call.signal = Some(&signal);

    let result = call.run(&mut sink).await;

    assert_eq!(result.status.code, CANCELLED, "{:?}", result.status);
    let streamed = streamed_while_stalled
        .lock()
        .ok()
        .and_then(|seen| *seen)
        .expect("the first message arrived");
    assert!(
        streamed > 0 && streamed < MANY / 10,
        "the server streamed {streamed} of {MANY} messages while the sink held the read"
    );
}
