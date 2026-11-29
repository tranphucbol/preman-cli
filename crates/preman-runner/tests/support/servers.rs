//! The servers the TypeScript recorder runs, rebuilt in Rust: `startHttpServer` from
//! `test/helpers.ts` (with Node's own response headers), the event-stream server, and the gRPC
//! echo handler from `test/e2e.test.ts` on tonic.

use std::convert::Infallible;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::task::{Context, Poll};

use bytes::{Buf, BufMut};
use core_grpc_rs::port::schema::{ResolveMethodOptions, resolve_method};
use core_protobuf_rs::{Method, deserialize, serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tonic::codec::{Codec, DecodeBuf, Decoder, EncodeBuf, Encoder};
use tonic::codegen::{BoxFuture, Service, http};
use tonic::server::{NamedService, UnaryService};

use super::Failure;

const TOKEN: &str = "jwt-123";
const COOKIE: &str = "sid";
const COOKIE_VALUE: &str = "session-abc";
/// Normalised away on both sides; Node sends the real time.
const DATE: &str = "Thu, 01 Jan 2026 00:00:00 GMT";
const STREAM_FRAMES: [&str; 3] = ["{\"delta\":\"Hel\"}", "{\"delta\":\"lo\"}", "[DONE]"];
const ECHO_SERVICE: &str = "test.echo.EchoService";
const EXCHANGE_SERVICE: &str = "pe.aev2.ExchangeService";

/// One response, as `sendJson` and the redirects write it.
struct Reply {
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        302 => "Found",
        303 => "See Other",
        307 => "Temporary Redirect",
        401 => "Unauthorized",
        _ => "Not Found",
    }
}

fn json_reply(status: u16, payload: &Value, extra: Vec<(&'static str, String)>) -> Reply {
    let mut headers = vec![("content-type", "application/json".to_owned())];
    headers.extend(extra);
    Reply {
        status,
        headers,
        body: payload.to_string().into_bytes(),
    }
}

fn redirect(status: u16, location: String) -> Reply {
    Reply {
        status,
        headers: vec![("location", location)],
        body: Vec::new(),
    }
}

/// `Object.fromEntries(url.searchParams)`: decoded, the last value of a repeated key wins.
fn query_object(query: &str) -> Value {
    let mut out = serde_json::Map::new();
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        out.insert(key.into_owned(), Value::String(value.into_owned()));
    }
    Value::Object(out)
}

fn route(method: &str, target: &str, headers: &[(String, String)], body: &str) -> Reply {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let header = |name: &str| {
        headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    let cookies = header("cookie").unwrap_or("");
    let bearer = format!("Bearer {TOKEN}");
    match path {
        "/login" => json_reply(
            200,
            &json!({ "reason_code": "SUCCESSFUL", "data": { "token": TOKEN } }),
            vec![
                ("set-cookie", format!("{COOKIE}=; Path=/legacy; Max-Age=0")),
                (
                    "set-cookie",
                    format!("{COOKIE}={COOKIE_VALUE}; Path=/; HttpOnly"),
                ),
            ],
        ),
        "/profile" if header("authorization") != Some(bearer.as_str()) => json_reply(
            401,
            &json!({ "return_code": "UNAUTHENTICATED", "message": "bad token" }),
            vec![],
        ),
        "/profile" => json_reply(
            200,
            &json!({ "return_code": "OK", "query": query_object(query), "cookie": cookies, "body": body }),
            vec![],
        ),
        "/boom" => json_reply(
            401,
            &json!({ "return_code": "UNAUTHENTICATED", "message": "denied" }),
            vec![],
        ),
        "/echo" => json_reply(
            200,
            &json!({ "method": method, "query": query_object(query), "body": body, "cookie": cookies }),
            vec![],
        ),
        "/redirect-echo" => redirect(303, "/echo?redirected=true".to_owned()),
        "/redirect-preserve" => redirect(307, "/echo?redirected=true".to_owned()),
        "/gzip" => {
            let mut encoder =
                flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            let payload = json!({ "return_code": "OK", "squeezed": true }).to_string();
            let _ = encoder.write_all(payload.as_bytes());
            Reply {
                status: 200,
                headers: vec![
                    ("content-type", "application/json".to_owned()),
                    ("content-encoding", "gzip".to_owned()),
                ],
                body: encoder.finish().unwrap_or_default(),
            }
        }
        loop_path if loop_path.starts_with("/loop") => {
            redirect(302, format!("/loop{}", loop_path.encode_utf16().count()))
        }
        other => json_reply(
            404,
            &json!({ "return_code": "NOT_FOUND", "message": format!("no route for {other}") }),
            vec![],
        ),
    }
}

/// What Node adds after the handler's own headers when `writeHead` runs before the body is known.
fn head(status: u16, headers: &[(&str, String)]) -> String {
    let mut out = format!("HTTP/1.1 {status} {}\r\n", reason(status));
    for (key, value) in headers {
        out.push_str(&format!("{key}: {value}\r\n"));
    }
    out.push_str(&format!(
        "Date: {DATE}\r\nConnection: keep-alive\r\nKeep-Alive: timeout=5\r\nTransfer-Encoding: chunked\r\n\r\n"
    ));
    out
}

fn chunk(data: &[u8]) -> Vec<u8> {
    let mut out = format!("{:x}\r\n", data.len()).into_bytes();
    out.extend_from_slice(data);
    out.extend_from_slice(b"\r\n");
    out
}

struct Request {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

async fn read_request(reader: &mut BufReader<TcpStream>) -> Option<Request> {
    let mut line = String::new();
    if reader.read_line(&mut line).await.ok()? == 0 {
        return None;
    }
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_owned();
    let target = parts.next()?.to_owned();
    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).await.ok()?;
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        let (key, value) = line.split_once(':')?;
        headers.push((key.trim().to_ascii_lowercase(), value.trim().to_owned()));
    }
    let header = |name: &str| {
        headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    };
    let mut body = Vec::new();
    if let Some(length) = header("content-length").and_then(|v| v.parse::<usize>().ok()) {
        body.resize(length, 0);
        reader.read_exact(&mut body).await.ok()?;
    } else if header("transfer-encoding").is_some_and(|v| v.contains("chunked")) {
        loop {
            let mut size = String::new();
            reader.read_line(&mut size).await.ok()?;
            let size = usize::from_str_radix(size.trim(), 16).ok()?;
            let mut piece = vec![0; size + 2];
            reader.read_exact(&mut piece).await.ok()?;
            if size == 0 {
                break;
            }
            body.extend_from_slice(&piece[..size]);
        }
    }
    Some(Request {
        method,
        target,
        headers,
        body,
    })
}

