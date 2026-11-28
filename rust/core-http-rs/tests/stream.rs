//! `test/stream.test.ts` and `test/cancel.test.ts`, ported (ADR-028): reading a response that
//! has not finished arriving, and stopping one that never will, through `invoke_http` against a
//! raw in-process server that speaks HTTP/1.1 the way Node's `http.createServer` does.
//!
//! Not ported, because they go through `runSelection` and the run-event contract, which have no
//! Rust counterpart yet:
//! - stream.test.ts "running a request that streams":
//!   `givenAStream_whenItRuns_thenTheHeadArrivesFirstAndTheDurationArrivesLast` and
//!   `givenAStream_whenItRuns_thenTheBodyIsStillTheWholeRawStream` (runner, `RunEventSink`,
//!   `BodyStore`).
//! - cancel.test.ts "a cancelled group run":
//!   `givenSignalAbortedBeforeTheRun_whenRunningAGroup_thenItStopsWithoutEnteringARequest`
//!   (runner group bail).
//!
//! Each test starts a server of its own rather than sharing one, so the "how many readers have
//! attached" counts the TypeScript keeps relative to a `before` start at zero here.

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use core_http_rs::port::invoke::{
    AbortSignal, HttpInvokeOptions, HttpInvokeResult, HttpStreamOpen, HttpStreamSink,
    NO_RESPONSE_STATUS, invoke_http,
};
use core_http_rs::port::sse::SseFrame;
use core_http_rs::port::transport::CANCELLED_MESSAGE;
use core_tls_rustls_rs::certs::{TlsCertOptions, empty_tls_certs};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

const GENEROUS_TIMEOUT_MS: u64 = 30_000;
/// Short enough that a stream outliving it is unambiguous.
const STREAM_BRIEF_TIMEOUT_MS: u64 = 250;
/// Comfortably past [`STREAM_BRIEF_TIMEOUT_MS`], so the old deadline would certainly have fired.
const PAST_THE_DEADLINE_MS: u64 = 600;
/// Short enough to prove the timeout still fires on its own, with no signal involved.
const CANCEL_BRIEF_TIMEOUT_MS: u64 = 300;
/// Time to let the request reach the server before pulling the plug.
const SETTLE_MS: u64 = 100;
/// The abort has to beat the timeout by a margin no scheduler hiccup can close.
const ABORT_CEILING_MS: f64 = 10_000.0;
const POLL_MS: u64 = 10;
const POLL_LIMIT_MS: u64 = 5_000;
const NO_FRAMES: usize = 0;
/// What a failed exchange carries instead of the bytes it did manage to read.
const NO_BODY: &str = "";
const ONE_FRAME: usize = 1;
const TWO_FRAMES: usize = 2;
const ONE_OPEN: usize = 1;
const ONE_READER: usize = 1;
const NO_REQUESTS: usize = 0;
const ONE_REQUEST: usize = 1;
const REDIRECT_AND_HOP: usize = 2;
const ONE_HOP: usize = 1;
const FIRST: usize = 0;
const SECOND: usize = 1;
const OK: u16 = 200;
const STREAM_TYPE: &str = "text/event-stream; charset=utf-8";
const HANG_TYPE: &str = "text/plain";

enum Command {
    Emit(String),
    Finish,
    Kill,
}

#[derive(Default)]
struct ServerState {
    held: Vec<mpsc::UnboundedSender<Command>>,
    paths: Vec<String>,
    /// How many readers have ever attached.
    opened: usize,
}

/// A server whose held route answers with a head and then says nothing until the test tells it
/// to. `/redirect` bounces to the held route first, and `/gzip` answers with a complete but
/// compressed event stream.
struct TestServer {
    origin: String,
    state: Arc<Mutex<ServerState>>,
    accept: tokio::task::JoinHandle<()>,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

impl TestServer {
    /// `test/stream.test.ts`'s server: `/stream` holds an event stream open.
    async fn stream() -> Self {
        Self::start("/stream", STREAM_TYPE).await
    }

    /// `test/cancel.test.ts`'s server: `/hang` answers with headers and no body.
    async fn hanging() -> Self {
        Self::start("/hang", HANG_TYPE).await
    }

