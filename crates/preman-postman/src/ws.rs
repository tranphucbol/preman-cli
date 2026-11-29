//! The part of Node's global `WebSocket` (undici) that `session.ts` uses: a client over plain TCP
//! that sends text, reads text messages (fragmented or `permessage-deflate`d), answers pings, and
//! fails the connection where undici would fire `error`.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use flate2::{Decompress, FlushDecompress, Status};
use sha1::{Digest, Sha1};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use url::Url;

const ACCEPT_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const DEFLATE_EXTENSION: &str = "permessage-deflate";
const DEFLATE_TAIL: [u8; 4] = [0x00, 0x00, 0xff, 0xff];
const OP_CONTINUATION: u8 = 0x0;
const OP_TEXT: u8 = 0x1;
const OP_BINARY: u8 = 0x2;
const OP_CLOSE: u8 = 0x8;
const OP_PING: u8 = 0x9;
const OP_PONG: u8 = 0xa;
const MAX_CONTROL_PAYLOAD: usize = 125;
const READ_CHUNK: usize = 16 * 1024;

/// Why the connection failed: undici's `error` event. The text is only for tests.
#[derive(Debug, PartialEq, Eq)]
pub struct Failed(pub String);

fn failed<T>(why: &str) -> Result<T, Failed> {
    Err(Failed(why.to_owned()))
}

/// `new WebSocket(url)`'s synchronous checks: the URL it would dial, or the `SyntaxError` text.
pub fn websocket_url(text: &str) -> Result<Url, String> {
    let mut url = Url::parse(text).map_err(|_| "TypeError: Invalid URL".to_owned())?;
    let scheme = match url.scheme() {
        "http" | "ws" => "ws",
        "https" | "wss" => "wss",
        other => return Err(format!("Expected a ws: or wss: protocol, got {other}:")),
    };
    if url.fragment().is_some() {
        return Err("Got fragment".to_owned());
    }
    // INFALLIBLE: http(s) and ws(s) are all special schemes, so swapping between them succeeds.
    let _ = url.set_scheme(scheme);
    Ok(url)
}

pub struct WebSocket {
    io: TcpStream,
    buffer: Vec<u8>,
    inflate: Option<Decompress>,
    message: Option<(u8, bool, Vec<u8>)>,
}

impl WebSocket {
    /// Dial and upgrade with the request undici writes. `wss:` is not supported: Postman's
    /// debugger listens on plain loopback.
    pub async fn connect(url: &Url) -> Result<Self, Failed> {
        if url.scheme() != "ws" {
            return failed("only ws: is supported");
        }
        let host = url.host_str().unwrap_or_default();
        let port = url.port_or_known_default().unwrap_or(80);
        let Ok(io) = TcpStream::connect((host.trim_matches(['[', ']']), port)).await else {
            return failed("connect");
        };
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(|e| Failed(e.to_string()))?;
        let key = STANDARD.encode(nonce);
        let authority = url
            .port()
            .map_or(host.to_owned(), |p| format!("{host}:{p}"));
        let query = url.query().map(|q| format!("?{q}")).unwrap_or_default();
        let head = format!(
            "GET {}{query} HTTP/1.1\r\nhost: {authority}\r\nconnection: upgrade\r\nupgrade: websocket\r\n\
             sec-websocket-key: {key}\r\nsec-websocket-version: 13\r\n\
             sec-websocket-extensions: permessage-deflate; client_max_window_bits\r\naccept: */*\r\n\
             accept-language: *\r\nsec-fetch-mode: websocket\r\nuser-agent: node\r\npragma: no-cache\r\n\
             cache-control: no-cache\r\naccept-encoding: gzip, deflate\r\n\r\n",
            url.path()
        );
        let mut socket = Self {
            io,
            buffer: Vec::new(),
            inflate: None,
            message: None,
        };
        socket.write(head.as_bytes()).await?;
        let expected = STANDARD.encode(Sha1::digest(format!("{key}{ACCEPT_GUID}")));
        let deflate = socket.read_upgrade(&expected).await?;
        socket.inflate = deflate.then(|| Decompress::new(false));
        Ok(socket)
    }

    async fn write(&mut self, bytes: &[u8]) -> Result<(), Failed> {
        self.io
            .write_all(bytes)
            .await
            .map_err(|e| Failed(e.to_string()))
    }

    /// Read more bytes; `false` at the end of the stream.
    async fn fill(&mut self) -> Result<bool, Failed> {
        let mut chunk = vec![0u8; READ_CHUNK];
        let n = self.io.read(&mut chunk).await.unwrap_or(0);
        self.buffer.extend_from_slice(&chunk[..n]);
        Ok(n > 0)
    }

    /// The `101` answer, checked as undici checks it; whether `permessage-deflate` was agreed.
    async fn read_upgrade(&mut self, expected: &str) -> Result<bool, Failed> {
        loop {
            let mut headers = [httparse::EMPTY_HEADER; 64];
            let mut response = httparse::Response::new(&mut headers);
            match response.parse(&self.buffer) {
                Ok(httparse::Status::Complete(used)) => {
                    let header = |name: &str| {
                        response
                            .headers
                            .iter()
                            .find(|h| h.name.eq_ignore_ascii_case(name))
                            .map(|h| String::from_utf8_lossy(h.value).to_ascii_lowercase())
                    };
                    let accept = response
                        .headers
                        .iter()
                        .find(|h| h.name.eq_ignore_ascii_case("sec-websocket-accept"))
                        .map(|h| h.value.to_vec());
                    let upgraded = response.code == Some(101)
                        && header("upgrade").as_deref() == Some("websocket")
                        && header("connection").is_some_and(|c| c.contains("upgrade"))
                        && accept.as_deref() == Some(expected.as_bytes());
                    let deflate = header("sec-websocket-extensions")
                        .is_some_and(|e| e.contains(DEFLATE_EXTENSION));
                    self.buffer.drain(..used);
                    return if upgraded {
                        Ok(deflate)
                    } else {
                        failed("upgrade refused")
                    };
                }
                Ok(httparse::Status::Partial) if self.fill().await? => {}
                _ => return failed("no upgrade"),
            }
        }
    }