async fn serve_routes(stream: TcpStream) {
    let mut reader = BufReader::new(stream);
    while let Some(request) = read_request(&mut reader).await {
        let body = String::from_utf8_lossy(&request.body).into_owned();
        let reply = route(&request.method, &request.target, &request.headers, &body);
        let mut bytes = head(reply.status, &reply.headers).into_bytes();
        if !reply.body.is_empty() {
            bytes.extend(chunk(&reply.body));
        }
        bytes.extend_from_slice(b"0\r\n\r\n");
        if reader.get_mut().write_all(&bytes).await.is_err() {
            return;
        }
        let closing = request
            .headers
            .iter()
            .any(|(key, value)| key == "connection" && value.eq_ignore_ascii_case("close"));
        if closing {
            return;
        }
    }
}

async fn serve_stream(stream: TcpStream) {
    let mut reader = BufReader::new(stream);
    if read_request(&mut reader).await.is_none() {
        return;
    }
    let mut bytes = head(200, &[("content-type", "text/event-stream".to_owned())]).into_bytes();
    for data in STREAM_FRAMES {
        bytes.extend(chunk(format!("event: delta\ndata: {data}\n\n").as_bytes()));
    }
    bytes.extend_from_slice(b"0\r\n\r\n");
    let _ = reader.get_mut().write_all(&bytes).await;
}

async fn listen<F, Fut>(serve: F) -> Result<String, Failure>
where
    F: Fn(TcpStream) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let origin = format!("http://{}", listener.local_addr()?);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(serve(stream));
        }
    });
    Ok(origin)
}

/// `startHttpServer()`: its `origin`.
pub async fn start_http() -> Result<String, Failure> {
    listen(serve_routes).await
}

/// The recorder's event-stream server: three `delta` frames, then the end.
pub async fn start_stream() -> Result<String, Failure> {
    listen(serve_stream).await
}

#[derive(Default, Clone)]
struct Raw;

impl Encoder for Raw {
    type Item = Vec<u8>;
    type Error = tonic::Status;
    fn encode(&mut self, item: Vec<u8>, dst: &mut EncodeBuf<'_>) -> Result<(), tonic::Status> {
        dst.put_slice(&item);
        Ok(())
    }
}

impl Decoder for Raw {
    type Item = Vec<u8>;
    type Error = tonic::Status;
    fn decode(&mut self, src: &mut DecodeBuf<'_>) -> Result<Option<Vec<u8>>, tonic::Status> {
        Ok(Some(src.copy_to_bytes(src.remaining()).to_vec()))
    }
}

