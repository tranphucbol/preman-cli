//! A request node that points at a gRPC request: it resolves by path like an HTTP one and runs
//! through the same runner, against an echo server this test starts for itself.

mod support;

use std::convert::Infallible;
use std::path::Path;
use std::sync::Arc;
use std::task::{Context, Poll};

use bytes::{Buf, BufMut};
use indexmap::IndexMap;
use preman_errors::Exit;
use preman_flow::engine::compile_with;
use preman_flow::{FlowRunArgs, KINDS, read_flow};
use preman_grpc::schema::{ResolveMethodOptions, resolve_method};
use preman_protobuf::{Method, deserialize, serialize};
use preman_runner::EnvironmentChoice;
use preman_workspace::discover::require_workspace;
use serde_json::json;
use support::{
    REQUEST_TIMEOUT_MS, connection, copy_dir, flow_doc, node, output, repo_root, run, start,
};
use tokio::net::TcpListener;
use tonic::codec::{Codec, DecodeBuf, Decoder, EncodeBuf, Encoder};
use tonic::codegen::{BoxFuture, Service, http};
use tonic::server::{NamedService, UnaryService};

const ECHO_SERVICE: &str = "test.echo.EchoService";
const ECHO_REQUEST: &str = "postman/collections/payment/Echo.request.yaml";
const ENVIRONMENT: &str = "LOCAL";
const FLOW: &str = "grpc.flow";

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

/// Echoes `text` back as `echoed`, with the `OK` return code the request's test expects.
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
            let reply = json!({
                "return_code": "OK",
                "message": "done",
                "echoed": body["text"],
                "amount": body["amount"],
                "trans_id": body["trans_id"],
            });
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

fn echo_method(ws: &Path) -> Method {
    let file = ws.join(ECHO_REQUEST);
    let include = ws.join("src/main/proto").to_string_lossy().into_owned();
    resolve_method(&ResolveMethodOptions {
        request_file_path: &file.to_string_lossy(),
        schema_location: Some("../../../src/main/proto/echo/echo.proto"),
        method_descriptor: None,
        method_path: "test.echo.EchoService.Echo",
        include_dirs_for: &|_| vec![include.clone()],
        prefer_descriptor: false,
    })
    .expect("the echo method")
    .definition
}

/// What the request variable carries into the call's `{{greeting}}`.
const GREETING: &str = "hello from a flow";

struct Grpc {
    authority: String,
    _runtime: tokio::runtime::Runtime,
}

/// The echo server on a runtime of its own (a flow run builds its own), for one test: it stops
/// when the test drops it.
fn echo_server(ws: &Path) -> Grpc {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("build the server runtime");
    let method = Arc::new(echo_method(ws));
    let authority = runtime.block_on(async move {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let authority = listener.local_addr().expect("an address").to_string();
        let incoming = tokio_stream::wrappers::TcpListenerStream::new(listener);
        tokio::spawn(
            tonic::transport::Server::builder()
                .add_service(EchoServer(method))
                .serve_with_incoming(incoming),
        );
        authority
    });
    Grpc {
        authority,
        _runtime: runtime,
    }
}

#[test]
fn given_a_request_node_on_a_grpc_request_when_run_then_it_resolves_and_the_call_passes() {
    let dir = tempfile::tempdir().expect("a temp dir");
    copy_dir(
        &repo_root().join("tests").join("fixtures").join("ws"),
        dir.path(),
    );
    let server = echo_server(dir.path());
    let request = node(
        "task/http-request@2",
        json!({
            "element": { "name": "Echo", "method": "Echo", "path": ECHO_REQUEST },
            "requestVariables": [
                { "id": "v0url001", "type": "value/reference@2", "kind": "reference", "value": "", "key": "grpc_url" },
                { "id": "v0grt001", "type": "value/reference@2", "kind": "reference", "value": "", "key": "greeting" }
            ],
        }),
    );
    let doc = flow_doc(
        "gRPC echo",
        json!({
            "st4rt001": start(&[("in0url01", "grpc_url"), ("in0grt01", "greeting")]),
            "ech0n0de": request,
            "0utput01": output(&[("o0echo01", "echo")]),
        }),
        json!({
            "c0nn0001": connection("st4rt001", "output|in0url01", "ech0n0de", "requestVariables|v0url001"),
            "c0nn0002": connection("ech0n0de", "success", "0utput01", "outputs|o0echo01"),
            "c0nn0003": connection("st4rt001", "output|in0grt01", "ech0n0de", "requestVariables|v0grt001"),
        }),
    );
    let path = dir.path().join("postman").join("flows").join(FLOW);
    std::fs::create_dir_all(path.parent().expect("a flows dir")).expect("create postman/flows");
    std::fs::write(&path, serde_json::to_string_pretty(&doc).expect("render"))
        .expect("write the flow");
    let workspace = require_workspace(&dir.path().to_string_lossy()).expect("the workspace");
    let flow = read_flow(&path).expect("the flow");
    let compiled = compile_with(&flow, &workspace, KINDS, Vec::new()).expect("compiles");
    let outcome = run(
        &compiled,
        &FlowRunArgs {
            environment: EnvironmentChoice::Named(ENVIRONMENT.to_owned()),
            inputs: IndexMap::from([
                ("grpc_url".to_owned(), json!(server.authority)),
                ("greeting".to_owned(), json!(GREETING)),
            ]),
            request_timeout_ms: REQUEST_TIMEOUT_MS,
            ..FlowRunArgs::default()
        },
    );
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert_eq!(outcome.outputs["echo"]["status"], json!("OK"));
    assert_eq!(outcome.outputs["echo"]["body"]["return_code"], json!("OK"));
    let echoed = outcome.outputs["echo"]["body"]["echoed"]
        .as_str()
        .unwrap_or_default();
    assert!(echoed.starts_with(&format!("{GREETING} ")), "{echoed}");
}
