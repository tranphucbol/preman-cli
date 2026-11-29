//! `grpc/invoke.ts`: one unary call, settled as grpc-js's `makeUnaryRequest` settles it. A non-OK
//! status is a result; `Err` is only what rejects the TypeScript's promise (metadata grpc-js
//! refuses to build).

use std::io::Read;
use std::time::Instant;

use bytes::{Buf, Bytes, BytesMut};
use core_http_rs::port::headers::KeyValue;
use core_http_rs::port::transport::AbortSignal;
use core_protobuf_rs::Method;
use core_tls_rustls_rs::certs::TlsCertOptions;
use http::{HeaderMap, HeaderName, HeaderValue, Request};
use http_body_util::BodyExt;
use hyper::body::{Body, Incoming};
use indexmap::IndexMap;
use serde_json::Value;

use crate::cache::ChannelCache;
use crate::status::{
    CANCELLED, DEADLINE_EXCEEDED, INTERNAL, Metadata, OK, PERMISSION_DENIED, RESOURCE_EXHAUSTED,
    Status, UNAVAILABLE, UNIMPLEMENTED, UNKNOWN, code_name, from_trailers, http_status,
};
use crate::transport::{Message, Sender, connect};

pub const USER_AGENT: &str = "grpc-node-js/1.14.4";
const ACCEPT_ENCODINGS: &str = "identity,deflate,gzip";
const MAX_MESSAGE: usize = 4 * 1024 * 1024;
const TIMEOUT_UNITS: [(char, f64); 4] = [
    ('m', 1.0),
    ('S', 1_000.0),
    ('M', 60_000.0),
    ('H', 3_600_000.0),
];
const TIMEOUT_LIMIT: f64 = 1e8;
const CANCELLED_ON_CLIENT: &str = "Cancelled on client";
const REFUSED_STREAM: &str = "Stream refused by server";
const BINARY_SUFFIX: &str = "-bin";

/// `InvokeOptions`.
pub struct InvokeOptions<'a> {
    /// `host:port`, as `resolveTarget` returned it.
    pub authority: &'a str,
    pub tls: bool,
    pub method: &'a Method,
    pub message: &'a Value,
    /// Request metadata, already interpolated.
    pub metadata: &'a [KeyValue],
    pub timeout_ms: u64,
    /// Inert unless the target is TLS.
    pub tls_certs: &'a TlsCertOptions,
    /// Stops the call, reported as `CANCELLED` like any other non-OK status. Decision 051.
    pub signal: Option<&'a AbortSignal>,
}

/// `InvokeResult`.
#[derive(Debug, Clone, PartialEq)]
pub struct InvokeResult {
    pub ok: bool,
    pub code: f64,
    pub code_name: String,
    /// Server error message; empty on success.
    pub message: String,
    pub response: Option<Value>,
    pub duration_ms: f64,
    pub metadata: IndexMap<String, String>,
    pub trailers: IndexMap<String, String>,
    /// Advice about the failure, e.g. which certificate flag would fix it.
    pub warnings: Vec<String>,
}

/// What came back before the call ended.
#[derive(Default)]
struct Received {
    metadata: Option<Metadata>,
    response: Option<Value>,
}

fn legal_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase() || b":_.-".contains(&b))
}

/// `buildMetadata` and `Metadata.add`'s validation, in grpc-js's words.
fn build_metadata(entries: &[KeyValue]) -> Result<IndexMap<String, Vec<String>>, String> {
    let mut out: IndexMap<String, Vec<String>> = IndexMap::new();
    for entry in entries.iter().filter(|e| !e.key.is_empty()) {
        let key = entry.key.to_lowercase();
        if !legal_key(&key) {
            return Err(format!(
                "Metadata key \"{key}\" contains illegal characters"
            ));
        }
        if key.ends_with(BINARY_SUFFIX) {
            return Err("keys that end with '-bin' must have Buffer values".to_owned());
        }
        if !entry.value.bytes().all(|b| (b' '..=b'~').contains(&b)) {
            return Err(format!(
                "Metadata string value \"{}\" contains illegal characters",
                entry.value
            ));
        }
        out.entry(key).or_default().push(entry.value.clone());
    }
    Ok(out)
}

