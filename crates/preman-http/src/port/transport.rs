//! One HTTP/1.1 hop on the wire: what `send` in `invoke.ts` hands to `node:http`.
//!
//! Hand-rolled rather than hyper's client, because Node writes each header with the casing and in
//! the order it was authored, adds `Host`, `Connection` and `Content-Length` by rules of its own,
//! reads header values as latin1 and reports the server's own reason phrase. hyper can only send
//! lowercase or Title-Case names and hides the raw head, so the bytes on the wire would change.
//! Parsing is httparse, the parser hyper itself uses. Everything here mirrors `node:http` 22 as
//! `record/wire.mjs` captured it.

use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use core_scripts_rs::send::HeaderValue;
use core_tls_rustls_rs::certs::TlsCertOptions;
use core_tls_rustls_rs::config::{NodeTlsError, client_config, failure_hints};
use indexmap::IndexMap;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::Notify;
use url::{Host, Url};

use super::cookies::now_ms;
use super::headers::js_order;
use super::pool::ConnectionPool;
use super::sse::{SseFrame, SseParser, is_event_stream};

/// What an aborted exchange reports as its transport message.
pub const CANCELLED_MESSAGE: &str = "the request was cancelled";
const PEER_RESET_MESSAGE: &str = "aborted";
const PEER_RESET_REASON: &str = "the server closed the connection";
const HANG_UP_MESSAGE: &str = "socket hang up";
const TLS_DISCONNECT_MESSAGE: &str =
    "Client network socket disconnected before secure TLS connection was established";
const HTTPS_SCHEME: &str = "https";
/// `--max-http-header-size`'s default: the most of a response head Node will buffer.
const MAX_HEAD_BYTES: usize = 16 * 1024;
const READ_CHUNK: usize = 16 * 1024;
const REDIRECT_STATUSES: [u16; 5] = [301, 302, 303, 307, 308];
/// Methods `ClientRequest` does not give a `Content-Length: 0` when there is no body.
const NO_DEFAULT_LENGTH_METHODS: [&str; 6] =
    ["GET", "HEAD", "DELETE", "OPTIONS", "TRACE", "CONNECT"];
/// `res.headers` keeps only the first of these: `matchKnownFields` in `_http_incoming.js`.
const SINGLE_VALUE_HEADERS: [&str; 18] = [
    "age",
    "authorization",
    "content-length",
    "content-type",
    "etag",
    "expires",
    "from",
    "host",
    "if-modified-since",
    "if-unmodified-since",
    "last-modified",
    "location",
    "max-forwards",
    "proxy-authorization",
    "referer",
    "retry-after",
    "server",
    "user-agent",
];
const IDENTITY_ENCODINGS: [&str; 2] = ["", "identity"];

/// Stops an exchange on demand; cloned handles share one flag. Decision 051.
#[derive(Clone, Default)]
pub struct AbortSignal(Arc<SignalState>);

#[derive(Default)]
struct SignalState {
    aborted: AtomicBool,
    notify: Notify,
}

impl AbortSignal {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn abort(&self) {
        self.0.aborted.store(true, Ordering::SeqCst);
        self.0.notify.notify_waiters();
    }

    pub fn aborted(&self) -> bool {
        self.0.aborted.load(Ordering::SeqCst)
    }

    /// Resolves once `abort` has been called.
    pub async fn cancelled(&self) {
        loop {
            let notified = self.0.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.aborted() {
                return;
            }
            notified.await;
        }
    }
}

/// The head of a response whose body has no end in sight.
#[derive(Debug, Clone, PartialEq)]
pub struct HttpStreamOpen {
    pub status_code: u16,
    pub status_message: String,
    pub headers: IndexMap<String, HeaderValue>,
    pub set_cookies: Vec<String>,
    /// Time to the head, from the start of the whole exchange.
    pub headers_ms: f64,
}

/// Reads a `text/event-stream` response as it arrives. Decision 052.
pub trait HttpStreamSink: Send {
    /// Called once, before any frame, and only for a stream.
    fn open(&mut self, open: HttpStreamOpen);
    /// The frames one chunk completed, and how many body bytes have arrived in total.
    fn frames(&mut self, frames: Vec<SseFrame>, byte_length: u64);
}

/// Why a hop produced no response: Node's error message, and its code when it has one.
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub message: String,
    pub hints: Vec<String>,
}

