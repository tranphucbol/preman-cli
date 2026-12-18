//! A streaming call (client, server or bidi): the authored messages out, each message back
//! through a sink as it arrives, settled by the status that ends the stream. It shares the
//! connection, the metadata rules, the status mapping and the message decoding with the unary
//! call, which it leaves frame for frame as it was.

use std::future::Future;
use std::pin::Pin;
use std::time::{Duration, Instant};

use bytes::{Bytes, BytesMut};
use http::Request;
use http_body_util::BodyExt;
use hyper::body::{Body, Incoming};
use indexmap::IndexMap;
use serde_json::Value;
use tokio::sync::mpsc;

use crate::client::cache::ChannelCache;
use crate::client::frame::{decode, encode, next_message};
use crate::client::invoke::{
    CANCELLED_ON_CLIENT, InvokeOptions, InvokeResult, build_metadata, cancelled, channel,
    deadline_exceeded, failure, request_headers, reset_status, uri,
};
use crate::client::status::{
    CANCELLED, INTERNAL, Metadata, OK, Status, UNAVAILABLE, code_name, from_trailers, http_status,
};
use crate::client::transport::Message;

/// Outgoing messages queued ahead of the socket.
const STREAM_CHANNEL_DEPTH: usize = 16;

/// A future the sink hands back, boxed so the sink stays object safe.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What the call sends.
pub enum Outgoing {
    /// The authored messages, then half-close.
    Fixed(Vec<Value>),
    /// The authored messages, then whatever the receiver yields until it closes (decision 13).
    Open {
        first: Vec<Value>,
        more: mpsc::Receiver<Value>,
    },
}

/// Where a stream's events go as they happen. `seq` counts from 1 on each side.
pub trait GrpcStreamSink: Send {
    /// The response headers, once, before any message; a trailers-only answer has none.
    fn headers(&mut self, metadata: &IndexMap<String, String>);
    /// A message serialized and queued for the socket.
    fn sent(&mut self, seq: u64, message: &Value);
    /// Awaited, so a slow consumer stops the read (decision 7).
    fn received(&mut self, seq: u64, message: Value) -> BoxFuture<'_, ()>;
}

/// What `timeout_ms` bounds (decision 8). The window's reading is the default; the CLI asks for
/// a ceiling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StreamDeadline {
    /// The whole call, sent as `grpc-timeout`, as the CLI runs it.
    WholeCall,
    /// Only the wait for the response headers; no `grpc-timeout` is sent, so an open stream
    /// lives until it ends or is cancelled.
    #[default]
    UntilHeaders,
}

pub struct StreamOptions<'a> {
    /// `message` is unused: the messages are `outgoing`.
    pub call: InvokeOptions<'a>,
    pub outgoing: Outgoing,
    pub deadline: StreamDeadline,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StreamResult {
    /// `response` is always `None`, the messages went to the sink; unlike a unary call, the
    /// trailers of a successful stream are kept (decision 12).
    pub status: InvokeResult,
    pub sent: u64,
    pub received: u64,
}

/// The outgoing messages still to send, and the one waiting for room in the body.
struct Feeder {
    first: std::vec::IntoIter<Value>,
    more: Option<mpsc::Receiver<Value>>,
    held: Option<Value>,
    /// Dropped at the end of the messages, which half-closes the request.
    frames: Option<mpsc::Sender<Bytes>>,
}

impl Feeder {
    fn new(outgoing: Outgoing, frames: mpsc::Sender<Bytes>) -> Self {
        let (first, more) = match outgoing {
            Outgoing::Fixed(messages) => (messages, None),
            Outgoing::Open { first, more } => (first, Some(more)),
        };
        Self {
            first: first.into_iter(),
            more,
            held: None,
            frames: Some(frames),
        }
    }

    fn done(&self) -> bool {
        self.frames.is_none()
    }

    async fn next_value(&mut self) -> Option<Value> {
        if let Some(value) = self.first.next() {
            return Some(value);
        }
        match &mut self.more {
            Some(more) => more.recv().await,
            None => None,
        }
    }