/// `getDeadlineTimeoutString`.
fn timeout_header(remaining_ms: f64) -> String {
    let remaining = remaining_ms.max(0.0);
    TIMEOUT_UNITS
        .iter()
        .map(|&(unit, factor)| (unit, remaining / factor))
        .find(|&(_, amount)| amount < TIMEOUT_LIMIT)
        .map_or_else(String::new, |(unit, amount)| {
            format!("{}{unit}", amount.ceil())
        })
}

/// The header block grpc-js writes: metadata, then what its filters and transport set over it.
fn request_headers(
    metadata: IndexMap<String, Vec<String>>,
    remaining_ms: f64,
) -> Result<HeaderMap, String> {
    let mut ordered = metadata;
    ordered.retain(|key, _| !key.starts_with(':'));
    let fixed = [
        ("grpc-accept-encoding", ACCEPT_ENCODINGS.to_owned()),
        ("accept-encoding", "identity".to_owned()),
        ("grpc-timeout", timeout_header(remaining_ms)),
        ("user-agent", USER_AGENT.to_owned()),
        ("content-type", "application/grpc".to_owned()),
        ("te", "trailers".to_owned()),
    ];
    for (key, value) in fixed {
        ordered.insert(key.to_owned(), vec![value]);
    }
    let mut headers = HeaderMap::new();
    for (key, values) in ordered {
        let name = HeaderName::from_bytes(key.as_bytes()).map_err(|e| e.to_string())?;
        for value in values {
            let value = HeaderValue::from_str(&value).map_err(|e| e.to_string())?;
            headers.append(name.clone(), value);
        }
    }
    Ok(headers)
}

/// `subchannel-call.js`'s close handler: a stream reset before any status arrived.
fn reset_status(error: &hyper::Error, http_status_code: u16) -> Status {
    let h2 = std::error::Error::source(error).and_then(|e| e.downcast_ref::<h2::Error>());
    let Some(reason) = h2.filter(|e| e.is_reset()).and_then(h2::Error::reason) else {
        return Status::new(UNAVAILABLE, "Connection dropped");
    };
    let code = u32::from(reason);
    match reason {
        h2::Reason::NO_ERROR if http_status_code != 0 && http_status_code != 200 => {
            http_status(http_status_code)
        }
        h2::Reason::NO_ERROR => Status::new(
            INTERNAL,
            format!("Received RST_STREAM with code {code} (Call ended without gRPC status)"),
        ),
        h2::Reason::REFUSED_STREAM => Status::new(UNAVAILABLE, REFUSED_STREAM),
        h2::Reason::CANCEL => Status::new(CANCELLED, "Call cancelled"),
        h2::Reason::ENHANCE_YOUR_CALM => Status::new(
            RESOURCE_EXHAUSTED,
            "Bandwidth exhausted or memory limit exceeded",
        ),
        h2::Reason::INADEQUATE_SECURITY => {
            Status::new(PERMISSION_DENIED, "Protocol not secure enough")
        }
        h2::Reason::INTERNAL_ERROR => Status::new(
            INTERNAL,
            format!("Received RST_STREAM with code {code} (Internal server error)"),
        ),
        _ => Status::new(INTERNAL, format!("Received RST_STREAM with code {code}")),
    }
}

/// The compression filter's `readMessage`; `None` is grpc-js's undefined status.
fn decompress(encoding: &str, payload: &[u8]) -> Result<Vec<u8>, Option<Status>> {
    let mut out = Vec::new();
    let read = match encoding {
        "deflate" => flate2::read::ZlibDecoder::new(payload)
            .take(MAX_MESSAGE as u64 + 1)
            .read_to_end(&mut out),
        "gzip" => flate2::read::MultiGzDecoder::new(payload)
            .take(MAX_MESSAGE as u64 + 1)
            .read_to_end(&mut out),
        _ => return Err(None),
    };
    match read {
        Err(_) => Err(Some(Status::new(
            INTERNAL,
            format!("Failed to decompress {encoding}-encoded message"),
        ))),
        Ok(_) if out.len() > MAX_MESSAGE => Err(Some(Status::new(
            RESOURCE_EXHAUSTED,
            format!("Received message that decompresses to a size larger than {MAX_MESSAGE}"),
        ))),
        Ok(_) => Ok(out),
    }
}