impl Failure {
    fn new(message: impl Into<String>) -> Self {
        let message = message.into();
        let hints = core_tls_rustls_rs::certs::failure_hints(None, &message, None);
        Self { message, hints }
    }

    fn tls(error: &rustls::Error) -> Self {
        let message =
            NodeTlsError::of(error).map_or_else(|| error.to_string(), |e| e.message.clone());
        Self {
            message,
            hints: failure_hints(error),
        }
    }
}

/// One request as it goes on the wire.
pub struct Hop<'a> {
    pub url: &'a Url,
    pub method: &'a str,
    /// `toOutgoingHeaders`'s object, in JS key order.
    pub headers: &'a IndexMap<String, HeaderValue>,
    pub body: Option<&'a [u8]>,
    pub tls: &'a TlsCertOptions,
    /// Where a socket is taken from and parked again; `None` dials for every hop.
    pub pool: Option<&'a ConnectionPool>,
}

pub struct RawResponse {
    pub status: u16,
    pub status_message: String,
    pub headers: IndexMap<String, HeaderValue>,
    pub set_cookies: Vec<String>,
    pub location: Option<String>,
    pub buffer: Vec<u8>,
    /// Why a stream stopped before the server closed it.
    pub cut_short: Option<String>,
}

/// The clock and the off switch one hop runs under.
pub struct Limits<'a> {
    pub deadline: Instant,
    pub timeout_ms: u64,
    pub signal: Option<&'a AbortSignal>,
    pub started: Instant,
}

impl Limits<'_> {
    fn timed_out(&self) -> Failure {
        Failure::new(format!("timed out after {}ms", self.timeout_ms))
    }

    /// Run `work` until it ends, the deadline passes or the signal fires.
    async fn guard<T>(
        &self,
        timed: bool,
        work: impl Future<Output = Result<T, Failure>>,
    ) -> Result<T, Failure> {
        let cancelled = async {
            match self.signal {
                Some(signal) => signal.cancelled().await,
                None => std::future::pending().await,
            }
        };
        let expired = async {
            if timed {
                tokio::time::sleep_until(self.deadline.into()).await;
            } else {
                std::future::pending::<()>().await;
            }
        };
        tokio::select! {
            biased;
            () = cancelled => Err(Failure::new(CANCELLED_MESSAGE)),
            () = expired => Err(self.timed_out()),
            result = work => result,
        }
    }
}

pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

