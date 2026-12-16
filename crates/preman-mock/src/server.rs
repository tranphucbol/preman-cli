//! The listener (decisions 5, 10 and 12): hyper 1, HTTP/1.1 only, on its own current-thread
//! tokio runtime on a `preman-mock` thread. Routing is the matcher; this module only reads the
//! call, asks [`answer_call`] and writes the answer, then hands the capture to the sink.

use std::convert::Infallible;
use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener as StdListener};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::header::{CONTENT_LENGTH, HOST, HeaderName, HeaderValue};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use hyper_util::server::graceful::GracefulShutdown;
use preman_errors::{Exit, PremanError};
use tokio::sync::watch;

use crate::answer::{Answer, UnmatchedAnswer, answer_call, foreign_host_answer, too_large_answer};
use crate::capture::{AnswerKind, CapturedCall, CapturedHeader, CapturedResponse, encode_body};
use crate::journal::{Journal, forbidden_answer, is_reserved, journal_answer};
use crate::matcher::CallHead;
use crate::route::RouteTable;
use crate::template::DynamicValues;
use crate::{DELAY_HEADER, MOCK_DELAY_MAX_MS};

pub const DEFAULT_HOST: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
/// The most of one call's body a capture keeps; the rest is counted, not kept.
pub const CAPTURE_BODY_LIMIT: usize = 1024 * 1024;
/// How long a stop lets the calls in flight finish.
pub const MOCK_DRAIN_MS: u64 = 2_000;
/// A larger body is answered `413` and not read.
pub const REQUEST_BODY_MAX: usize = 32 * 1024 * 1024;
/// Captures waiting for a slow sink; one more is dropped and counted, so an answer never waits.
pub const CAPTURE_QUEUE: usize = 1024;
/// The names a loopback listener answers to, besides its own address (decision 10).
const LOOPBACK_HOSTS: [&str; 3] = ["localhost", "127.0.0.1", "[::1]"];
const THREAD: &str = "preman-mock";
const SINK_THREAD: &str = "preman-mock-sink";
/// A failed accept (out of file descriptors, say) is retried after this, not in a hot loop.
const ACCEPT_BACKOFF: Duration = Duration::from_millis(10);
const PORT_HINT: &str = "pick another with --port, or --port auto";
const HOST_HINT: &str = "pick another with --host, or leave it out for 127.0.0.1";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MockConfig {
    pub host: IpAddr,
    /// `None`: the OS picks a free port.
    pub port: Option<u16>,
    /// Added before every answer the routes decide, unless the call names its own
    /// ([`DELAY_HEADER`]).
    pub delay: Duration,
    pub unmatched: UnmatchedAnswer,
    pub body_limit: usize,
    /// Fills an answer's `{{$randomUUID}}` and the other dynamic variables.
    pub dynamic: DynamicValues,
}

impl Default for MockConfig {
    fn default() -> Self {
        MockConfig {
            host: DEFAULT_HOST,
            port: None,
            delay: Duration::ZERO,
            unmatched: UnmatchedAnswer::NoMatch,
            body_limit: CAPTURE_BODY_LIMIT,
            dynamic: DynamicValues::default(),
        }
    }
}

/// Where captures go. Called on its own thread, in call order, after the answer is decided; a
/// slow sink never delays an answer.
pub trait CaptureSink: Send + Sync {
    fn captured(&self, call: CapturedCall);
}

/// A call the listener has read whole, as an [`Answerer`] gets it.
#[derive(Clone, Debug)]
pub struct MockCall {
    pub method: String,
    pub path: String,
    pub query: String,
    pub headers: Vec<(String, String)>,
    pub body: Bytes,
    pub remote: SocketAddr,
}

pub type Answering = Pin<Box<dyn Future<Output = (Answer, AnswerKind)> + Send>>;

/// Answers the calls the listener does not refuse, in place of the saved examples: a code mock's
/// script (record 125). The refusals, the journal and the captures stay the listener's.
pub trait Answerer: Send + Sync {
    fn answer(&self, call: MockCall) -> Answering;
}

