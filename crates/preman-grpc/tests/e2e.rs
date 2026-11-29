//! What `test/e2e.test.ts` proves against a grpc-js server, proven against an in-process tonic
//! server (ADR-028): the `Echo` request of `tests/fixtures/ws` resolved by `resolve_grpc_call`,
//! sent by `GrpcEngine`, and the bytes and headers that reached the server.
#![expect(
    non_snake_case,
    reason = "tests are named givenX_whenY_thenZ (AGENTS.md)"
)]

use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use bytes::{Buf, BufMut};
use preman_errors::PremanError;
use preman_grpc::call::{ResolveGrpcCallOptions, ResolvedGrpcCall, resolve_grpc_call};
use preman_grpc::client::{InvokeResult, SharedChannels};
use preman_grpc::engine::GrpcEngine;
use preman_http::transport::AbortSignal;
use preman_protobuf::{Method, deserialize, serialize};
use preman_tls::certs::TlsCertOptions;
use preman_vars::store::{Scope, VariableStore};
use preman_workspace::collections::RequestEntry;
use serde_json::{Value, json};
use tonic::codec::{Codec, DecodeBuf, Decoder, EncodeBuf, Encoder};
use tonic::codegen::{BoxFuture, Service, http};
use tonic::server::{NamedService, UnaryService};

type Failure = Box<dyn std::error::Error + Send + Sync>;
type Seen = Arc<Mutex<Vec<(http::HeaderMap, Value)>>>;

const SERVICE: &str = "test.echo.EchoService";
const TIMEOUT_MS: u64 = 5000;

fn ws() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/ws")
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Raw message bytes in and out: the test decodes them with the schema itself.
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

/// The handler `test/e2e.test.ts` registers: echo, or fail as `mode` asks.
#[derive(Clone)]
struct Echo {
    method: Arc<Method>,
    seen: Seen,
    headers: http::HeaderMap,
}

impl UnaryService<Vec<u8>> for Echo {
    type Response = Vec<u8>;
    type Future = BoxFuture<tonic::Response<Vec<u8>>, tonic::Status>;

    fn call(&mut self, request: tonic::Request<Vec<u8>>) -> Self::Future {
        let this = self.clone();
        Box::pin(async move {
            let body = deserialize(&this.method.input, request.get_ref(), true)
                .map_err(tonic::Status::internal)?;
            if let Ok(mut seen) = this.seen.lock() {
                seen.push((this.headers.clone(), body.clone()));
            }
            match body["mode"].as_str() {
                Some("TRANSPORT_FAIL") => {
                    let mut trailers = tonic::metadata::MetadataMap::new();
                    trailers.insert(
                        "x-handled-by",
                        tonic::metadata::MetadataValue::from_static("test-server"),
                    );
                    Err(tonic::Status::with_metadata(
                        tonic::Code::Internal,
                        "handler exploded",
                        trailers,
                    ))
                }
                mode => {
                    let return_code = if mode == Some("BUSINESS_FAIL") {
                        "INVALID_ARGUMENT"
                    } else {
                        "OK"
                    };
                    let reply = json!({
                        "return_code": return_code,
                        "message": "pong",
                        "echoed": body["text"],
                        "amount": body["amount"],
                        "trans_id": body["trans_id"],
                    });
                    let bytes = serialize(&this.method.output, &reply, true)
                        .map_err(tonic::Status::internal)?;
                    Ok(tonic::Response::new(bytes))
                }
            }
        })
    }
}

#[derive(Clone)]
struct EchoServer {
    method: Arc<Method>,
    seen: Seen,
}

impl NamedService for EchoServer {
    const NAME: &'static str = SERVICE;
}

impl Service<http::Request<tonic::body::Body>> for EchoServer {
    type Response = http::Response<tonic::body::Body>;
    type Error = Infallible;
    type Future = BoxFuture<Self::Response, Infallible>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: http::Request<tonic::body::Body>) -> Self::Future {
        let echo = Echo {
            method: self.method.clone(),
            seen: self.seen.clone(),
            headers: request.headers().clone(),
        };
        Box::pin(async move { Ok(tonic::server::Grpc::new(Raw).unary(echo, request).await) })
    }
}

async fn start(method: Arc<Method>) -> Result<(u16, Seen), Failure> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let seen = Seen::default();
    let server = EchoServer {
        method,
        seen: seen.clone(),
    };
    let incoming = tokio_stream::wrappers::TcpListenerStream::new(listener);
    tokio::spawn(
        tonic::transport::Server::builder()
            .add_service(server)
            .serve_with_incoming(incoming),
    );
    Ok((port, seen))
}

fn store(port: u16, mode: &str) -> VariableStore {
    VariableStore::new().with_scope(
        Scope::Environment,
        [
            ("grpc_url", format!("127.0.0.1:{port}")),
            ("greeting", "hello".to_owned()),
            ("trans_id", "t-9".to_owned()),
            ("mode", mode.to_owned()),
        ],
    )
}