/// `checkIsHttpToken`.
fn is_token(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// `checkInvalidHeaderChar`, then the latin1 bytes Node writes a header value as.
fn header_bytes(value: &str) -> Option<Vec<u8>> {
    value
        .chars()
        .map(|c| match u32::from(c) {
            0x09 | 0x20..=0x7e | 0x80..=0xff => u8::try_from(u32::from(c)).ok(),
            _ => None,
        })
        .collect()
}

/// `(?:^|\W)chunked(?:$|\W)`, case-insensitive: Node then frames the body itself.
fn names_chunked(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    lower.match_indices("chunked").any(|(at, m)| {
        (at == 0 || !word(bytes[at - 1])) && bytes.get(at + m.len()).is_none_or(|&b| !word(b))
    })
}

/// The request head and body exactly as `ClientRequest` writes them, or Node's synchronous error.
pub fn request_bytes(hop: &Hop<'_>) -> Result<Vec<u8>, Failure> {
    let method = if hop.method.is_empty() {
        "GET".to_owned()
    } else if is_token(hop.method) {
        hop.method.to_uppercase()
    } else {
        return Err(Failure::new(format!(
            "Method must be a valid HTTP token [\"{}\"]",
            hop.method
        )));
    };
    let mut out = format!(
        "{method} {}{} HTTP/1.1\r\n",
        hop.url.path(),
        super::target::search(hop.url)
    )
    .into_bytes();
    let (mut host, mut connection, mut length, mut chunked) = (false, false, false, false);
    for (key, value) in hop.headers {
        if !is_token(key) {
            return Err(Failure::new(format!(
                "Header name must be a valid HTTP token [\"{key}\"]"
            )));
        }
        let joined;
        let values: Vec<&str> = match value {
            HeaderValue::One(one) => vec![one.as_str()],
            // `processHeader`: a list of two or more cookies goes as one `; `-joined line.
            HeaderValue::Many(many) if many.len() >= 2 && key.eq_ignore_ascii_case("cookie") => {
                joined = many.join("; ");
                vec![joined.as_str()]
            }
            HeaderValue::Many(many) => many.iter().map(String::as_str).collect(),
        };
        for one in values {
            let Some(bytes) = header_bytes(one) else {
                return Err(Failure::new(format!(
                    "Invalid character in header content [\"{key}\"]"
                )));
            };
            out.extend_from_slice(key.as_bytes());
            out.extend_from_slice(b": ");
            out.extend_from_slice(&bytes);
            out.extend_from_slice(b"\r\n");
            match key.to_ascii_lowercase().as_str() {
                "host" => host = true,
                "connection" => connection = true,
                "content-length" => length = true,
                "transfer-encoding" => chunked |= names_chunked(one),
                _ => {}
            }
        }
        // Any `Transfer-Encoding`, chunked or not, stops Node adding a length of its own.
        length |= key.eq_ignore_ascii_case("transfer-encoding");
    }
    if !host {
        let name = hop.url.host_str().unwrap_or_default();
        let port = hop.url.port().map(|p| format!(":{p}")).unwrap_or_default();
        out.extend_from_slice(format!("Host: {name}{port}\r\n").as_bytes());
    }
    if !connection {
        out.extend_from_slice(b"Connection: keep-alive\r\n");
    }
    if !length && hop.body.is_none() && !NO_DEFAULT_LENGTH_METHODS.contains(&method.as_str()) {
        out.extend_from_slice(b"Content-Length: 0\r\n");
    }
    out.extend_from_slice(b"\r\n");
    match hop.body {
        Some(body) if chunked && !body.is_empty() => {
            out.extend_from_slice(format!("{:x}\r\n", body.len()).as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\r\n0\r\n\r\n");
        }
        _ if chunked => out.extend_from_slice(b"0\r\n\r\n"),
        Some(body) => out.extend_from_slice(body),
        None => {}
    }
    Ok(out)
}

/// `connect E... ip:port`, as Node words a socket that could not be opened.
fn connect_failure(error: &std::io::Error, addr: SocketAddr) -> Failure {
    use std::io::ErrorKind;
    let code = match error.kind() {
        ErrorKind::ConnectionRefused => "ECONNREFUSED",
        ErrorKind::ConnectionReset => "ECONNRESET",
        ErrorKind::TimedOut => "ETIMEDOUT",
        ErrorKind::HostUnreachable => "EHOSTUNREACH",
        ErrorKind::NetworkUnreachable => "ENETUNREACH",
        ErrorKind::AddrNotAvailable => "EADDRNOTAVAIL",
        _ => return Failure::new(format!("connect {error}")),
    };
    Failure::new(format!("connect {code} {}:{}", addr.ip(), addr.port()))
}

async fn dial(url: &Url) -> Result<TcpStream, Failure> {
    let port = url.port_or_known_default().unwrap_or(80);
    let addrs: Vec<SocketAddr> = match url.host() {
        Some(Host::Ipv4(ip)) => vec![SocketAddr::from((ip, port))],
        Some(Host::Ipv6(ip)) => vec![SocketAddr::from((ip, port))],
        Some(Host::Domain(name)) => tokio::net::lookup_host((name, port))
            .await
            .map_err(|_| Failure::new(format!("getaddrinfo ENOTFOUND {name}")))?
            .collect(),
        None => Vec::new(),
    };
    // Node 22 reports an empty AggregateError when every address of a name refuses; the first
    // address's own error says more (ADR-012: connection error text may differ).
    let mut first = None;
    for addr in addrs {
        match TcpStream::connect(addr).await {
            Ok(socket) => {
                let _ = socket.set_nodelay(true);
                return Ok(socket);
            }
            Err(error) => {
                first.get_or_insert_with(|| connect_failure(&error, addr));
            }
        }
    }
    Err(first.unwrap_or_else(|| {
        Failure::new(format!(
            "getaddrinfo ENOTFOUND {}",
            url.host_str().unwrap_or_default()
        ))
    }))
}

async fn handshake(
    socket: TcpStream,
    url: &Url,
    tls: &TlsCertOptions,
) -> Result<Box<dyn Io>, Failure> {
    let config = client_config(tls, &[]).map_err(Failure::new)?;
    let name = match url.host() {
        Some(Host::Ipv4(ip)) => {
            rustls_pki_types::ServerName::IpAddress(std::net::IpAddr::V4(ip).into())
        }
        Some(Host::Ipv6(ip)) => {
            rustls_pki_types::ServerName::IpAddress(std::net::IpAddr::V6(ip).into())
        }
        Some(Host::Domain(name)) => rustls_pki_types::ServerName::try_from(name.to_owned())
            .map_err(|e| Failure::new(e.to_string()))?,
        // recorded-literal: the WHATWG URL parser's own error text, which Node reports
        None => return Err(Failure::new("Invalid URL")),
    };
    let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
    match connector.connect(name, socket).await {
        Ok(stream) => Ok(Box::new(stream)),
        Err(error) => match error
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<rustls::Error>())
        {
            Some(tls_error) => Err(Failure::tls(tls_error)),
            None if error.kind() == std::io::ErrorKind::UnexpectedEof => {
                Err(Failure::new(TLS_DISCONNECT_MESSAGE))
            }
            None => Err(Failure::new(error.to_string())),
        },
    }
}

/// A parsed status line and header block.
struct Head {
    status: u16,
    reason: String,
    headers: Vec<(String, String)>,
    /// HTTP/1.1 without `Connection: close`: the socket may serve another request.
    persistent: bool,
}

fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

fn parse_error(error: httparse::Error) -> Failure {
    let text = match error {
        httparse::Error::Version => "Expected HTTP/, RTSP/ or ICE/",
        httparse::Error::Status => "Invalid status code",
        httparse::Error::HeaderName => "Invalid header token",
        httparse::Error::HeaderValue => "Invalid header value char",
        httparse::Error::NewLine | httparse::Error::Token => "Invalid response status",
        httparse::Error::TooManyHeaders => "Header overflow",
    };
    Failure::new(format!("Parse Error: {text}"))
}

/// One head out of `buffer`, and how many bytes it took; `None` while it is incomplete.
fn parse_head(buffer: &[u8]) -> Result<Option<(Head, usize)>, Failure> {
    let mut slots = vec![httparse::EMPTY_HEADER; 64];
    loop {
        let mut response = httparse::Response::new(&mut slots);
        match response.parse(buffer) {
            Ok(httparse::Status::Partial) if buffer.len() > MAX_HEAD_BYTES => {
                return Err(parse_error(httparse::Error::TooManyHeaders));
            }
            Ok(httparse::Status::Partial) => return Ok(None),
            Ok(httparse::Status::Complete(used)) => {
                let status = response.code.unwrap_or_default();
                // The reason phrase as sent, latin1, rather than httparse's UTF-8 view of it.
                let line_end = buffer
                    .iter()
                    .position(|&b| b == b'\r' || b == b'\n')
                    .unwrap_or_default();
                let reason = buffer[..line_end]
                    .splitn(3, |&b| b == b' ')
                    .nth(2)
                    .map(latin1)
                    .unwrap_or_default();
                let headers = response
                    .headers
                    .iter()
                    .map(|h| {
                        let value = latin1(h.value);
                        (
                            h.name.to_ascii_lowercase(),
                            value.trim_end_matches([' ', '\t']).to_owned(),
                        )
                    })
                    .collect::<Vec<(String, String)>>();
                let persistent = response.version == Some(1)
                    && !headers
                        .iter()
                        .any(|(n, v)| n == "connection" && says_close(v));
                return Ok(Some((
                    Head {
                        status,
                        reason,
                        headers,
                        persistent,
                    },
                    used,
                )));
            }
            Err(httparse::Error::TooManyHeaders) if slots.len() < 2048 => {
                slots = vec![httparse::EMPTY_HEADER; slots.len() * 4];
            }
            Err(error) => return Err(parse_error(error)),
        }
    }
}

/// `res.headers`: lowercase keys, `set-cookie` a list, single-value fields keep the first.
fn node_headers(pairs: &[(String, String)]) -> IndexMap<String, HeaderValue> {
    let mut out: IndexMap<String, HeaderValue> = IndexMap::new();
    for (name, value) in pairs {
        match out.get_mut(name) {
            None if name == "set-cookie" => {
                out.insert(name.clone(), HeaderValue::Many(vec![value.clone()]));
            }
            None => {
                out.insert(name.clone(), HeaderValue::One(value.clone()));
            }
            Some(HeaderValue::Many(list)) => list.push(value.clone()),
            Some(_) if SINGLE_VALUE_HEADERS.contains(&name.as_str()) => {}
            Some(HeaderValue::One(existing)) => {
                existing.push_str(if name == "cookie" { "; " } else { ", " });
                existing.push_str(value);
            }
        }
    }
    js_order(out)
}

pub fn first_value<'a>(headers: &'a IndexMap<String, HeaderValue>, name: &str) -> Option<&'a str> {
    match headers.get(name)? {
        HeaderValue::One(one) => Some(one),
        HeaderValue::Many(many) => many.first().map(String::as_str),
    }
}

