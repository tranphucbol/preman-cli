//! The HTTP/2 connection a unary call runs on, opened the way grpc-js's pick-first subchannel
//! opens one: DNS, an optional HTTP CONNECT proxy (`grpc_proxy`, ADR-012), TLS with h2 ALPN from
//! preman-tls-rustls, then the h2 handshake. Failures carry grpc-js's status text.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use base64::Engine;
use bytes::Bytes;
use hyper::client::conn::http2::{Builder, SendRequest};
use hyper_util::rt::{TokioExecutor, TokioIo};
use preman_tls::certs::TlsCertOptions;
use preman_tls::config::{NodeTlsError, client_config};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc::Receiver;

use crate::client::status::{Status, UNAVAILABLE};

/// One open HTTP/2 connection; clones share it.
pub type Sender = SendRequest<Message>;

/// A request body of unknown length: hyper writes `content-length` for a body whose size it
/// knows, and grpc-js never sends one.
pub struct Message(Source);

enum Source {
    /// A unary call's one framed message.
    Once(Option<Bytes>),
    /// A stream's framed messages as they are queued; the request half-closes when the sending
    /// side drops, and `None` once it has.
    Channel(Option<Receiver<Bytes>>),
}

impl Message {
    pub fn new(bytes: Bytes) -> Self {
        Self(Source::Once(Some(bytes)))
    }

    /// One data frame per framed message the receiver yields, then end of stream.
    pub fn channel(frames: Receiver<Bytes>) -> Self {
        Self(Source::Channel(Some(frames)))
    }
}

impl hyper::body::Body for Message {
    type Data = Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<hyper::body::Frame<Bytes>, Self::Error>>> {
        use std::task::Poll;
        match &mut self.0 {
            Source::Once(bytes) => {
                Poll::Ready(bytes.take().map(|b| Ok(hyper::body::Frame::data(b))))
            }
            Source::Channel(None) => Poll::Ready(None),
            Source::Channel(Some(frames)) => match frames.poll_recv(cx) {
                Poll::Ready(Some(b)) => Poll::Ready(Some(Ok(hyper::body::Frame::data(b)))),
                Poll::Ready(None) => {
                    self.0 = Source::Channel(None);
                    Poll::Ready(None)
                }
                Poll::Pending => Poll::Pending,
            },
        }
    }

    fn is_end_stream(&self) -> bool {
        match &self.0 {
            Source::Once(bytes) => bytes.is_none(),
            Source::Channel(frames) => frames.is_none(),
        }
    }
}

const ALPN_H2: &[u8] = b"h2";
const PROXY_ENV: [&str; 3] = ["grpc_proxy", "https_proxy", "http_proxy"];
const NO_PROXY_ENV: [&str; 2] = ["no_grpc_proxy", "no_proxy"];
const PROXY_SCHEME: &str = "http";
const PROXY_DEFAULT_PORT: u16 = 80;
const HEAD_END: &[u8] = b"\r\n\r\n";
const TLS_DISCONNECT: &str =
    "Error: Client network socket disconnected before secure TLS connection was established";
/// What grpc-js prints for a proxy that refused: its promise rejects with nothing.
const PROXY_FAILURE: &str = "undefined";

trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

/// The proxy `getProxyInfo` reads from the environment.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Proxy {
    host: String,
    port: u16,
    creds: Option<String>,
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// `decodeURIComponent`, or the text as is where it would throw.
fn decode_component(text: &str) -> String {
    url::form_urlencoded::parse(format!("x={}", text.replace('+', "%2B")).as_bytes())
        .next()
        .map_or_else(|| text.to_owned(), |(_, v)| v.into_owned())
}

fn proxy_from_env() -> Option<Proxy> {
    let raw = PROXY_ENV.iter().find_map(|name| env(name))?;
    let url = url::Url::parse(&raw).ok()?;
    if url.scheme() != PROXY_SCHEME {
        return None;
    }
    let creds = match (url.username(), url.password()) {
        ("", _) => None,
        (user, Some(password)) => Some(decode_component(&format!("{user}:{password}"))),
        (user, None) => Some(user.to_owned()),
    };
    let host = url.host_str()?.to_owned();
    Some(Proxy {
        host,
        port: url.port().unwrap_or(PROXY_DEFAULT_PORT),
        creds,
    })
}

