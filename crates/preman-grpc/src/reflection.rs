//! Server reflection (`grpc.reflection.v1`, then `v1alpha`): the schema of a service, asked of
//! the server that serves it, for a request that declares no `.proto`. The schema lives for the
//! run or the engine process ([`ReflectionCache`]) and is never written to a file.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::{Bytes, BytesMut};
use http::Request;
use http_body_util::BodyExt;
use hyper::body::{Body, Incoming};
use indexmap::IndexMap;
use preman_errors::{Exit, PremanError};
use preman_http::headers::KeyValue;
use preman_http::transport::AbortSignal;
use preman_protobuf::Schema;
use preman_tls::certs::TlsCertOptions;
use prost::Message as _;
use prost_reflect::prost_types::FileDescriptorProto;

use crate::client::ChannelCache;
use crate::client::frame::{encode, inflate, next_message};
use crate::client::invoke::{
    CANCELLED_ON_CLIENT, build_metadata, cancelled, channel_to, deadline_exceeded, request_headers,
    reset_status,
};
use crate::client::status::{
    CANCELLED, INTERNAL, Metadata, NOT_FOUND, Status, UNAVAILABLE, UNIMPLEMENTED, from_trailers,
    http_status,
};
use crate::client::transport::Message;

pub const REFLECTION_V1: &str = "/grpc.reflection.v1.ServerReflection/ServerReflectionInfo";
pub const REFLECTION_V1ALPHA: &str =
    "/grpc.reflection.v1alpha.ServerReflection/ServerReflectionInfo";
/// The reflection services themselves: served, but never what a request means to call.
const REFLECTION_SERVICES: [&str; 2] = [
    "grpc.reflection.v1.ServerReflection",
    "grpc.reflection.v1alpha.ServerReflection",
];
const FAILED: &str = "server reflection failed";
const NO_REFLECTION_HINT: &str = "the server may not serve reflection; declare a .proto instead";
const SERVED: &str = "served services:";
const IDENTITY: &str = "identity";

/// Where and how to ask: the request's target, and the metadata and auth it sends (a server that
/// guards its methods usually guards reflection the same way).
pub struct ReflectOptions<'a> {
    pub authority: &'a str,
    pub tls: bool,
    pub metadata: &'a [KeyValue],
    /// For the whole reflection, every round trip included.
    pub timeout_ms: u64,
    pub tls_certs: &'a TlsCertOptions,
    pub signal: Option<&'a AbortSignal>,
}

/// Why no schema came back.
#[derive(Debug, Clone)]
pub enum ReflectError {
    /// The transport failed or the server answered with a status other than OK.
    Failed(Status),
    /// The server reflects, but not the service the request names.
    NotServed {
        service: String,
        authority: String,
        served: Vec<String>,
    },
    /// The server's files do not make a schema.
    Unreadable(String),
}

impl From<ReflectError> for PremanError {
    fn from(error: ReflectError) -> Self {
        match error {
            ReflectError::Failed(status) => {
                // A router that does not know the reflection service answers with no message;
                // the line ends at the status name rather than on a dangling colon.
                let message = status.error_message();
                let message = message.strip_suffix(": ").unwrap_or(&message);
                PremanError::new(format!("{FAILED}: {message}"))
                    .with_details([NO_REFLECTION_HINT])
                    .with_exit_code(Exit::Transport)
            }
            ReflectError::NotServed {
                service,
                authority,
                served,
            } => PremanError::new(format!(
                "service \"{service}\" is not served by {authority}"
            ))
            .with_details(
                std::iter::once(SERVED.to_owned()).chain(served.iter().map(|s| format!("  {s}"))),
            ),
            ReflectError::Unreadable(message) => {
                PremanError::new(format!("{FAILED}: {message}")).with_exit_code(Exit::Transport)
            }
        }
    }
}

/// `grpc.reflection.v1.ServerReflectionRequest`; v1alpha has the same fields and numbers.
#[derive(Clone, PartialEq, prost::Message)]
pub struct ServerReflectionRequest {
    #[prost(string, tag = "1")]
    pub host: String,
    #[prost(oneof = "MessageRequest", tags = "3, 4, 7")]
    pub message_request: Option<MessageRequest>,
}

#[derive(Clone, PartialEq, prost::Oneof)]
pub enum MessageRequest {
    #[prost(string, tag = "3")]
    FileByFilename(String),
    #[prost(string, tag = "4")]
    FileContainingSymbol(String),
    #[prost(string, tag = "7")]
    ListServices(String),
}