/// How the body of a response is delimited.
enum Framing {
    Empty,
    Length(u64),
    Chunked(Chunked),
    Eof,
}

#[derive(Default)]
struct Chunked {
    pending: Vec<u8>,
    state: ChunkState,
}

#[derive(Default, PartialEq)]
enum ChunkState {
    #[default]
    Size,
    Data(u64),
    DataEnd,
    Trailers,
    Done,
}

impl Chunked {
    /// Feed raw bytes; the body bytes they complete.
    fn feed(&mut self, bytes: &[u8], out: &mut Vec<u8>) -> Result<(), Failure> {
        self.pending.extend_from_slice(bytes);
        let mut at = 0;
        loop {
            let rest = &self.pending[at..];
            match self.state {
                ChunkState::Done => break,
                ChunkState::Data(left) => {
                    let take = rest.len().min(usize::try_from(left).unwrap_or(usize::MAX));
                    if take == 0 {
                        break;
                    }
                    out.extend_from_slice(&rest[..take]);
                    at += take;
                    let left = left - take as u64;
                    self.state = if left == 0 {
                        ChunkState::DataEnd
                    } else {
                        ChunkState::Data(left)
                    };
                }
                ChunkState::DataEnd => {
                    if rest.len() < 2 {
                        break;
                    }
                    if &rest[..2] != b"\r\n" {
                        return Err(Failure::new("Parse Error: Expected LF after chunk data"));
                    }
                    at += 2;
                    self.state = ChunkState::Size;
                }
                ChunkState::Size | ChunkState::Trailers => {
                    let Some(end) = rest.windows(2).position(|w| w == b"\r\n") else {
                        if rest.len() > MAX_HEAD_BYTES {
                            return Err(Failure::new("Parse Error: Header overflow"));
                        }
                        break;
                    };
                    let line = &rest[..end];
                    at += end + 2;
                    if self.state == ChunkState::Trailers {
                        if line.is_empty() {
                            self.state = ChunkState::Done;
                        }
                        continue;
                    }
                    let size = line.split(|&b| b == b';').next().unwrap_or_default();
                    let size = std::str::from_utf8(size)
                        .unwrap_or("")
                        .trim_matches([' ', '\t']);
                    let size = u64::from_str_radix(size, 16).map_err(|_| {
                        Failure::new("Parse Error: Invalid character in chunk size")
                    })?;
                    self.state = if size == 0 {
                        ChunkState::Trailers
                    } else {
                        ChunkState::Data(size)
                    };
                }
            }
        }
        self.pending.drain(..at);
        Ok(())
    }
}

