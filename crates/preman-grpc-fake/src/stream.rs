//! `test.echo.StreamService`, steered by request metadata:
//!
//! - `Download` sends the request's `text` back `x-count` times (3 when absent), `x-delay-ms`
//!   apart, and with `x-never-end` holds the stream open after the last one.
//! - `Upload` answers one message joining every `text` it received.
//! - `Chat` echoes each message as it arrives and ends when the client half-closes.
//!
//! `x-fail-after: N` ends any of them with `INTERNAL` once N messages have gone the way that
//! method counts (sent for `Download` and `Chat`, received for `Upload`). Every stream ends with
//! trailers, `OK` included, so a client can be held to keeping them.

use std::convert::Infallible;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use preman_protobuf::{Method, Schema};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tonic::codegen::{BoxFuture, Service, http};
use tonic::metadata::{MetadataMap, MetadataValue};
use tonic::server::{NamedService, StreamingService};
use tonic::{Code, Status, Streaming};

use crate::Shared;
use crate::codec::Raw;

const SERVICE: &str = "test.echo.StreamService";
const COUNT: &str = "x-count";
const DELAY_MS: &str = "x-delay-ms";
const NEVER_END: &str = "x-never-end";
const FAIL_AFTER: &str = "x-fail-after";
const DEFAULT_COUNT: u64 = 3;
/// The trailer every stream ends with: how many messages the method counted.
const MESSAGES_TRAILER: &str = "x-messages";
const HANDLED_BY: (&str, &str) = ("x-handled-by", "test-server");
const UPLOAD_SEPARATOR: &str = " ";
/// One message queued ahead of the transport, so `Shared::streamed` tracks what the client let
/// through rather than what the handler could produce.
const OUTBOX_DEPTH: usize = 1;

type Outbox = mpsc::Sender<Result<Vec<u8>, Status>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Chat,
    Upload,
    Download,
}

const METHODS: [(&str, Kind); 3] = [
    ("Chat", Kind::Chat),
    ("Upload", Kind::Upload),
    ("Download", Kind::Download),
];

/// The metadata that steers a call.
struct Knobs {
    count: u64,
    delay: Option<Duration>,
    never_end: bool,
    fail_after: Option<u64>,
}

impl Knobs {
    fn read(metadata: &MetadataMap) -> Self {
        let number = |key: &str| {
            metadata
                .get(key)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.trim().parse::<u64>().ok())
        };
        Self {
            count: number(COUNT).unwrap_or(DEFAULT_COUNT),
            delay: number(DELAY_MS).map(Duration::from_millis),
            never_end: metadata.contains_key(NEVER_END),
            fail_after: number(FAIL_AFTER),
        }
    }

    fn fails_at(&self, counted: u64) -> bool {
        self.fail_after == Some(counted)
    }
}

fn trailers(counted: u64) -> MetadataMap {
    let mut trailers = MetadataMap::new();
    trailers.insert(HANDLED_BY.0, MetadataValue::from_static(HANDLED_BY.1));
    if let Ok(value) = MetadataValue::try_from(counted.to_string()) {
        trailers.insert(MESSAGES_TRAILER, value);
    }
    trailers
}

/// tonic writes an `OK` it is handed as the stream's error as the trailers of a clean end.
fn finished(counted: u64) -> Status {
    Status::with_metadata(Code::Ok, "", trailers(counted))
}

fn failed(counted: u64) -> Status {
    Status::with_metadata(
        Code::Internal,
        format!("failed after {counted} messages"),
        trailers(counted),
    )
}

/// One call: its method, the knobs, and where its replies go.
struct Handler {
    kind: Kind,
    method: Arc<Method>,
    knobs: Knobs,
    outbox: Outbox,
    shared: Arc<Shared>,
}

impl Handler {
    fn text(&self, bytes: &[u8]) -> Result<Value, Status> {
        preman_protobuf::deserialize(&self.method.input, bytes, true)
            .map(|message| message["text"].clone())
            .map_err(Status::internal)
    }

    /// `false` once the client has gone.
    async fn send(&self, text: &Value) -> bool {
        let reply =
            match preman_protobuf::serialize(&self.method.output, &json!({ "text": text }), true) {
                Ok(reply) => reply,
                Err(error) => return self.end(Status::internal(error)).await,
            };
        let sent = self.outbox.send(Ok(reply)).await.is_ok();
        if sent {
            self.shared.streamed_one();
        }
        sent
    }

    async fn end(&self, status: Status) -> bool {
        let _ = self.outbox.send(Err(status)).await;
        false
    }