fn resolve(port: u16, mode: &str) -> Result<ResolvedGrpcCall, Failure> {
    let file = ws().join("postman/collections/payment/Echo.request.yaml");
    let request = preman_yaml::parse::parse(
        &std::fs::read_to_string(&file)?,
        preman_yaml::parse::Mode::Strict,
    )?;
    let entry = RequestEntry {
        file_path: text(&file),
        file: String::new(),
        name: String::new(),
        kind: String::new(),
        order: None,
        collection: String::new(),
        folders: Vec::new(),
        path: String::new(),
        ancestors: Vec::new(),
        label: None,
    };
    let include = text(&ws().join("src/main/proto"));
    let mut generated = |name: &str| -> Result<String, PremanError> { Ok(format!("gen-{name}")) };
    let resolved = resolve_grpc_call(ResolveGrpcCallOptions {
        entry: &entry,
        request: &request,
        store: &store(port, mode),
        workspace_root: &text(&ws()),
        url_override: None,
        tls_override: None,
        include_dirs_for: &|_| vec![include.clone()],
        prefer_descriptor: false,
        dynamic: &mut generated,
    })
    .map_err(|e| e.message)?;
    Ok(resolved)
}

async fn send(engine: &GrpcEngine, mode: &str, port: u16) -> Result<InvokeResult, Failure> {
    let call = resolve(port, mode)?;
    Ok(engine
        .send(&call, TIMEOUT_MS, &TlsCertOptions::default(), None)
        .await?)
}

async fn fixture_method() -> Result<Arc<Method>, Failure> {
    let call = resolve(1, "SUCCEED")?;
    Ok(Arc::new(call.method.definition))
}

#[tokio::test(flavor = "multi_thread")]
async fn givenEchoRequest_whenSent_thenServerSawGrpcJsHeadersAndMessage() -> Result<(), Failure> {
    let (port, seen) = start(fixture_method().await?).await?;
    let result = send(&GrpcEngine::default(), "SUCCEED", port).await?;

    assert!(result.ok, "{result:?}");
    assert_eq!(result.code_name, "OK");
    let response = result.response.ok_or("no response")?;
    assert_eq!(response["return_code"], "OK");
    assert_eq!(response["amount"], "9007199254740993");
    assert_eq!(response["echoed"], "hello gen-$guid");

    let seen = seen.lock().map_err(|_| "poisoned")?.clone();
    let (headers, body) = seen.first().ok_or("server saw nothing")?;
    assert_eq!(
        body,
        &json!({
            "text": "hello gen-$guid",
            "amount": "9007199254740993",
            "trans_id": "t-9",
            "mode": "SUCCEED",
        })
    );
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    assert_eq!(header("user-agent"), Some("grpc-node-js/1.14.4"));
    assert_eq!(header("content-type"), Some("application/grpc"));
    assert_eq!(header("te"), Some("trailers"));
    assert_eq!(header("x-request-id"), Some("gen-$guid"));
    assert_eq!(
        header("grpc-accept-encoding"),
        Some("identity,deflate,gzip")
    );
    let timeout = header("grpc-timeout").ok_or("no grpc-timeout")?;
    let amount: u64 = timeout.trim_end_matches('m').parse()?;
    assert!(timeout.ends_with('m') && amount <= TIMEOUT_MS && amount > TIMEOUT_MS - 1000);
    assert!(headers.get("content-length").is_none());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn givenTransportFail_whenSent_thenInternalWithTrailers() -> Result<(), Failure> {
    let (port, _) = start(fixture_method().await?).await?;
    let result = send(&GrpcEngine::default(), "TRANSPORT_FAIL", port).await?;
    assert!(!result.ok);
    assert_eq!((result.code, result.code_name.as_str()), (13.0, "INTERNAL"));
    assert_eq!(result.message, "handler exploded");
    assert_eq!(
        result.trailers.get("x-handled-by").map(String::as_str),
        Some("test-server")
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn givenBusinessFail_whenSentTwiceOnSharedChannels_thenOkWithReturnCode()
-> Result<(), Failure> {
    let (port, seen) = start(fixture_method().await?).await?;
    let engine = GrpcEngine::new(Arc::new(SharedChannels::default()));
    for _ in 0..2 {
        let result = send(&engine, "BUSINESS_FAIL", port).await?;
        assert!(result.ok);
        let response = result.response.ok_or("no response")?;
        assert_eq!(response["return_code"], "INVALID_ARGUMENT");
    }
    assert_eq!(seen.lock().map_err(|_| "poisoned")?.len(), 2);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn givenAbortedSignal_whenSent_thenCancelledOnClient() -> Result<(), Failure> {
    let (port, _) = start(fixture_method().await?).await?;
    let call = resolve(port, "SUCCEED")?;
    let signal = AbortSignal::new();
    signal.abort();
    let result = GrpcEngine::default()
        .send(&call, TIMEOUT_MS, &TlsCertOptions::default(), Some(&signal))
        .await?;
    assert_eq!(
        (result.code, result.message.as_str()),
        (1.0, "Cancelled on client")
    );
    Ok(())
}