impl Framing {
    fn of(method: &str, head: &Head) -> Result<Self, Failure> {
        if method.eq_ignore_ascii_case("HEAD") || matches!(head.status, 100..=199 | 204 | 304) {
            return Ok(Self::Empty);
        }
        fn values<'h>(head: &'h Head, name: &'h str) -> impl Iterator<Item = &'h str> + 'h {
            head.headers
                .iter()
                .filter(move |(n, _)| n == name)
                .map(|(_, v)| v.as_str())
        }
        if let Some(coding) = values(head, "transfer-encoding").last() {
            let last = coding.rsplit(',').next().unwrap_or_default().trim();
            return Ok(if last.eq_ignore_ascii_case("chunked") {
                Self::Chunked(Chunked::default())
            } else {
                Self::Eof
            });
        }
        let mut length = None;
        for value in values(head, "content-length") {
            let parsed: u64 = value
                .trim()
                .parse()
                .map_err(|_| Failure::new("Parse Error: Invalid character in Content-Length"))?;
            if length.is_some_and(|known| known != parsed) {
                return Err(Failure::new("Parse Error: Duplicate Content-Length"));
            }
            length = Some(parsed);
        }
        Ok(length.map_or(Self::Eof, |n| {
            if n == 0 { Self::Empty } else { Self::Length(n) }
        }))
    }

    /// Feed raw bytes; whether the body is now complete.
    fn feed(&mut self, bytes: &[u8], out: &mut Vec<u8>) -> Result<bool, Failure> {
        match self {
            Self::Empty => Ok(true),
            Self::Eof => {
                out.extend_from_slice(bytes);
                Ok(false)
            }
            Self::Length(left) => {
                let take = bytes
                    .len()
                    .min(usize::try_from(*left).unwrap_or(usize::MAX));
                out.extend_from_slice(&bytes[..take]);
                *left -= take as u64;
                Ok(*left == 0)
            }
            Self::Chunked(chunked) => {
                chunked.feed(bytes, out)?;
                Ok(chunked.state == ChunkState::Done)
            }
        }
    }

    /// Whether the end of the connection ends the body cleanly.
    fn complete_at_eof(&self) -> bool {
        matches!(self, Self::Empty | Self::Eof)
    }
}