    async fn start(held_path: &'static str, content_type: &'static str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(Mutex::new(ServerState::default()));
        let shared = state.clone();
        let accept = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                tokio::spawn(handle(socket, shared.clone(), held_path, content_type));
            }
        });
        Self {
            origin: format!("http://127.0.0.1:{port}"),
            state,
            accept,
        }
    }

    fn url(&self, path: &str) -> url::Url {
        url::Url::parse(&format!("{}{path}", self.origin)).unwrap()
    }

    fn send(&self, command: impl Fn() -> Command) {
        for held in &self.state.lock().unwrap().held {
            let _ = held.send(command());
        }
    }

    /// Write one already-formed block to every open stream.
    fn emit(&self, block: &str) {
        self.send(|| Command::Emit(block.to_owned()));
    }

    /// Close every open stream the way a well-behaved server ends one.
    fn finish(&self) {
        self.send(|| Command::Finish);
        self.state.lock().unwrap().held.clear();
    }

    /// A peer that goes away mid-body rather than finishing.
    fn kill(&self) {
        self.send(|| Command::Kill);
        self.state.lock().unwrap().held.clear();
    }

    fn opened(&self) -> usize {
        self.state.lock().unwrap().opened
    }

    fn paths(&self) -> usize {
        self.state.lock().unwrap().paths.len()
    }

    async fn await_opened(&self, count: usize) {
        until(|| self.opened() >= count).await;
    }

    async fn await_requests(&self, count: usize) {
        until(|| self.paths() >= count).await;
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Every request here is a bodiless GET, so the head is the whole request.
async fn read_head(socket: &mut TcpStream) -> Option<String> {
    let mut seen = Vec::new();
    let mut chunk = [0u8; 4096];
    while find(&seen, b"\r\n\r\n").is_none() {
        match socket.read(&mut chunk).await {
            Ok(0) | Err(_) => return None,
            Ok(n) => seen.extend_from_slice(&chunk[..n]),
        }
    }
    let text = String::from_utf8_lossy(&seen).into_owned();
    text.split(' ').nth(1).map(str::to_owned)
}

/// Node keeps an answered connection alive; it goes when the client closes it.
async fn hold_until_closed(socket: &mut TcpStream) {
    let mut chunk = [0u8; 4096];
    while let Ok(n) = socket.read(&mut chunk).await {
        if n == 0 {
            break;
        }
    }
}

fn gzip(text: &str) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(text.as_bytes()).unwrap();
    encoder.finish().unwrap()
}

async fn handle(
    mut socket: TcpStream,
    state: Arc<Mutex<ServerState>>,
    held_path: &'static str,
    content_type: &'static str,
) {
    let Some(path) = read_head(&mut socket).await else {
        return;
    };
    state.lock().unwrap().paths.push(path.clone());
    if path.starts_with("/redirect") {
        let head = format!(
            "HTTP/1.1 302 Found\r\nlocation: {held_path}\r\nConnection: keep-alive\r\n\
             Keep-Alive: timeout=5\r\nContent-Length: 0\r\n\r\n"
        );
        let _ = socket.write_all(head.as_bytes()).await;
        hold_until_closed(&mut socket).await;
        return;
    }
    if path.starts_with("/gzip") {
        let body = gzip("data: compressed\n\n");
        let head = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-encoding: gzip\r\n\
             content-length: {}\r\nConnection: keep-alive\r\nKeep-Alive: timeout=5\r\n\r\n",
            body.len()
        );
        let _ = socket.write_all(head.as_bytes()).await;
        let _ = socket.write_all(&body).await;
        hold_until_closed(&mut socket).await;
        return;
    }
    let head = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: {content_type}\r\nConnection: keep-alive\r\n\
         Keep-Alive: timeout=5\r\nTransfer-Encoding: chunked\r\n\r\n"
    );
    if socket.write_all(head.as_bytes()).await.is_err() {
        return;
    }
    let (sender, mut commands) = mpsc::unbounded_channel();
    {
        let mut state = state.lock().unwrap();
        state.held.push(sender);
        state.opened += ONE_READER;
    }
    while let Some(command) = commands.recv().await {
        match command {
            Command::Emit(block) => {
                let chunk = format!("{:x}\r\n{block}\r\n", block.len());
                if socket.write_all(chunk.as_bytes()).await.is_err() {
                    return;
                }
            }
            Command::Finish => {
                let _ = socket.write_all(b"0\r\n\r\n").await;
                hold_until_closed(&mut socket).await;
                return;
            }
            Command::Kill => return,
        }
    }
}

async fn until(ready: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(POLL_LIMIT_MS);
    while !ready() {
        assert!(
            tokio::time::Instant::now() <= deadline,
            "the condition never became true"
        );
        tokio::time::sleep(Duration::from_millis(POLL_MS)).await;
    }
}