    async fn frame(&mut self, opcode: u8, payload: &[u8]) -> Result<(), Failed> {
        let mut out = vec![0x80 | opcode];
        match payload.len() {
            n @ 0..=125 => out.push(0x80 | n as u8),
            n @ 126..=0xffff => {
                out.push(0x80 | 126);
                out.extend_from_slice(&(n as u16).to_be_bytes());
            }
            n => {
                out.push(0x80 | 127);
                out.extend_from_slice(&(n as u64).to_be_bytes());
            }
        }
        let mut mask = [0u8; 4];
        getrandom::fill(&mut mask).map_err(|e| Failed(e.to_string()))?;
        out.extend_from_slice(&mask);
        out.extend(payload.iter().zip(mask.iter().cycle()).map(|(b, m)| b ^ m));
        self.write(&out).await
    }

    pub async fn send_text(&mut self, text: &str) -> Result<(), Failed> {
        self.frame(OP_TEXT, text.as_bytes()).await
    }

    /// `socket.close()`: a close frame with no code, then the socket goes.
    pub async fn close(mut self) {
        let _ = self.frame(OP_CLOSE, &[]).await;
        let _ = self.io.shutdown().await;
    }

    /// Exactly `n` bytes from the stream, or `None` at its end.
    async fn take(&mut self, n: usize) -> Result<Option<Vec<u8>>, Failed> {
        while self.buffer.len() < n {
            if !self.fill().await? {
                return Ok(None);
            }
        }
        Ok(Some(self.buffer.drain(..n).collect()))
    }

    /// The next text message; `None` once the connection is closed by either end.
    pub async fn next_text(&mut self) -> Result<Option<String>, Failed> {
        loop {
            let Some(head) = self.take(2).await? else {
                return Ok(None);
            };
            let (fin, rsv, opcode) = (head[0] & 0x80 != 0, head[0] & 0x70, head[0] & 0x0f);
            if head[1] & 0x80 != 0 {
                return failed("Frame cannot be masked");
            }
            let length = match head[1] & 0x7f {
                126 => self
                    .take(2)
                    .await?
                    .map(|b| u64::from(u16::from_be_bytes([b[0], b[1]]))),
                127 => self
                    .take(8)
                    .await?
                    .map(|b| u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])),
                n => Some(u64::from(n)),
            };
            let Some(length) = length else {
                return Ok(None);
            };
            let control = opcode >= OP_CLOSE;
            let compressed = rsv == 0x40;
            if !matches!(
                opcode,
                OP_CONTINUATION | OP_TEXT | OP_BINARY | OP_CLOSE | OP_PING | OP_PONG
            ) {
                return failed("Invalid opcode received");
            }
            if (rsv != 0 && !compressed)
                || (compressed && (self.inflate.is_none() || control || opcode == OP_CONTINUATION))
                || (control && (!fin || length > MAX_CONTROL_PAYLOAD as u64))
            {
                return failed("Invalid frame header");
            }
            let size = usize::try_from(length).map_err(|e| Failed(e.to_string()))?;
            let Some(payload) = self.take(size).await? else {
                return Ok(None);
            };
            match opcode {
                OP_CLOSE => return Ok(None),
                OP_PING => self.frame(OP_PONG, &payload).await?,
                OP_PONG => {}
                OP_CONTINUATION => match self.message.as_mut() {
                    Some((_, _, data)) => data.extend_from_slice(&payload),
                    None => return failed("Unexpected continuation frame"),
                },
                _ if self.message.is_some() => return failed("Expected continuation frame"),
                _ => self.message = Some((opcode, compressed, payload)),
            }
            if fin
                && !control
                && let Some((kind, deflated, data)) = self.message.take()
            {
                let data = if deflated { self.inflated(data)? } else { data };
                if kind == OP_TEXT {
                    return String::from_utf8(data)
                        .map(Some)
                        .map_err(|_| Failed("Invalid UTF-8".to_owned()));
                }
            }
        }
    }

    fn inflated(&mut self, mut data: Vec<u8>) -> Result<Vec<u8>, Failed> {
        let Some(inflate) = self.inflate.as_mut() else {
            return failed("not negotiated");
        };
        data.extend_from_slice(&DEFLATE_TAIL);
        let mut out = Vec::new();
        let start = inflate.total_in();
        let consumed = |inflate: &Decompress| {
            usize::try_from(inflate.total_in() - start).unwrap_or(data.len())
        };
        loop {
            let before = (inflate.total_in(), out.len());
            out.reserve(READ_CHUNK);
            let rest = &data[consumed(inflate).min(data.len())..];
            let status = inflate
                .decompress_vec(rest, &mut out, FlushDecompress::Sync)
                .map_err(|e| Failed(e.to_string()))?;
            let drained = consumed(inflate) >= data.len() && out.len() < out.capacity();
            if status == Status::StreamEnd || drained {
                return Ok(out);
            }
            if (inflate.total_in(), out.len()) == before {
                return failed("inflate stalled");
            }
        }
    }
}
