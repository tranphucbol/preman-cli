//! An in-process gRPC server for tests: `test.echo.EchoService` answers as the TypeScript's e2e
//! test handler did, `test.echo.StreamService` streams in all three directions, and server
//! reflection describes both from the fixture workspace's `.proto` files.
//!
//! It is not a gRPC framework. It serves the fixture's two services and nothing else; it exists
//! so preman's gRPC tests have a real HTTP/2 peer that streams, fails mid-stream and reflects.

mod codec;
mod echo;
mod reflection;
mod stream;

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use preman_protobuf::{Schema, load_proto_file};
use tokio::sync::oneshot;
use tonic::codegen::http;

/// The fixture's proto root, the include directory its imports resolve against.
const PROTO_ROOT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/fixtures/ws/src/main/proto"
);
const ECHO_PROTO: &str = "echo/echo.proto";
const STREAM_PROTO: &str = "echo/streaming.proto";

/// Which reflection services the fake serves.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Reflection {
    /// `grpc.reflection.v1` and, as servers on current gRPC libraries do, `v1alpha` beside it.
    #[default]
    V1,
    /// `grpc.reflection.v1alpha` only, as an older server answers.
    V1Alpha,
    /// No reflection: a server that only serves its own services.
    Off,
}

/// What the fake serves.
#[derive(Debug, Clone, Default)]
pub struct FakeOptions {
    pub reflection: Reflection,
    /// The port to listen on; 0 picks a free one.
    pub port: u16,
}

/// One call as it reached the server: its path and its request headers, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub path: String,
    pub headers: Vec<(String, String)>,
}

/// What every handler shares with the test that started the fake.
#[derive(Default)]
pub(crate) struct Shared {
    calls: Mutex<Vec<Call>>,
    streamed: AtomicU64,
}

impl Shared {
    pub(crate) fn record<B>(&self, request: &http::Request<B>) {
        let headers = request
            .headers()
            .iter()
            .map(|(name, value)| {
                (
                    name.as_str().to_owned(),
                    String::from_utf8_lossy(value.as_bytes()).into_owned(),
                )
            })
            .collect();
        if let Ok(mut calls) = self.calls.lock() {
            calls.push(Call {
                path: request.uri().path().to_owned(),
                headers,
            });
        }
    }

    pub(crate) fn streamed_one(&self) {
        self.streamed.fetch_add(1, Ordering::SeqCst);
    }
}

/// A running fake server. It stops when dropped.
pub struct FakeGrpc {
    /// `127.0.0.1:<port>`, as a gRPC target.
    pub authority: String,
    shared: Arc<Shared>,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

fn load(file: &str) -> std::io::Result<Schema> {
    let path = format!("{PROTO_ROOT}/{file}");
    load_proto_file(&path, &[PROTO_ROOT.to_owned()])
        .map_err(|error| std::io::Error::other(error.to_string()))
}

impl FakeGrpc {
    /// Binds `127.0.0.1` and serves on a thread of its own, so a test's runtime, however it is
    /// built, never starves the server it is calling.
    pub fn start(options: FakeOptions) -> std::io::Result<Self> {
        let echo_schema = load(ECHO_PROTO)?;
        let stream_schema = load(STREAM_PROTO)?;
        let shared = Arc::new(Shared::default());
        let echo = echo::EchoServer::new(&echo_schema, Arc::clone(&shared))?;
        let stream = stream::StreamServer::new(&stream_schema, Arc::clone(&shared))?;
        let descriptors = reflection::descriptor_set(&[&echo_schema, &stream_schema])?;
        let reflection::Services { v1, v1alpha } =
            reflection::services(options.reflection, &descriptors, &shared)?;

        let listener = std::net::TcpListener::bind(("127.0.0.1", options.port))?;
        listener.set_nonblocking(true)?;
        let address: SocketAddr = listener.local_addr()?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let (stop, stopped) = oneshot::channel::<()>();
        let thread = std::thread::spawn(move || {
            runtime.block_on(async move {
                let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
                    return;
                };
                let incoming = tokio_stream::wrappers::TcpListenerStream::new(listener);
                let serve = tonic::transport::Server::builder()
                    .add_service(echo)
                    .add_service(stream)
                    .add_optional_service(v1)
                    .add_optional_service(v1alpha)
                    .serve_with_incoming(incoming);
                // Dropping the server rather than draining it: a test's cached channel would
                // otherwise hold the shutdown open.
                tokio::select! {
                    _ = serve => {}
                    _ = stopped => {}
                }
            });
        });
        Ok(Self {
            authority: address.to_string(),
            shared,
            stop: Some(stop),
            thread: Some(thread),
        })
    }

    /// Every call so far, in the order the server took them.
    pub fn calls(&self) -> Vec<Call> {
        self.shared
            .calls
            .lock()
            .map(|calls| calls.clone())
            .unwrap_or_default()
    }

    /// How many messages `StreamService` has handed to the transport, across every call: a
    /// reader that stops reading stops this count once flow control fills.
    pub fn streamed(&self) -> u64 {
        self.shared.streamed.load(Ordering::SeqCst)
    }
}

impl Drop for FakeGrpc {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