    /// The next message and the room to send it in; `None` once there is nothing more to send.
    /// Cancel safe: a message taken before the room is there stays held for the next call.
    async fn next(&mut self) -> Option<(Value, mpsc::OwnedPermit<Bytes>)> {
        if self.held.is_none() {
            self.held = self.next_value().await;
        }
        let frames = match (&self.held, &self.frames) {
            (Some(_), Some(frames)) => frames.clone(),
            _ => {
                self.frames = None;
                return None;
            }
        };
        match frames.reserve_owned().await {
            Ok(permit) => self.held.take().map(|value| (value, permit)),
            // The body is gone: the call is ending, and its status says why.
            Err(_) => {
                self.held = None;
                self.frames = None;
                None
            }
        }
    }
}

/// When the call started and what its deadline bounds.
#[derive(Clone, Copy)]
struct Bounds {
    started: Instant,
    /// The wait for the response headers.
    headers: Option<Instant>,
    /// The whole call, also sent as `grpc-timeout`.
    whole: Option<Instant>,
}

/// What the stream did before it ended.
#[derive(Default)]
struct Progress {
    metadata: Option<Metadata>,
    sent: u64,
    received: u64,
}

async fn until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline.into()).await,
        None => std::future::pending().await,
    }
}

fn send_one(
    options: &InvokeOptions<'_>,
    sink: &mut dyn GrpcStreamSink,
    progress: &mut Progress,
    value: &Value,
    permit: mpsc::OwnedPermit<Bytes>,
) -> Result<(), Status> {
    let bytes = options.method.serialize(value).map_err(|message| {
        Status::new(
            INTERNAL,
            format!("Request message serialization failure: {message}"),
        )
    })?;
    permit.send(encode(&bytes));
    progress.sent += 1;
    sink.sent(progress.sent, value);
    Ok(())
}