async fn sleep(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

#[derive(Default)]
struct Seen {
    opens: Vec<HttpStreamOpen>,
    frames: Vec<SseFrame>,
    bytes: u64,
}

/// A sink the test can read while the exchange still holds it.
#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Seen>>);

impl HttpStreamSink for Recorder {
    fn open(&mut self, open: HttpStreamOpen) {
        self.0.lock().unwrap().opens.push(open);
    }

    fn frames(&mut self, frames: Vec<SseFrame>, byte_length: u64) {
        let mut seen = self.0.lock().unwrap();
        seen.frames.extend(frames);
        seen.bytes = byte_length;
    }
}

impl Recorder {
    fn seen(&self) -> usize {
        self.0.lock().unwrap().frames.len()
    }

    fn data(&self, index: usize) -> String {
        self.0.lock().unwrap().frames[index].data.clone()
    }

    fn opens(&self) -> usize {
        self.0.lock().unwrap().opens.len()
    }

    fn bytes(&self) -> u64 {
        self.0.lock().unwrap().bytes
    }

    async fn await_frames(&self, count: usize) {
        until(|| self.seen() >= count).await;
    }
}

fn get<'a>(
    url: url::Url,
    timeout_ms: u64,
    tls: &'a TlsCertOptions,
    signal: Option<AbortSignal>,
    stream: Option<&'a mut dyn HttpStreamSink>,
) -> HttpInvokeOptions<'a> {
    HttpInvokeOptions {
        url,
        method: "GET".to_owned(),
        headers: Vec::new(),
        body: None,
        timeout_ms,
        jar: None,
        max_redirects: None,
        tls_certs: tls,
        signal,
        stream,
        pool: None,
    }
}

// invoking a text/event-stream with a sink