    async fn run(self, mut inbound: Streaming<Vec<u8>>) {
        match self.kind {
            Kind::Download => {
                let text = match inbound.message().await {
                    Ok(Some(bytes)) => match self.text(&bytes) {
                        Ok(text) => text,
                        Err(status) => {
                            self.end(status).await;
                            return;
                        }
                    },
                    _ => return,
                };
                for sent in 0..self.knobs.count {
                    if self.knobs.fails_at(sent) {
                        self.end(failed(sent)).await;
                        return;
                    }
                    if sent > 0
                        && let Some(delay) = self.knobs.delay
                    {
                        tokio::time::sleep(delay).await;
                    }
                    if !self.send(&text).await {
                        return;
                    }
                }
                if self.knobs.never_end {
                    self.outbox.closed().await;
                    return;
                }
                let status = if self.knobs.fails_at(self.knobs.count) {
                    failed(self.knobs.count)
                } else {
                    finished(self.knobs.count)
                };
                self.end(status).await;
            }
            Kind::Upload => {
                let mut texts = Vec::new();
                loop {
                    if self.knobs.fails_at(texts.len() as u64) {
                        self.end(failed(texts.len() as u64)).await;
                        return;
                    }
                    match inbound.message().await {
                        Ok(Some(bytes)) => match self.text(&bytes) {
                            Ok(text) => texts.push(text.as_str().unwrap_or_default().to_owned()),
                            Err(status) => {
                                self.end(status).await;
                                return;
                            }
                        },
                        Ok(None) => break,
                        Err(_) => return,
                    }
                }
                let joined = Value::String(texts.join(UPLOAD_SEPARATOR));
                if self.send(&joined).await {
                    self.end(finished(texts.len() as u64)).await;
                }
            }
            Kind::Chat => {
                let mut echoed = 0;
                loop {
                    let text = match inbound.message().await {
                        Ok(Some(bytes)) => match self.text(&bytes) {
                            Ok(text) => text,
                            Err(status) => {
                                self.end(status).await;
                                return;
                            }
                        },
                        Ok(None) => break,
                        Err(_) => return,
                    };
                    if self.knobs.fails_at(echoed) {
                        self.end(failed(echoed)).await;
                        return;
                    }
                    if !self.send(&text).await {
                        return;
                    }
                    echoed += 1;
                }
                self.end(finished(echoed)).await;
            }
        }
    }
}

/// tonic's streaming entry point, the one shape every `StreamService` method is served through:
/// a client or server stream is a bidi stream that sends or receives one message.
struct Streams {
    kind: Kind,
    method: Arc<Method>,
    shared: Arc<Shared>,
}

impl StreamingService<Vec<u8>> for Streams {
    type Response = Vec<u8>;
    type ResponseStream = ReceiverStream<Result<Vec<u8>, Status>>;
    type Future = BoxFuture<tonic::Response<Self::ResponseStream>, Status>;

    fn call(&mut self, request: tonic::Request<Streaming<Vec<u8>>>) -> Self::Future {
        let (outbox, replies) = mpsc::channel(OUTBOX_DEPTH);
        let handler = Handler {
            kind: self.kind,
            method: Arc::clone(&self.method),
            knobs: Knobs::read(request.metadata()),
            outbox,
            shared: Arc::clone(&self.shared),
        };
        tokio::spawn(handler.run(request.into_inner()));
        Box::pin(async move { Ok(tonic::Response::new(ReceiverStream::new(replies))) })
    }
}

#[derive(Clone)]
pub(crate) struct StreamServer {
    methods: Vec<(String, Kind, Arc<Method>)>,
    shared: Arc<Shared>,
}

impl StreamServer {
    pub(crate) fn new(schema: &Schema, shared: Arc<Shared>) -> std::io::Result<Self> {
        let missing = || std::io::Error::other(format!("{SERVICE} is not in the fixture"));
        let service = schema.service(SERVICE).ok_or_else(missing)?;
        let methods = METHODS
            .iter()
            .map(|&(name, kind)| {
                let method = schema.method(&service, name).ok_or_else(missing)?;
                Ok((method.path.clone(), kind, Arc::new(method)))
            })
            .collect::<std::io::Result<_>>()?;
        Ok(Self { methods, shared })
    }
}

impl NamedService for StreamServer {
    const NAME: &'static str = SERVICE;
}

impl Service<http::Request<tonic::body::Body>> for StreamServer {
    type Response = http::Response<tonic::body::Body>;
    type Error = Infallible;
    type Future = BoxFuture<Self::Response, Infallible>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: http::Request<tonic::body::Body>) -> Self::Future {
        self.shared.record(&request);
        let streams = self
            .methods
            .iter()
            .find(|(path, ..)| path == request.uri().path())
            .map(|(_, kind, method)| Streams {
                kind: *kind,
                method: Arc::clone(method),
                shared: Arc::clone(&self.shared),
            });
        Box::pin(async move {
            Ok(match streams {
                Some(streams) => {
                    tonic::server::Grpc::new(Raw)
                        .streaming(streams, request)
                        .await
                }
                None => Status::unimplemented("").into_http(),
            })
        })
    }
}