/// `ipToInt`, in the int32 arithmetic it runs in.
fn ip_to_int(ip: &Ipv4Addr) -> i32 {
    ip.octets().iter().fold(0i32, |acc, &o| {
        acc.wrapping_shl(8).wrapping_add(i32::from(o))
    })
}

/// `hostMatchesNoProxyList`: a CIDR holding the IPv4 host, or a suffix of the host.
fn bypasses_proxy(host: &str) -> bool {
    let Some(list) = NO_PROXY_ENV.iter().find_map(|name| env(name)) else {
        return false;
    };
    let host_ip = host.parse::<Ipv4Addr>().ok();
    list.split(',').any(|entry| {
        let cidr = entry.split_once('/').and_then(|(ip, prefix)| {
            let prefix = prefix.parse::<u32>().ok().filter(|p| *p <= 32)?;
            Some((ip.parse::<Ipv4Addr>().ok()?, prefix))
        });
        if let (Some(host_ip), Some((ip, prefix))) = (host_ip, cidr) {
            let mask = (-1i32).wrapping_shl(32 - prefix);
            if ip_to_int(&host_ip) & mask == ip_to_int(&ip) & mask {
                return true;
            }
        }
        host.ends_with(entry)
    })
}

/// `connect ECONNREFUSED ip:port`, as Node words a socket that could not be opened.
fn connect_error(error: &std::io::Error, addr: SocketAddr) -> String {
    use std::io::ErrorKind;
    let code = match error.kind() {
        ErrorKind::ConnectionRefused => "ECONNREFUSED",
        ErrorKind::ConnectionReset => "ECONNRESET",
        ErrorKind::TimedOut => "ETIMEDOUT",
        ErrorKind::HostUnreachable => "EHOSTUNREACH",
        ErrorKind::NetworkUnreachable => "ENETUNREACH",
        ErrorKind::AddrNotAvailable => "EADDRNOTAVAIL",
        _ => return format!("Error: connect {error}"),
    };
    format!("Error: connect {code} {}:{}", addr.ip(), addr.port())
}

/// `${error}` of a TLS failure: Node prefixes its own `ERR_` codes.
fn tls_error(error: &std::io::Error) -> String {
    let rustls = error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<rustls::Error>());
    match rustls.map(|e| (e, NodeTlsError::of(e))) {
        Some((_, Some(node))) if node.code.starts_with("ERR_") => {
            format!("Error [{}]: {}", node.code, node.message)
        }
        Some((_, Some(node))) => format!("Error: {}", node.message),
        Some((other, None)) => format!("Error: {other}"),
        None if error.kind() == std::io::ErrorKind::UnexpectedEof => TLS_DISCONNECT.to_owned(),
        None => format!("Error: {error}"),
    }
}

/// `getProxiedConnection`'s CONNECT; `Err` is grpc-js's empty rejection.
async fn tunnel(socket: &mut TcpStream, target: &str, creds: Option<&str>) -> Result<(), ()> {
    let mut head = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
    if let Some(creds) = creds {
        let encoded = base64::engine::general_purpose::STANDARD.encode(creds);
        head.push_str(&format!("Proxy-Authorization: Basic {encoded}\r\n"));
    }
    head.push_str("Connection: keep-alive\r\n\r\n");
    socket.write_all(head.as_bytes()).await.map_err(drop)?;
    // One byte at a time, so nothing of the tunnelled stream is read past the head.
    let mut reply = Vec::new();
    while !reply.ends_with(HEAD_END) {
        reply.push(socket.read_u8().await.map_err(drop)?);
    }
    let line = String::from_utf8_lossy(&reply);
    let code = line.split_whitespace().nth(1);
    if code == Some("200") { Ok(()) } else { Err(()) }
}