#[tokio::test(flavor = "multi_thread")]
async fn given_frames_arrive_before_the_body_when_streaming_then_the_sink_sees_them_first() {
    let server = TestServer::stream().await;
    let tls = empty_tls_certs();
    let mut sink = Recorder::default();
    let probe = sink.clone();
    let before = server.opened();
    let pending = invoke_http(get(
        server.url("/stream"),
        GENEROUS_TIMEOUT_MS,
        &tls,
        None,
        Some(&mut sink),
    ));
    let drive = async {
        server.await_opened(before + ONE_READER).await;
        server.emit("data: first\n\n");
        probe.await_frames(ONE_FRAME).await;

        // The assertion that matters: a frame is in hand while the exchange is still pending.
        {
            let seen = probe.0.lock().unwrap();
            assert_eq!(seen.opens.len(), ONE_OPEN);
            assert_eq!(seen.opens[FIRST].status_code, OK);
            assert_eq!(seen.frames[FIRST].data, "first");
        }

        server.emit("data: second\n\n");
        probe.await_frames(TWO_FRAMES).await;
        server.finish();
    };
    let (result, ()): (HttpInvokeResult, ()) = tokio::join!(pending, drive);

    assert_eq!(probe.data(SECOND), "second");
    assert_eq!(result.status_code, OK);
    // The raw stream is still the body, so the engine can store it and scripts can read it.
    assert_eq!(result.body, "data: first\n\ndata: second\n\n");
    assert_eq!(probe.bytes(), result.body.len() as u64);
    assert_eq!(result.warnings, Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn given_the_exchange_budget_passes_when_streaming_then_the_stream_is_not_killed() {
    let server = TestServer::stream().await;
    let tls = empty_tls_certs();
    let mut sink = Recorder::default();
    let probe = sink.clone();
    let before = server.opened();
    let pending = invoke_http(get(
        server.url("/stream"),
        STREAM_BRIEF_TIMEOUT_MS,
        &tls,
        None,
        Some(&mut sink),
    ));
    let drive = async {
        server.await_opened(before + ONE_READER).await;
        sleep(PAST_THE_DEADLINE_MS).await;
        server.emit("data: late\n\n");
        probe.await_frames(ONE_FRAME).await;
        server.finish();
    };
    let (result, ()) = tokio::join!(pending, drive);

    assert_eq!(result.status_code, OK);
    assert_eq!(probe.data(FIRST), "late");
}

#[tokio::test(flavor = "multi_thread")]
async fn given_cancel_mid_stream_when_aborted_then_what_arrived_is_kept_and_the_cut_is_warned() {
    let server = TestServer::stream().await;
    let tls = empty_tls_certs();
    let controller = AbortSignal::new();
    let mut sink = Recorder::default();
    let probe = sink.clone();
    let before = server.opened();
    let pending = invoke_http(get(
        server.url("/stream"),
        GENEROUS_TIMEOUT_MS,
        &tls,
        Some(controller.clone()),
        Some(&mut sink),
    ));
    let drive = async {
        server.await_opened(before + ONE_READER).await;
        server.emit("data: kept\n\n");
        probe.await_frames(ONE_FRAME).await;
        controller.abort();
    };
    let (result, ()) = tokio::join!(pending, drive);

    // A stopped stream is not a failed request: the status stands and the frames stand.
    assert_eq!(result.status_code, OK);
    assert_eq!(result.body, "data: kept\n\n");
    assert!(
        result
            .warnings
            .iter()
            .any(|warning| warning.starts_with("the stream ended early")),
        "warnings: {:?}",
        result.warnings
    );
    assert_eq!(probe.seen(), ONE_FRAME);
}

#[tokio::test(flavor = "multi_thread")]
async fn given_the_server_hangs_up_mid_stream_when_streaming_then_the_reason_names_the_server() {
    let server = TestServer::stream().await;
    let tls = empty_tls_certs();
    let mut sink = Recorder::default();
    let probe = sink.clone();
    let before = server.opened();
    let pending = invoke_http(get(
        server.url("/stream"),
        GENEROUS_TIMEOUT_MS,
        &tls,
        None,
        Some(&mut sink),
    ));
    let drive = async {
        server.await_opened(before + ONE_READER).await;
        server.emit("data: kept\n\n");
        probe.await_frames(ONE_FRAME).await;
        server.kill();
    };
    let (result, ()) = tokio::join!(pending, drive);

    assert_eq!(
        result.cut_short.as_deref(),
        Some("the server closed the connection")
    );
    assert!(
        result
            .warnings
            .contains(&"the stream ended early: the server closed the connection".to_owned()),
        "warnings: {:?}",
        result.warnings
    );
    assert_eq!(result.status_code, OK);
    assert_eq!(probe.seen(), ONE_FRAME);
}

#[tokio::test(flavor = "multi_thread")]
async fn given_redirect_to_a_stream_when_streaming_then_only_the_final_hop_opens() {
    let server = TestServer::stream().await;
    let tls = empty_tls_certs();
    let mut sink = Recorder::default();
    let probe = sink.clone();
    let before = server.opened();
    let pending = invoke_http(get(
        server.url("/redirect"),
        GENEROUS_TIMEOUT_MS,
        &tls,
        None,
        Some(&mut sink),
    ));
    let drive = async {
        server.await_opened(before + ONE_READER).await;
        server.emit("data: hop\n\n");
        probe.await_frames(ONE_FRAME).await;
        server.finish();
    };
    let (result, ()) = tokio::join!(pending, drive);

    assert_eq!(probe.opens(), ONE_OPEN);
    assert_eq!(result.redirects.len(), ONE_FRAME);
    assert!(result.final_url.contains("/stream"), "{}", result.final_url);
}

#[tokio::test(flavor = "multi_thread")]
async fn given_compressed_event_stream_when_streaming_then_it_is_read_the_old_way() {
    let server = TestServer::stream().await;
    let tls = empty_tls_certs();
    let mut sink = Recorder::default();
    let probe = sink.clone();
    let result = invoke_http(get(
        server.url("/gzip"),
        GENEROUS_TIMEOUT_MS,
        &tls,
        None,
        Some(&mut sink),
    ))
    .await;

    assert_eq!(probe.opens(), NO_FRAMES);
    assert_eq!(probe.seen(), NO_FRAMES);
    assert_eq!(result.body, "data: compressed\n\n");
}

// invoking a text/event-stream without a sink

#[tokio::test(flavor = "multi_thread")]
async fn given_no_sink_when_the_stream_never_ends_then_the_timeout_still_stops_it() {
    let server = TestServer::stream().await;
    let tls = empty_tls_certs();
    let result = invoke_http(get(
        server.url("/stream"),
        STREAM_BRIEF_TIMEOUT_MS,
        &tls,
        None,
        None,
    ))
    .await;

    // This is the CLI's contract: --timeout is a ceiling, whatever the content type is.
    assert_eq!(result.status_code, NO_RESPONSE_STATUS);
    assert!(result.message.contains("timed out"), "{}", result.message);
}

#[tokio::test(flavor = "multi_thread")]
async fn given_the_server_hangs_up_mid_body_when_buffering_then_the_half_response_is_not_reported_as_whole()
 {
    let server = TestServer::stream().await;
    let tls = empty_tls_certs();
    let before = server.opened();
    let pending = invoke_http(get(
        server.url("/stream"),
        GENEROUS_TIMEOUT_MS,
        &tls,
        None,
        None,
    ));
    let drive = async {
        server.await_opened(before + ONE_READER).await;
        server.emit("data: one\n\n");
        server.kill();
    };
    let (result, ()) = tokio::join!(pending, drive);

    assert_eq!(result.status_code, NO_RESPONSE_STATUS);
    assert_eq!(result.body, NO_BODY);
}

// an aborted http exchange (test/cancel.test.ts)

#[tokio::test(flavor = "multi_thread")]
async fn given_signal_aborted_before_sending_when_invoking_then_no_socket_is_opened() {
    let server = TestServer::hanging().await;
    let tls = empty_tls_certs();
    let before = server.paths();
    let controller = AbortSignal::new();
    controller.abort();

    let result = invoke_http(get(
        server.url("/hang"),
        GENEROUS_TIMEOUT_MS,
        &tls,
        Some(controller),
        None,
    ))
    .await;
    // A request that did go out would need a moment to be counted.
    sleep(SETTLE_MS).await;

    assert_eq!(result.status_code, NO_RESPONSE_STATUS);
    assert_eq!(result.message, CANCELLED_MESSAGE);
    assert_eq!(server.paths() - before, NO_REQUESTS);
}

#[tokio::test(flavor = "multi_thread")]
async fn given_response_that_never_ends_when_aborted_then_resolves_without_waiting_for_the_timeout()
{
    let server = TestServer::hanging().await;
    let tls = empty_tls_certs();
    let controller = AbortSignal::new();
    let before = server.paths();
    let pending = invoke_http(get(
        server.url("/hang"),
        GENEROUS_TIMEOUT_MS,
        &tls,
        Some(controller.clone()),
        None,
    ));
    let drive = async {
        server.await_requests(before + ONE_REQUEST).await;
        sleep(SETTLE_MS).await;
        controller.abort();
    };
    let (result, ()) = tokio::join!(pending, drive);

    assert_eq!(result.status_code, NO_RESPONSE_STATUS);
    assert_eq!(result.message, CANCELLED_MESSAGE);
    // Without the abort this call would have sat here for the full 30 seconds.
    assert!(
        result.duration_ms < ABORT_CEILING_MS,
        "{}",
        result.duration_ms
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn given_no_signal_when_the_response_never_ends_then_the_timeout_still_reports_itself() {
    let server = TestServer::hanging().await;
    let tls = empty_tls_certs();
    let result = invoke_http(get(
        server.url("/hang"),
        CANCEL_BRIEF_TIMEOUT_MS,
        &tls,
        Some(AbortSignal::new()),
        None,
    ))
    .await;

    // Both paths destroy the same socket; a cancel that reported itself as a timeout would
    // send the reader hunting a network problem that never existed.
    assert_eq!(result.status_code, NO_RESPONSE_STATUS);
    assert!(result.message.contains("timed out"), "{}", result.message);
    assert_ne!(result.message, CANCELLED_MESSAGE);
}

#[tokio::test(flavor = "multi_thread")]
async fn given_a_redirect_chain_when_aborted_on_the_second_hop_then_the_chain_is_reported_and_not_continued()
 {
    let server = TestServer::hanging().await;
    let tls = empty_tls_certs();
    let controller = AbortSignal::new();
    let before = server.paths();
    let pending = invoke_http(get(
        server.url("/redirect"),
        GENEROUS_TIMEOUT_MS,
        &tls,
        Some(controller.clone()),
        None,
    ));
    let drive = async {
        // Two requests: the 302 itself, then the hop that never answers.
        server.await_requests(before + REDIRECT_AND_HOP).await;
        let reached = server.paths();
        sleep(SETTLE_MS).await;
        controller.abort();
        reached
    };
    let (result, reached) = tokio::join!(pending, drive);

    assert_eq!(result.message, CANCELLED_MESSAGE);
    // The hops already taken survive into the cancelled result.
    assert_eq!(result.redirects.len(), ONE_HOP);
    assert!(result.final_url.contains("/hang"), "{}", result.final_url);
    assert_eq!(server.paths(), reached);
}