/// grpc-js's `StreamDecoder`: complete length-prefixed messages out of the data so far.
fn next_message(
    buffer: &mut BytesMut,
    http_status_code: u16,
) -> Result<Option<(bool, Bytes)>, Status> {
    if buffer.len() < 5 {
        return Ok(None);
    }
    let size = u32::from_be_bytes([buffer[1], buffer[2], buffer[3], buffer[4]]) as usize;
    if size > MAX_MESSAGE {
        if http_status_code != 200 {
            return Err(http_status(http_status_code));
        }
        return Err(Status::new(
            RESOURCE_EXHAUSTED,
            format!("Received message larger than max ({size} vs {MAX_MESSAGE})"),
        ));
    }
    if buffer.len() < 5 + size {
        return Ok(None);
    }
    let compressed = buffer[0] == 1;
    buffer.advance(5);
    Ok(Some((compressed, buffer.split_to(size).freeze())))
}

/// One message through the compression filter, the deserializer and the unary listener.
fn receive(
    method: &Method,
    encoding: &str,
    compressed: bool,
    payload: &[u8],
    received: &mut Received,
) -> Result<(), Status> {
    let undefined = || Status {
        code: None,
        details: None,
        metadata: Metadata::default(),
    };
    let bytes = if compressed && encoding != "identity" {
        decompress(encoding, payload).map_err(|s| s.unwrap_or_else(undefined))?
    } else if compressed {
        return Err(undefined());
    } else {
        payload.to_vec()
    };
    let response = method.deserialize(&bytes).map_err(|message| {
        Status::new(
            INTERNAL,
            format!("Response message parsing error: {message}"),
        )
    })?;
    received.response = Some(response);
    Ok(())
}