fn streamable(status: u16, headers: &IndexMap<String, HeaderValue>) -> bool {
    !REDIRECT_STATUSES.contains(&status)
        && is_event_stream(first_value(headers, "content-type"))
        && IDENTITY_ENCODINGS.contains(
            &first_value(headers, "content-encoding")
                .unwrap_or("")
                .trim()
                .to_lowercase()
                .as_str(),
        )
}

async fn read_some(io: &mut Box<dyn Io>, buffer: &mut Vec<u8>) -> std::io::Result<usize> {
    let mut chunk = vec![0; READ_CHUNK];
    let read = io.read(&mut chunk).await?;
    buffer.extend_from_slice(&chunk[..read]);
    Ok(read)
}

/// The request's own `Connection: close` ends the socket with the exchange.
fn asks_close(hop: &Hop<'_>) -> bool {
    hop.headers.iter().any(|(key, value)| {
        key.eq_ignore_ascii_case("connection")
            && match value {
                HeaderValue::One(one) => says_close(one),
                HeaderValue::Many(many) => many.iter().any(|v| says_close(v)),
            }
    })
}

fn says_close(value: &str) -> bool {
    value
        .split(',')
        .any(|token| token.trim().eq_ignore_ascii_case("close"))
}

/// Dial, write, and read up to the final head. Returns the connection and the bytes after it.
async fn exchange_head(
    hop: &Hop<'_>,
    wire: &[u8],
) -> Result<(Box<dyn Io>, Head, Vec<u8>), Failure> {
    // A parked socket the server has since closed answers nothing; the request then goes on a
    // fresh one, as Node's agent would have dropped the closed socket before reusing it.
    if let Some(io) = hop.pool.and_then(|pool| pool.take(hop.url)) {
        match exchange_on(io, wire).await {
            Err((_, true)) => {}
            settled => return settled.map_err(|(failure, _)| failure),
        }
    }
    let socket = dial(hop.url).await?;
    let io: Box<dyn Io> = if hop.url.scheme() == HTTPS_SCHEME {
        handshake(socket, hop.url, hop.tls).await?
    } else {
        Box::new(socket)
    };
    exchange_on(io, wire).await.map_err(|(failure, _)| failure)
}

/// Write the request and read up to the final head; a failure says whether nothing came back.
async fn exchange_on(
    mut io: Box<dyn Io>,
    wire: &[u8],
) -> Result<(Box<dyn Io>, Head, Vec<u8>), (Failure, bool)> {
    let write = async {
        io.write_all(wire).await?;
        io.flush().await
    };
    // A server may answer and close before reading the whole request; the answer still counts.
    let wrote = write.await;
    let mut buffer = Vec::new();
    let mut answered = false;
    loop {
        if let Some((head, used)) = parse_head(&buffer).map_err(|f| (f, false))? {
            buffer.drain(..used);
            // 1xx heads are informational; `101` is final but has no body Node would read.
            if (100..200).contains(&head.status) && head.status != 101 {
                continue;
            }
            return Ok((io, head, buffer));
        }
        match read_some(&mut io, &mut buffer).await {
            Ok(0) | Err(_) if buffer.is_empty() => {
                let failure = match wrote {
                    Err(error) if error.kind() != std::io::ErrorKind::BrokenPipe => {
                        Failure::new(format!("write {error}"))
                    }
                    _ => Failure::new(HANG_UP_MESSAGE),
                };
                return Err((failure, !answered));
            }
            Ok(0) | Err(_) => return Err((Failure::new(HANG_UP_MESSAGE), false)),
            Ok(_) => answered = true,
        }
    }
}