async fn open(
    addr: SocketAddr,
    proxy_target: Option<(&str, Option<&str>)>,
    tls: Option<(&rustls::ClientConfig, &str)>,
) -> Result<Sender, String> {
    let mut socket = TcpStream::connect(addr)
        .await
        .map_err(|e| connect_error(&e, addr))?;
    let _ = socket.set_nodelay(true);
    if let Some((target, creds)) = proxy_target {
        tunnel(&mut socket, target, creds)
            .await
            .map_err(|()| PROXY_FAILURE.to_owned())?;
    }
    let io: Box<dyn Io> = match tls {
        None => Box::new(socket),
        Some((config, host)) => {
            let name = rustls_pki_types::ServerName::try_from(host.to_owned())
                .map_err(|e| format!("Error: {e}"))?;
            let connector = tokio_rustls::TlsConnector::from(Arc::new(config.clone()));
            Box::new(
                connector
                    .connect(name, socket)
                    .await
                    .map_err(|e| tls_error(&e))?,
            )
        }
    };
    let (sender, connection) = Builder::new(TokioExecutor::new())
        .handshake(TokioIo::new(io))
        .await
        .map_err(|e| format!("Error: {e}"))?;
    tokio::spawn(connection);
    Ok(sender)
}

fn unavailable(details: String) -> Status {
    Status::new(UNAVAILABLE, details)
}

/// `host` and `port` of a bare authority, as target.ts's `parseAuthority` splits one.
fn split_authority(authority: &str) -> (&str, Option<&str>) {
    if let Some(end) = authority.find(']').filter(|_| authority.starts_with('[')) {
        return (&authority[..=end], authority[end + 1..].strip_prefix(':'));
    }
    match authority.rfind(':') {
        Some(at) => (&authority[..at], Some(&authority[at + 1..])),
        None => (authority, None),
    }
}

/// A connection to `authority`, or the status grpc-js fails the call with when it gets none:
/// `Name resolution failed ...` or `No connection established. Last error: ...`.
pub async fn connect(authority: &str, tls: bool, certs: &TlsCertOptions) -> Result<Sender, Status> {
    let resolution =
        |target: &str| unavailable(format!("Name resolution failed for target dns:{target}"));
    let (host, port) = split_authority(authority);
    let host = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_owned();
    let port = port.and_then(|p| p.parse::<u16>().ok());
    let Some(port) = port.filter(|_| !host.is_empty()) else {
        return Err(resolution(authority));
    };
    let proxy = proxy_from_env().filter(|_| !bypasses_proxy(&host));
    let (dial_host, dial_port) = match &proxy {
        Some(proxy) => (
            proxy.host.trim_start_matches('[').trim_end_matches(']'),
            proxy.port,
        ),
        None => (host.as_str(), port),
    };
    let addrs: Vec<SocketAddr> = match tokio::net::lookup_host((dial_host, dial_port)).await {
        Ok(addrs) => addrs.collect(),
        Err(_) => Vec::new(),
    };
    if addrs.is_empty() {
        let target = match &proxy {
            Some(proxy) => format!("{}:{}", proxy.host, proxy.port),
            None => authority.to_owned(),
        };
        return Err(resolution(&target));
    }
    let config = if tls {
        Some(client_config(certs, &[ALPN_H2]).map_err(|e| unavailable(format!("Error: {e}")))?)
    } else {
        None
    };
    let connect_target = format!("{host}:{port}");
    let proxy_target = proxy
        .as_ref()
        .map(|p| (connect_target.as_str(), p.creds.as_deref()));
    let mut last_error = String::new();
    for addr in addrs {
        let tls = config.as_ref().map(|c| (c, host.as_str()));
        match open(addr, proxy_target, tls).await {
            Ok(sender) => return Ok(sender),
            Err(error) => last_error = error,
        }
    }
    Err(unavailable(format!(
        "No connection established. Last error: {last_error}. Resolution note: "
    )))
}

#[cfg(test)]
#[expect(
    non_snake_case,
    reason = "tests are named givenX_whenY_thenZ (AGENTS.md)"
)]
mod tests {
    use super::*;

    #[test]
    fn givenIpv4_whenFolded_thenInt32LikeIpToInt() {
        assert_eq!(ip_to_int(&Ipv4Addr::new(10, 0, 0, 1)), 167_772_161);
        assert_eq!(ip_to_int(&Ipv4Addr::new(192, 168, 1, 1)), -1_062_731_519);
    }

    #[test]
    fn givenEscapedUserinfo_whenDecoded_thenDecodeUriComponent() {
        assert_eq!(decode_component("a%40b:p%3Aw+d"), "a@b:p:w+d");
    }
}