/// A listener bound and not yet serving: its port is known before what answers on it is made.
pub struct BoundListener {
    listener: StdListener,
    address: SocketAddr,
    config: MockConfig,
}

pub struct MockServer;

/// A running listener. Dropping it stops it without a drain.
pub struct MockHandle {
    address: SocketAddr,
    stop: watch::Sender<Option<Duration>>,
    listener: Option<JoinHandle<()>>,
    sink: Option<JoinHandle<()>>,
    dropped: Arc<AtomicU64>,
}

/// What a stop reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stopped {
    /// Captures the sink was too slow to take.
    pub dropped_captures: u64,
}

struct Shared {
    routes: Arc<RwLock<Arc<RouteTable>>>,
    config: MockConfig,
    bound: SocketAddr,
    next_id: AtomicU64,
    captures: SyncSender<CapturedCall>,
    dropped: Arc<AtomicU64>,
    journal: Journal,
    answerer: Option<Arc<dyn Answerer>>,
    /// Lets a held journal read answer as soon as the listener stops.
    stopping: watch::Receiver<Option<Duration>>,
}

impl MockServer {
    /// Binds now, so a busy port is this call's error, then serves until stopped. A reload swaps
    /// the inner `Arc` of `routes`; a call in flight keeps the table it started with.
    pub fn start(
        config: MockConfig,
        routes: Arc<RwLock<Arc<RouteTable>>>,
        sink: Arc<dyn CaptureSink>,
    ) -> Result<MockHandle, PremanError> {
        MockServer::bind(config)?.serve(routes, None, sink)
    }

    /// Binds now, so a busy port is this call's error; nothing is answered until
    /// [`BoundListener::serve`].
    pub fn bind(config: MockConfig) -> Result<BoundListener, PremanError> {
        let wanted = SocketAddr::new(config.host, config.port.unwrap_or(0));
        let listener = StdListener::bind(wanted).map_err(|e| bind_error(wanted, &e))?;
        let address = listener
            .local_addr()
            .and_then(|address| listener.set_nonblocking(true).map(|()| address))
            .map_err(|e| bind_error(wanted, &e))?;
        Ok(BoundListener {
            listener,
            address,
            config,
        })
    }
}

impl BoundListener {
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Serves until stopped. With an `answerer` it answers every call the listener does not
    /// refuse; without one the `routes` do. `routes` also feeds the journal's route list.
    pub fn serve(
        self,
        routes: Arc<RwLock<Arc<RouteTable>>>,
        answerer: Option<Arc<dyn Answerer>>,
        sink: Arc<dyn CaptureSink>,
    ) -> Result<MockHandle, PremanError> {
        let BoundListener {
            listener,
            address,
            config,
        } = self;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| PremanError::new(format!("cannot start the mock server: {e}")))?;

        let (captures, queue) = sync_channel::<CapturedCall>(CAPTURE_QUEUE);
        let sink = std::thread::Builder::new()
            .name(SINK_THREAD.into())
            .spawn(move || {
                while let Ok(call) = queue.recv() {
                    sink.captured(call);
                }
            })
            .map_err(|e| PremanError::new(format!("cannot start the mock server: {e}")))?;

        let dropped = Arc::new(AtomicU64::new(0));
        let (stop, stopping) = watch::channel(None);
        let shared = Arc::new(Shared {
            routes,
            config,
            bound: address,
            next_id: AtomicU64::new(1),
            captures,
            dropped: Arc::clone(&dropped),
            journal: Journal::new(),
            answerer,
            stopping: stopping.clone(),
        });
        let listener = std::thread::Builder::new()
            .name(THREAD.into())
            .spawn(move || runtime.block_on(serve(listener, shared, stopping)))
            .map_err(|e| PremanError::new(format!("cannot start the mock server: {e}")))?;
        Ok(MockHandle {
            address,
            stop,
            listener: Some(listener),
            sink: Some(sink),
            dropped,
        })
    }
}