/// The stream from the request headers to the status that ends it, sending and receiving at
/// once so a server that answers each message before reading the next is not stalled.
async fn converse(
    options: &InvokeOptions<'_>,
    channels: &dyn ChannelCache,
    metadata: IndexMap<String, Vec<String>>,
    bounds: Bounds,
    outgoing: Outgoing,
    sink: &mut dyn GrpcStreamSink,
    progress: &mut Progress,
) -> Status {
    let (frames, body) = mpsc::channel(STREAM_CHANNEL_DEPTH);
    let mut feeder = Feeder::new(outgoing, frames);

    let opened = async {
        let mut sender = channel(options, channels).await?;
        let remaining = bounds
            .whole
            .map(|deadline| deadline.saturating_duration_since(Instant::now()));
        let headers = request_headers(metadata, remaining).map_err(|e| Status::new(INTERNAL, e))?;
        let mut request = Request::post(uri(options))
            .body(Message::channel(body))
            .map_err(|e| Status::new(INTERNAL, e.to_string()))?;
        *request.headers_mut() = headers;
        if sender.ready().await.is_err() {
            return Err(Status::new(UNAVAILABLE, "Connection dropped"));
        }
        Ok(sender.send_request(request))
    };
    let response = tokio::select! {
        opened = opened => match opened {
            Ok(response) => response,
            Err(status) => return status,
        },
        () = until(bounds.headers) => return deadline_exceeded(bounds.started),
    };
    tokio::pin!(response);
    let response = loop {
        tokio::select! {
            response = &mut response => break response,
            () = until(bounds.headers) => return deadline_exceeded(bounds.started),
            next = feeder.next(), if !feeder.done() => {
                if let Some((value, permit)) = next
                    && let Err(status) = send_one(options, sink, progress, &value, permit)
                {
                    return status;
                }
            }
        }
    };
    let response = match response {
        Ok(response) => response,
        Err(error) => return reset_status(&error, 0),
    };

    let http_status_code = response.status().as_u16();
    let (parts, mut body): (_, Incoming) = response.into_parts();
    if body.is_end_stream() {
        return from_trailers(&parts.headers, Some(http_status_code));
    }
    let mut metadata = Metadata::from_headers(&parts.headers);
    let encoding = metadata
        .first_text("grpc-encoding")
        .unwrap_or("identity")
        .to_owned();
    metadata.remove("grpc-encoding");
    metadata.remove("grpc-accept-encoding");
    sink.headers(&metadata.flatten());
    progress.metadata = Some(metadata);

    let mut buffer = BytesMut::new();
    loop {
        let frame = tokio::select! {
            frame = body.frame() => frame,
            next = feeder.next(), if !feeder.done() => {
                if let Some((value, permit)) = next
                    && let Err(status) = send_one(options, sink, progress, &value, permit)
                {
                    return status;
                }
                continue;
            }
        };
        let frame = match frame {
            None if http_status_code != 200 => return http_status(http_status_code),
            None => {
                return Status::new(
                    INTERNAL,
                    "Received RST_STREAM with code 0 (Call ended without gRPC status)",
                );
            }
            Some(Err(error)) => return reset_status(&error, http_status_code),
            Some(Ok(frame)) => frame,
        };
        let frame = match frame.into_data() {
            Ok(data) => {
                buffer.extend_from_slice(&data);
                loop {
                    let (compressed, payload) = match next_message(&mut buffer, http_status_code) {
                        Ok(Some(next)) => next,
                        Ok(None) => break,
                        Err(status) => return status,
                    };
                    let message = match decode(options.method, &encoding, compressed, &payload) {
                        Ok(message) => message,
                        Err(status) => return status,
                    };
                    progress.received += 1;
                    sink.received(progress.received, message).await;
                    // A local peer can keep the body ready for as long as it streams: hand the
                    // task back so a cancel or a deadline raised meanwhile is seen.
                    tokio::task::yield_now().await;
                }
                continue;
            }
            Err(frame) => frame,
        };
        if let Ok(trailers) = frame.into_trailers() {
            return from_trailers(&trailers, Some(http_status_code));
        }
    }
}

/// A streaming call over a channel cache. Like `invoke_unary`, a non-OK status is a result and
/// `Err` is only metadata grpc-js refuses to build.
pub async fn invoke_stream(
    options: StreamOptions<'_>,
    sink: &mut dyn GrpcStreamSink,
    channels: &dyn ChannelCache,
) -> Result<StreamResult, String> {
    let started = Instant::now();
    let deadline = started + Duration::from_millis(options.call.timeout_ms);
    let metadata = build_metadata(options.call.metadata)?;
    let StreamOptions {
        call,
        outgoing,
        deadline: bound,
    } = options;
    let bounds = match bound {
        StreamDeadline::WholeCall => Bounds {
            started,
            headers: None,
            whole: Some(deadline),
        },
        StreamDeadline::UntilHeaders => Bounds {
            started,
            headers: Some(deadline),
            whole: None,
        },
    };
    let mut progress = Progress::default();

    let status = tokio::select! {
        biased;
        () = cancelled(call.signal) => Status::new(CANCELLED, CANCELLED_ON_CLIENT),
        () = until(bounds.whole) => deadline_exceeded(started),
        status = converse(&call, channels, metadata, bounds, outgoing, sink, &mut progress) => {
            status
        }
    };
    let duration_ms = started.elapsed().as_secs_f64() * 1000.0;
    let metadata = progress
        .metadata
        .as_ref()
        .map(Metadata::flatten)
        .unwrap_or_default();
    let status = if status.code == Some(OK) {
        InvokeResult {
            ok: true,
            code: OK,
            code_name: code_name(OK),
            message: String::new(),
            response: None,
            duration_ms,
            metadata,
            trailers: status.metadata.flatten(),
            warnings: Vec::new(),
        }
    } else {
        failure(status, metadata, duration_ms)
    };
    Ok(StreamResult {
        status,
        sent: progress.sent,
        received: progress.received,
    })
}