/// Perform one hop. A stream that is cut short settles with what arrived.
pub async fn send<'s, 'd>(
    hop: &Hop<'_>,
    limits: &Limits<'_>,
    stream: Option<&'s mut (dyn HttpStreamSink + 'd)>,
) -> Result<RawResponse, Failure> {
    let wire = request_bytes(hop)?;
    let (mut io, head, mut leftover) = limits.guard(true, exchange_head(hop, &wire)).await?;
    let headers = node_headers(&head.headers);
    let set_cookies = match headers.get("set-cookie") {
        Some(HeaderValue::Many(list)) => list.clone(),
        _ => Vec::new(),
    };
    let location = first_value(&headers, "location").map(str::to_owned);
    let mut live = match stream {
        Some(sink) if streamable(head.status, &headers) => {
            // The exchange budget covered a body that was going to end; this one is not.
            sink.open(HttpStreamOpen {
                status_code: head.status,
                status_message: head.reason.clone(),
                headers: headers.clone(),
                set_cookies: set_cookies.clone(),
                headers_ms: limits.started.elapsed().as_secs_f64() * 1e3,
            });
            Some((SseParser::new(), sink))
        }
        _ => None,
    };
    let mut framing = Framing::of(hop.method, &head)?;
    let mut body = Vec::new();
    let mut received: u64 = 0;
    let mut cut_short = None;
    let mut fresh = std::mem::take(&mut leftover);
    let mut reusable = false;
    loop {
        if !fresh.is_empty() || matches!(framing, Framing::Empty) {
            let before = body.len();
            let complete = framing.feed(&fresh, &mut body)?;
            fresh.clear();
            if let Some((parser, sink)) = live.as_mut() {
                let piece = &body[before..];
                if !piece.is_empty() {
                    received += piece.len() as u64;
                    sink.frames(parser.push(piece, now_ms()), received);
                }
            }
            if complete {
                reusable = head.persistent && head.status != 101 && !asks_close(hop);
                break;
            }
        }
        let read = limits.guard(live.is_none(), async {
            read_some(&mut io, &mut fresh)
                .await
                .map_err(|_| Failure::new(PEER_RESET_MESSAGE))
        });
        match read.await {
            Ok(0) if framing.complete_at_eof() => break,
            Ok(0) if live.is_none() => return Err(Failure::new(PEER_RESET_MESSAGE)),
            Ok(0) => {
                cut_short = Some(PEER_RESET_REASON.to_owned());
                break;
            }
            Ok(_) => {}
            Err(failure) if live.is_some() => {
                let reason = if failure.message == PEER_RESET_MESSAGE {
                    PEER_RESET_REASON.to_owned()
                } else {
                    failure.message
                };
                cut_short = Some(reason);
                break;
            }
            Err(failure) => return Err(failure),
        }
    }
    if let Some((parser, sink)) = live.as_mut() {
        sink.frames(parser.end(now_ms()), received);
    }
    if let Some(pool) = hop.pool.filter(|_| reusable) {
        pool.put(hop.url, io, first_value(&headers, "keep-alive"));
    }
    Ok(RawResponse {
        status: head.status,
        status_message: head.reason,
        headers,
        set_cookies,
        location,
        buffer: body,
        cut_short,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunked_bodies_survive_any_split() {
        let raw = b"5;ext=1\r\nhello\r\n6\r\n world\r\n0\r\nX-T: 1\r\n\r\n";
        for split in 0..raw.len() {
            let mut chunked = Chunked::default();
            let mut out = Vec::new();
            chunked.feed(&raw[..split], &mut out).unwrap();
            chunked.feed(&raw[split..], &mut out).unwrap();
            assert_eq!(out, b"hello world");
            assert!(chunked.state == ChunkState::Done);
        }
    }

    #[test]
    fn chunked_word_matching_follows_node() {
        assert!(names_chunked("Chunked"));
        assert!(names_chunked("gzip, chunked"));
        assert!(!names_chunked("chunkedx"));
        assert!(!names_chunked("gzip"));
    }

    #[test]
    fn header_values_are_latin1() {
        assert_eq!(header_bytes("café"), Some(vec![b'c', b'a', b'f', 0xe9]));
        assert_eq!(header_bytes("a\nb"), None);
        assert_eq!(header_bytes("✓"), None);
    }
}