impl MockHandle {
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Stops accepting, lets the calls in flight finish within `drain`, then waits for the sink
    /// to take every capture already queued.
    pub fn stop(mut self, drain: Duration) -> Stopped {
        self.shutdown(drain);
        Stopped {
            dropped_captures: self.dropped.load(Ordering::Relaxed),
        }
    }

    fn shutdown(&mut self, drain: Duration) {
        let _ = self.stop.send(Some(drain));
        if let Some(listener) = self.listener.take() {
            let _ = listener.join();
        }
        if let Some(sink) = self.sink.take() {
            let _ = sink.join();
        }
    }
}

impl Drop for MockHandle {
    fn drop(&mut self) {
        self.shutdown(Duration::ZERO);
    }
}

async fn serve(
    listener: StdListener,
    shared: Arc<Shared>,
    mut stopping: watch::Receiver<Option<Duration>>,
) {
    let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
        return;
    };
    let graceful = GracefulShutdown::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let Ok((stream, remote)) = accepted else {
                    tokio::time::sleep(ACCEPT_BACKOFF).await;
                    continue;
                };
                let shared = Arc::clone(&shared);
                let service = service_fn(move |call| answer(Arc::clone(&shared), remote, call));
                let connection = http1::Builder::new().serve_connection(TokioIo::new(stream), service);
                let connection = graceful.watch(connection);
                tokio::spawn(async move {
                    let _ = connection.await;
                });
            }
            _ = stopping.changed() => break,
        }
    }
    let drain = (*stopping.borrow()).unwrap_or(Duration::ZERO);
    drop(listener);
    let _ = tokio::time::timeout(drain, graceful.shutdown()).await;
}

/// The body as far as it was read: its bytes, its size, and whether it was too large. The answer
/// reads all of it; the capture keeps `body_limit` bytes.
struct ReadBody {
    whole: Bytes,
    size: u64,
    too_large: bool,
}

async fn answer(
    shared: Arc<Shared>,
    remote: SocketAddr,
    call: Request<Incoming>,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let started = Instant::now();
    let at = now_ms();
    // The table the call started with answers it, whatever a reload swaps in meanwhile.
    let table = match shared.routes.read() {
        Ok(routes) => Arc::clone(&routes),
        Err(poisoned) => Arc::clone(&poisoned.into_inner()),
    };
    let method = call.method().as_str().to_string();
    let path = call.uri().path().to_string();
    let query = call.uri().query().unwrap_or_default().to_string();
    let headers: Vec<(String, String)> = call
        .headers()
        .iter()
        .map(|(key, value)| {
            (
                key.as_str().to_string(),
                String::from_utf8_lossy(value.as_bytes()).into_owned(),
            )
        })
        .collect();
    let declared = call
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok()?.trim().parse::<u64>().ok());
    let host = call
        .headers()
        .get(HOST)
        .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned());

    let config = &shared.config;
    let reserved = is_reserved(&path);
    let (answer, kind, body) = if let Some(foreign) = foreign_host(shared.bound, host.as_deref()) {
        let body = unread(declared);
        (foreign_host_answer(&foreign), AnswerKind::Refused, body)
    } else if reserved && !remote.ip().to_canonical().is_loopback() {
        (forbidden_answer(), AnswerKind::Refused, unread(declared))
    } else if reserved {
        // The journal's own calls are not captured: reading it never changes it.
        let head = CallHead {
            method: &method,
            path: &path,
            query: &query,
            headers: &headers,
            body: &[],
        };
        let answer = journal_answer(&shared.journal, &table, &head, shared.stopping.clone()).await;
        return Ok(response(answer));
    } else if declared.is_some_and(|size| size > REQUEST_BODY_MAX as u64) {
        let body = unread(declared);
        (
            too_large_answer(body.size, REQUEST_BODY_MAX),
            AnswerKind::Refused,
            body,
        )
    } else {
        let body = read_body(call.into_body()).await;
        if body.too_large {
            (
                too_large_answer(body.size, REQUEST_BODY_MAX),
                AnswerKind::Refused,
                body,
            )
        } else if let Some(answerer) = &shared.answerer {
            let call = MockCall {
                method: method.clone(),
                path: path.clone(),
                query: query.clone(),
                headers: headers.clone(),
                body: body.whole.clone(),
                remote,
            };
            let (answer, kind) = answerer.answer(call).await;
            (answer, kind, body)
        } else {
            let head = CallHead {
                method: &method,
                path: &path,
                query: &query,
                headers: &headers,
                body: &body.whole,
            };
            let (answer, kind) = answer_call(
                &table,
                &head,
                &config.unmatched,
                &mut config.dynamic.clone(),
            );
            let delay = asked_delay(&headers).unwrap_or(config.delay);
            if !delay.is_zero() && !matches!(kind, AnswerKind::Preflight) {
                tokio::time::sleep(delay).await;
            }
            (answer, kind, body)
        }
    };

    let status = answer.status;
    let answered = CapturedResponse::new(
        answer
            .headers
            .iter()
            .map(|(key, value)| CapturedHeader {
                key: key.clone(),
                value: value.clone(),
            })
            .collect(),
        &answer.body,
        config.body_limit,
    );
    let response = response(answer);
    let kept = &body.whole[..body.whole.len().min(config.body_limit)];
    let clipped = body.size > kept.len() as u64 && !kept.is_empty();
    let (kept, body_encoding) = encode_body(kept);
    let captured = CapturedCall {
        id: shared.next_id.fetch_add(1, Ordering::Relaxed),
        at,
        method,
        path,
        query,
        headers: headers
            .into_iter()
            .map(|(key, value)| CapturedHeader { key, value })
            .collect(),
        clipped,
        body: kept,
        body_encoding,
        body_size: body.size,
        remote: remote.to_string(),
        answer: kind,
        status,
        duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        response: Some(answered),
    };
    // In the journal before the answer leaves, so a caller that has its answer finds its call.
    shared.journal.push(captured.clone());
    if let Err(TrySendError::Full(_)) = shared.captures.try_send(captured) {
        shared.dropped.fetch_add(1, Ordering::Relaxed);
    }
    Ok(response)
}