/// The response side of the call, up to the status that ends it.
async fn exchange(
    sender: &mut Sender,
    request: Request<Message>,
    method: &Method,
    received: &mut Received,
) -> Status {
    if sender.ready().await.is_err() {
        return Status::new(UNAVAILABLE, "Connection dropped");
    }
    let response = match sender.send_request(request).await {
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
    received.metadata = Some(metadata);

    let mut buffer = BytesMut::new();
    loop {
        let frame = match body.frame().await {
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
                while let Some((compressed, payload)) =
                    match next_message(&mut buffer, http_status_code) {
                        Ok(next) => next,
                        Err(status) => return status,
                    }
                {
                    // grpc-js's unary call reads one message and holds the status back until
                    // every message is read, so a second one leaves the call to its deadline.
                    if received.response.is_some() {
                        return std::future::pending().await;
                    }
                    if let Err(status) = receive(method, &encoding, compressed, &payload, received)
                    {
                        return status;
                    }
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

/// `invokeUnary` over a channel cache: `FreshChannels` dials per call, as `invoke.ts` does.
pub async fn invoke_unary(
    options: InvokeOptions<'_>,
    channels: &dyn ChannelCache,
) -> Result<InvokeResult, String> {
    let started = Instant::now();
    let deadline = started + std::time::Duration::from_millis(options.timeout_ms);
    let metadata = build_metadata(options.metadata)?;
    let mut received = Received::default();

    let call = async {
        let frame = match options.method.serialize(options.message) {
            Ok(bytes) => bytes,
            Err(message) => {
                let details = format!("Request message serialization failure: {message}");
                return Status::new(INTERNAL, details);
            }
        };
        let (authority, tls) = (options.authority, options.tls);
        let mut sender = match channels.checkout(authority, tls, options.tls_certs) {
            Some(sender) => sender,
            None => match connect(authority, tls, options.tls_certs).await {
                Ok(sender) => {
                    channels.checkin(authority, tls, options.tls_certs, sender.clone());
                    sender
                }
                Err(status) => return status,
            },
        };
        let scheme = if tls { "https" } else { "http" };
        let uri = format!("{scheme}://{}{}", authority, options.method.path);
        let mut body = BytesMut::with_capacity(frame.len() + 5);
        body.extend_from_slice(&[0]);
        body.extend_from_slice(&u32::try_from(frame.len()).unwrap_or(u32::MAX).to_be_bytes());
        body.extend_from_slice(&frame);
        let body = body.freeze();
        // grpc-js retries a refused stream once, transparently, as a new attempt.
        let mut retried = false;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let headers = match request_headers(metadata.clone(), remaining.as_secs_f64() * 1000.0)
            {
                Ok(headers) => headers,
                Err(error) => return Status::new(INTERNAL, error),
            };
            let mut request = match Request::post(&uri).body(Message::new(body.clone())) {
                Ok(request) => request,
                Err(error) => return Status::new(INTERNAL, error.to_string()),
            };
            *request.headers_mut() = headers;
            let status = exchange(&mut sender, request, options.method, &mut received).await;
            if retried || status.details.as_deref() != Some(REFUSED_STREAM) {
                return status;
            }
            retried = true;
        }
    };
    let cancelled = async {
        match options.signal {
            Some(signal) => signal.cancelled().await,
            None => std::future::pending().await,
        }
    };
    let status = tokio::select! {
        biased;
        () = cancelled => Status::new(CANCELLED, CANCELLED_ON_CLIENT),
        () = tokio::time::sleep_until(deadline.into()) => Status::new(
            DEADLINE_EXCEEDED,
            format!("Deadline exceeded after {:.3}s", started.elapsed().as_secs_f64()),
        ),
        status = call => status,
    };
    let duration_ms = started.elapsed().as_secs_f64() * 1000.0;
    let metadata = received
        .metadata
        .as_ref()
        .map(Metadata::flatten)
        .unwrap_or_default();

    let status = match (status.code, received.response.take()) {
        (Some(OK), Some(response)) => {
            return Ok(InvokeResult {
                ok: true,
                code: OK,
                code_name: code_name(OK),
                message: String::new(),
                response: Some(response),
                duration_ms,
                metadata,
                // invoke.ts reads trailers from the `status` event, which grpc-js emits after
                // the unary callback has already settled: a successful call reports none.
                trailers: IndexMap::new(),
                warnings: Vec::new(),
            });
        }
        (Some(OK), None) => Status {
            code: Some(UNIMPLEMENTED),
            details: Some("No message received".to_owned()),
            metadata: status.metadata,
        },
        _ => status,
    };
    let error_message = status.error_message();
    let code = status.code.unwrap_or(UNKNOWN);
    let message = status
        .details
        .clone()
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| error_message.clone());
    Ok(InvokeResult {
        ok: false,
        code,
        code_name: code_name(code),
        message,
        response: None,
        duration_ms,
        metadata,
        trailers: status.metadata.flatten(),
        warnings: core_tls_rustls_rs::certs::failure_hints(None, &error_message, None),
    })
}

#[cfg(test)]
#[expect(
    non_snake_case,
    reason = "tests are named givenX_whenY_thenZ (AGENTS.md)"
)]
mod tests {
    use super::*;

    #[test]
    fn givenRemainingTime_whenFormatted_thenGrpcJsTimeoutString() {
        assert_eq!(timeout_header(4991.2), "4992m");
        assert_eq!(timeout_header(-3.0), "0m");
        assert_eq!(timeout_header(2e8), "200000S");
    }

    #[test]
    fn givenIllegalMetadata_whenBuilt_thenGrpcJsErrors() {
        let entry = |key: &str, value: &str| KeyValue {
            key: key.into(),
            value: value.into(),
            disabled: None,
        };
        assert_eq!(
            build_metadata(&[entry("a b", "x")]).err().as_deref(),
            Some("Metadata key \"a b\" contains illegal characters")
        );
        assert_eq!(
            build_metadata(&[entry("x-bin", "x")]).err().as_deref(),
            Some("keys that end with '-bin' must have Buffer values")
        );
        assert!(build_metadata(&[entry("", "é"), entry("X-One", "1")]).is_ok());
    }
}