impl Codec for Raw {
    type Encode = Vec<u8>;
    type Decode = Vec<u8>;
    type Encoder = Raw;
    type Decoder = Raw;
    fn encoder(&mut self) -> Raw {
        Raw
    }
    fn decoder(&mut self) -> Raw {
        Raw
    }
}

/// The `echo` handler of `test/e2e.test.ts`.
#[derive(Clone)]
struct Echo(Arc<Method>);

impl UnaryService<Vec<u8>> for Echo {
    type Response = Vec<u8>;
    type Future = BoxFuture<tonic::Response<Vec<u8>>, tonic::Status>;

    fn call(&mut self, request: tonic::Request<Vec<u8>>) -> Self::Future {
        let method = self.0.clone();
        Box::pin(async move {
            let body = deserialize(&method.input, request.get_ref(), true)
                .map_err(tonic::Status::internal)?;
            let reply = match body["mode"].as_str() {
                Some("TRANSPORT_FAIL") => {
                    let mut trailers = tonic::metadata::MetadataMap::new();
                    trailers.insert(
                        "x-handled-by",
                        tonic::metadata::MetadataValue::from_static("test-server"),
                    );
                    return Err(tonic::Status::with_metadata(
                        tonic::Code::Internal,
                        "handler exploded",
                        trailers,
                    ));
                }
                Some("BUSINESS_FAIL") => json!({
                    "return_code": "INVALID_ARGUMENT",
                    "message": "amount is not allowed",
                    "trans_id": body["trans_id"],
                }),
                _ => json!({
                    "return_code": "OK",
                    "message": "done",
                    "echoed": body["text"],
                    "amount": body["amount"],
                    "trans_id": body["trans_id"],
                }),
            };
            let bytes = serialize(&method.output, &reply, true).map_err(tonic::Status::internal)?;
            Ok(tonic::Response::new(bytes))
        })
    }
}

#[derive(Clone)]
struct EchoServer(Arc<Method>);

impl NamedService for EchoServer {
    const NAME: &'static str = ECHO_SERVICE;
}

impl Service<http::Request<tonic::body::Body>> for EchoServer {
    type Response = http::Response<tonic::body::Body>;
    type Error = Infallible;
    type Future = BoxFuture<Self::Response, Infallible>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: http::Request<tonic::body::Body>) -> Self::Future {
        let echo = Echo(self.0.clone());
        Box::pin(async move { Ok(tonic::server::Grpc::new(Raw).unary(echo, request).await) })
    }
}

/// grpc-js answers a method it has no handler for with this status; tonic's router would send
/// an empty message, so the service the fixture's `Descriptor Only` calls says it explicitly.
#[derive(Clone)]
struct Unimplemented;

impl NamedService for Unimplemented {
    const NAME: &'static str = EXCHANGE_SERVICE;
}

impl Service<http::Request<tonic::body::Body>> for Unimplemented {
    type Response = http::Response<tonic::body::Body>;
    type Error = Infallible;
    type Future = BoxFuture<Self::Response, Infallible>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: http::Request<tonic::body::Body>) -> Self::Future {
        let path = request.uri().path().to_owned();
        let status = tonic::Status::unimplemented(format!(
            "The server does not implement the method {path}"
        ));
        Box::pin(async move { Ok(status.into_http()) })
    }
}

fn echo_method(ws: &Path) -> Result<Method, Failure> {
    let file = ws.join("postman/collections/payment/Echo.request.yaml");
    let include = ws.join("src/main/proto").to_string_lossy().into_owned();
    let resolved = resolve_method(&ResolveMethodOptions {
        request_file_path: &file.to_string_lossy(),
        schema_location: Some("../../../src/main/proto/echo/echo.proto"),
        method_descriptor: None,
        method_path: "test.echo.EchoService.Echo",
        include_dirs_for: &|_| vec![include.clone()],
        prefer_descriptor: false,
    })
    .map_err(|error| error.message)?;
    Ok(resolved.definition)
}

/// The e2e suite's grpc-js server: `127.0.0.1:<port>`.
pub async fn start_grpc(ws: &Path) -> Result<String, Failure> {
    let method = Arc::new(echo_method(ws)?);
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let authority = listener.local_addr()?.to_string();
    let incoming = tokio_stream::wrappers::TcpListenerStream::new(listener);
    tokio::spawn(
        tonic::transport::Server::builder()
            .add_service(EchoServer(method))
            .add_service(Unimplemented)
            .serve_with_incoming(incoming),
    );
    Ok(authority)
}