fn unread(declared: Option<u64>) -> ReadBody {
    ReadBody {
        whole: Bytes::new(),
        size: declared.unwrap_or(0),
        too_large: false,
    }
}

/// Reads the whole body, which keeps the connection usable and lets a template or body matching
/// read it; past [`REQUEST_BODY_MAX`] it stops reading.
async fn read_body(mut body: Incoming) -> ReadBody {
    let mut whole = Vec::new();
    let mut size = 0u64;
    let mut too_large = false;
    while let Some(frame) = body.frame().await {
        let Ok(frame) = frame else { break };
        let Ok(data) = frame.into_data() else {
            continue;
        };
        size += data.len() as u64;
        if size > REQUEST_BODY_MAX as u64 {
            whole.clear();
            too_large = true;
            break;
        }
        whole.extend_from_slice(&data);
    }
    ReadBody {
        whole: Bytes::from(whole),
        size,
        too_large,
    }
}

/// The delay a call asks for with [`DELAY_HEADER`], at most [`MOCK_DELAY_MAX_MS`]; `None` when
/// it asks for none or not in whole milliseconds.
fn asked_delay(headers: &[(String, String)]) -> Option<Duration> {
    let (_, value) = headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(DELAY_HEADER))?;
    let ms = value.trim().parse::<u64>().ok()?;
    Some(Duration::from_millis(ms.min(MOCK_DELAY_MAX_MS)))
}