/// `grpc.reflection.v1.ServerReflectionResponse`, without the extension answers preman never
/// asks for.
#[derive(Clone, PartialEq, prost::Message)]
pub struct ServerReflectionResponse {
    #[prost(string, tag = "1")]
    pub valid_host: String,
    #[prost(oneof = "MessageResponse", tags = "4, 6, 7")]
    pub message_response: Option<MessageResponse>,
}

#[derive(Clone, PartialEq, prost::Oneof)]
pub enum MessageResponse {
    #[prost(message, tag = "4")]
    FileDescriptorResponse(FileDescriptorResponse),
    #[prost(message, tag = "6")]
    ListServicesResponse(ListServiceResponse),
    #[prost(message, tag = "7")]
    ErrorResponse(ErrorResponse),
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct FileDescriptorResponse {
    #[prost(bytes = "vec", repeated, tag = "1")]
    pub file_descriptor_proto: Vec<Vec<u8>>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct ListServiceResponse {
    #[prost(message, repeated, tag = "1")]
    pub service: Vec<ServiceResponse>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct ServiceResponse {
    #[prost(string, tag = "1")]
    pub name: String,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct ErrorResponse {
    #[prost(int32, tag = "1")]
    pub error_code: i32,
    #[prost(string, tag = "2")]
    pub error_message: String,
}

/// The schema of `service` (`pkg.Service`), its files and every file they import.
pub async fn reflect_service(
    options: ReflectOptions<'_>,
    service: &str,
    channels: &dyn ChannelCache,
) -> Result<Schema, ReflectError> {
    bounded(&options, async {
        let mut asker = Asker::new(&options, channels)?;
        let first = asker
            .ask(MessageRequest::FileContainingSymbol(service.to_owned()))
            .await;
        let first = match first {
            Err(status) if status.code == Some(NOT_FOUND) => {
                return Err(ReflectError::NotServed {
                    service: service.to_owned(),
                    authority: options.authority.to_owned(),
                    served: asker.services().await?,
                });
            }
            answer => answer.map_err(ReflectError::Failed)?,
        };
        let mut files: Vec<(FileDescriptorProto, Vec<u8>)> = Vec::new();
        let mut asked: Vec<String> = Vec::new();
        let mut pending = files_of(first, &mut files)?;
        while let Some(name) = pending.pop() {
            if files.iter().any(|(f, _)| f.name() == name) || asked.contains(&name) {
                continue;
            }
            asked.push(name.clone());
            match asker.ask(MessageRequest::FileByFilename(name)).await {
                Ok(answer) => pending.extend(files_of(answer, &mut files)?),
                // A bundled google file the server keeps to itself: the schema fills it in.
                Err(status) if status.code == Some(NOT_FOUND) => {}
                Err(status) => return Err(ReflectError::Failed(status)),
            }
        }
        Schema::from_file_descriptor_protos(files.into_iter().map(|(_, bytes)| bytes).collect())
            .map_err(ReflectError::Unreadable)
    })
    .await
}

/// Every service the server reflects, but reflection itself, in the server's order.
pub async fn list_services(
    options: ReflectOptions<'_>,
    channels: &dyn ChannelCache,
) -> Result<Vec<String>, ReflectError> {
    bounded(&options, async {
        Asker::new(&options, channels)?.services().await
    })
    .await
}

/// The whole reflection under the request's timeout and its cancel.
async fn bounded<T>(
    options: &ReflectOptions<'_>,
    work: impl Future<Output = Result<T, ReflectError>>,
) -> Result<T, ReflectError> {
    let started = Instant::now();
    let deadline = started + Duration::from_millis(options.timeout_ms);
    tokio::select! {
        biased;
        () = cancelled(options.signal) => {
            Err(ReflectError::Failed(Status::new(CANCELLED, CANCELLED_ON_CLIENT)))
        }
        () = tokio::time::sleep_until(deadline.into()) => {
            Err(ReflectError::Failed(deadline_exceeded(started)))
        }
        result = work => result,
    }
}

/// The new files of one answer, kept with their bytes; returns the imports they name.
fn files_of(
    answer: Vec<MessageResponse>,
    files: &mut Vec<(FileDescriptorProto, Vec<u8>)>,
) -> Result<Vec<String>, ReflectError> {
    let mut imports = Vec::new();
    for response in answer {
        let MessageResponse::FileDescriptorResponse(found) = response else {
            continue;
        };
        for bytes in found.file_descriptor_proto {
            let file = FileDescriptorProto::decode(bytes.as_slice())
                .map_err(|e| ReflectError::Unreadable(e.to_string()))?;
            if files.iter().any(|(f, _)| f.name() == file.name()) {
                continue;
            }
            imports.extend(file.dependency.iter().cloned());
            files.push((file, bytes));
        }
    }
    Ok(imports)
}

/// One question per stream, on whichever reflection version the server answered first.
struct Asker<'a> {
    options: &'a ReflectOptions<'a>,
    channels: &'a dyn ChannelCache,
    metadata: IndexMap<String, Vec<String>>,
    /// `None` until a server answered v1 or v1alpha.
    path: Option<&'static str>,
}

impl<'a> Asker<'a> {
    fn new(
        options: &'a ReflectOptions<'a>,
        channels: &'a dyn ChannelCache,
    ) -> Result<Self, ReflectError> {
        let metadata = build_metadata(options.metadata)
            .map_err(|e| ReflectError::Failed(Status::new(INTERNAL, e)))?;
        Ok(Self {
            options,
            channels,
            metadata,
            path: None,
        })
    }

    async fn services(&mut self) -> Result<Vec<String>, ReflectError> {
        let answer = self
            .ask(MessageRequest::ListServices(String::new()))
            .await
            .map_err(ReflectError::Failed)?;
        Ok(answer
            .into_iter()
            .filter_map(|response| match response {
                MessageResponse::ListServicesResponse(list) => Some(list.service),
                _ => None,
            })
            .flatten()
            .map(|service| service.name)
            .filter(|name| !REFLECTION_SERVICES.contains(&name.as_str()))
            .collect())
    }

    /// v1 first; v1alpha when the server does not implement v1.
    async fn ask(&mut self, request: MessageRequest) -> Result<Vec<MessageResponse>, Status> {
        if let Some(path) = self.path {
            return self.exchange(path, &request).await;
        }
        match self.exchange(REFLECTION_V1, &request).await {
            Err(status) if status.code == Some(UNIMPLEMENTED) => {
                let answer = self.exchange(REFLECTION_V1ALPHA, &request).await;
                if answer.is_ok() {
                    self.path = Some(REFLECTION_V1ALPHA);
                }
                answer
            }
            answer => {
                if answer.is_ok() {
                    self.path = Some(REFLECTION_V1);
                }
                answer
            }
        }
    }

    /// One request, half-closed, and every answer up to the status that ends the stream. An
    /// `ErrorResponse` (grpc-go's way) reads as the status it carries (tonic's way).
    async fn exchange(
        &self,
        path: &str,
        request: &MessageRequest,
    ) -> Result<Vec<MessageResponse>, Status> {
        let options = self.options;
        let mut sender = channel_to(
            options.authority,
            options.tls,
            options.tls_certs,
            self.channels,
        )
        .await?;
        let body = ServerReflectionRequest {
            host: String::new(),
            message_request: Some(request.clone()),
        }
        .encode_to_vec();
        let scheme = if options.tls { "https" } else { "http" };
        let headers =
            request_headers(self.metadata.clone(), None).map_err(|e| Status::new(INTERNAL, e))?;
        let mut request = Request::post(format!("{scheme}://{}{path}", options.authority))
            .body(Message::new(encode(&body)))
            .map_err(|e| Status::new(INTERNAL, e.to_string()))?;
        *request.headers_mut() = headers;
        if sender.ready().await.is_err() {
            return Err(Status::new(UNAVAILABLE, "Connection dropped"));
        }
        let response = sender
            .send_request(request)
            .await
            .map_err(|e| reset_status(&e, 0))?;
        let http_status_code = response.status().as_u16();
        let (parts, mut body): (_, Incoming) = response.into_parts();
        if body.is_end_stream() {
            return ended(
                from_trailers(&parts.headers, Some(http_status_code)),
                Vec::new(),
            );
        }
        let encoding = Metadata::from_headers(&parts.headers)
            .first_text("grpc-encoding")
            .unwrap_or(IDENTITY)
            .to_owned();
        let mut answers = Vec::new();
        let mut buffer = BytesMut::new();
        loop {
            let frame = match body.frame().await {
                None if http_status_code != 200 => return Err(http_status(http_status_code)),
                None => {
                    return Err(Status::new(
                        INTERNAL,
                        "Received RST_STREAM with code 0 (Call ended without gRPC status)",
                    ));
                }
                Some(Err(error)) => return Err(reset_status(&error, http_status_code)),
                Some(Ok(frame)) => frame,
            };
            let frame = match frame.into_data() {
                Ok(data) => {
                    buffer.extend_from_slice(&data);
                    while let Some((compressed, payload)) =
                        next_message(&mut buffer, http_status_code)?
                    {
                        answers.push(answer(&encoding, compressed, &payload)?);
                    }
                    continue;
                }
                Err(frame) => frame,
            };
            if let Ok(trailers) = frame.into_trailers() {
                return ended(from_trailers(&trailers, Some(http_status_code)), answers);
            }
        }
    }
}

fn answer(encoding: &str, compressed: bool, payload: &Bytes) -> Result<MessageResponse, Status> {
    let bytes = inflate(encoding, compressed, payload)?;
    let response = ServerReflectionResponse::decode(bytes.as_slice())
        .map_err(|e| Status::new(INTERNAL, format!("Response message parsing error: {e}")))?;
    match response.message_response {
        Some(MessageResponse::ErrorResponse(error)) => Err(Status::new(
            f64::from(error.error_code),
            error.error_message,
        )),
        Some(response) => Ok(response),
        None => Err(Status::new(
            INTERNAL,
            "Response message parsing error: empty answer",
        )),
    }
}

fn ended(status: Status, answers: Vec<MessageResponse>) -> Result<Vec<MessageResponse>, Status> {
    match status.code {
        Some(code) if code == crate::client::status::OK => Ok(answers),
        _ => Err(status),
    }
}

type Key = (String, bool, TlsCertOptions, Vec<(String, Vec<String>)>);

/// Reflected schemas per authority, TLS flag, certificate material and the metadata sent with
/// the question: two requests that would be answered alike are asked once. The runner
/// keeps one per run; a long-lived engine keeps one per process and forgets an authority when
/// asked to look again.
#[derive(Default)]
pub struct ReflectionCache {
    schemas: Mutex<Vec<(Key, String, Arc<Schema>)>>,
    services: Mutex<Vec<(Key, Arc<Vec<String>>)>>,
}

impl ReflectionCache {
    fn key(options: &ReflectOptions<'_>) -> Option<Key> {
        let metadata = build_metadata(options.metadata).ok()?;
        Some((
            options.authority.to_owned(),
            options.tls,
            options.tls_certs.clone(),
            metadata.into_iter().collect(),
        ))
    }

    /// The schema of `service`, from the cache or asked of the server; a failure is not kept.
    pub async fn reflect(
        &self,
        options: ReflectOptions<'_>,
        service: &str,
        channels: &dyn ChannelCache,
    ) -> Result<Arc<Schema>, ReflectError> {
        let key = Self::key(&options);
        if let Some(key) = &key
            && let Ok(kept) = self.schemas.lock()
            && let Some((_, _, schema)) = kept.iter().find(|(k, s, _)| k == key && s == service)
        {
            return Ok(Arc::clone(schema));
        }
        let schema = Arc::new(reflect_service(options, service, channels).await?);
        if let Some(key) = key
            && let Ok(mut kept) = self.schemas.lock()
        {
            kept.push((key, service.to_owned(), Arc::clone(&schema)));
        }
        Ok(schema)
    }

    /// The services the server reflects, from the cache or asked; a failure is not kept.
    pub async fn services(
        &self,
        options: ReflectOptions<'_>,
        channels: &dyn ChannelCache,
    ) -> Result<Arc<Vec<String>>, ReflectError> {
        let key = Self::key(&options);
        if let Some(key) = &key
            && let Ok(kept) = self.services.lock()
            && let Some((_, services)) = kept.iter().find(|(k, _)| k == key)
        {
            return Ok(Arc::clone(services));
        }
        let services = Arc::new(list_services(options, channels).await?);
        if let Some(key) = key
            && let Ok(mut kept) = self.services.lock()
        {
            kept.push((key, Arc::clone(&services)));
        }
        Ok(services)
    }

    /// Drops what was reflected from `authority`, so the next question asks the server again.
    pub fn forget(&self, authority: &str) {
        if let Ok(mut kept) = self.schemas.lock() {
            kept.retain(|((a, ..), _, _)| a != authority);
        }
        if let Ok(mut kept) = self.services.lock() {
            kept.retain(|((a, ..), _)| a != authority);
        }
    }
}