fn response(answer: Answer) -> Response<Full<Bytes>> {
    let mut built = Response::new(Full::new(Bytes::from(answer.body)));
    *built.status_mut() =
        StatusCode::from_u16(answer.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let headers = built.headers_mut();
    for (key, value) in answer.headers {
        // A saved header that is not a valid HTTP header cannot be sent; the rest of the answer
        // still can.
        if let (Ok(key), Ok(value)) = (
            HeaderName::from_bytes(key.as_bytes()),
            HeaderValue::from_bytes(value.as_bytes()),
        ) {
            headers.append(key, value);
        }
    }
    built
}

/// The `Host` a loopback listener refuses, or `None`. A missing `Host` (HTTP/1.0) is allowed: a
/// browser, which DNS rebinding needs, always sends one.
fn foreign_host(bound: SocketAddr, host: Option<&str>) -> Option<String> {
    if !bound.ip().is_loopback() {
        return None;
    }
    let host = host?;
    let name = host_name(host);
    let own = match bound.ip() {
        IpAddr::V4(ip) => ip.to_string(),
        IpAddr::V6(ip) => format!("[{ip}]"),
    };
    let allowed = LOOPBACK_HOSTS
        .iter()
        .any(|known| known.eq_ignore_ascii_case(name))
        || name == own;
    (!allowed).then(|| host.to_string())
}

/// The `Host` header without its port.
fn host_name(host: &str) -> &str {
    if host.starts_with('[') {
        return host.find(']').map_or(host, |end| &host[..=end]);
    }
    host.rsplit_once(':').map_or(host, |(name, _)| name)
}

fn bind_error(address: SocketAddr, error: &io::Error) -> PremanError {
    let port = address.port();
    let (message, hint) = match error.kind() {
        io::ErrorKind::AddrInUse => (format!("port {port} is in use"), PORT_HINT),
        io::ErrorKind::PermissionDenied => (
            format!("cannot listen on port {port}: permission denied"),
            PORT_HINT,
        ),
        io::ErrorKind::AddrNotAvailable => (
            format!("address {} is not available on this machine", address.ip()),
            HOST_HINT,
        ),
        _ => (format!("cannot listen on {address}: {error}"), PORT_HINT),
    };
    PremanError::new(message)
        .with_details([hint])
        .with_exit_code(Exit::Transport)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

#[cfg(test)]
mod tests {
    use std::net::Ipv6Addr;

    use super::*;

    fn loopback(port: u16) -> SocketAddr {
        SocketAddr::new(DEFAULT_HOST, port)
    }

    #[test]
    fn given_loopback_names_when_host_checked_then_allowed() {
        for host in [
            "localhost",
            "LOCALHOST:4010",
            "127.0.0.1:4010",
            "[::1]:4010",
            "[::1]",
        ] {
            assert_eq!(foreign_host(loopback(4010), Some(host)), None, "{host}");
        }
        assert_eq!(foreign_host(loopback(4010), None), None);
    }

    #[test]
    fn given_foreign_name_on_loopback_when_host_checked_then_refused() {
        assert_eq!(
            foreign_host(loopback(4010), Some("evil.example:4010")),
            Some("evil.example:4010".into())
        );
        assert_eq!(
            foreign_host(loopback(4010), Some("127.0.0.2")),
            Some("127.0.0.2".into())
        );
    }

    #[test]
    fn given_other_loopback_address_when_its_own_host_then_allowed() {
        let bound = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2)), 1);
        assert_eq!(foreign_host(bound, Some("127.0.0.2:1")), None);
        let bound = SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 1);
        assert_eq!(foreign_host(bound, Some("[::1]:1")), None);
    }

    #[test]
    fn given_delay_header_when_read_then_capped_and_non_numbers_ignored() {
        let asked = |value: &str| asked_delay(&[("X-Preman-Mock-Delay".into(), value.into())]);
        assert_eq!(asked(" 250 "), Some(Duration::from_millis(250)));
        assert_eq!(asked("0"), Some(Duration::ZERO));
        assert_eq!(
            asked("999999"),
            Some(Duration::from_millis(MOCK_DELAY_MAX_MS))
        );
        assert_eq!(asked("1.5"), None);
        assert_eq!(asked("-1"), None);
        assert_eq!(asked("soon"), None);
        assert_eq!(asked_delay(&[]), None);
    }

    #[test]
    fn given_listener_on_all_interfaces_when_host_checked_then_any_allowed() {
        let bound = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 4010);
        assert_eq!(foreign_host(bound, Some("mock.lan:4010")), None);
    }
}
