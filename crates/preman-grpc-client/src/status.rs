//! What grpc-js makes of a response's headers and trailers: `Metadata.fromHttp2Headers`,
//! `handleTrailers`, the status names, and `getMap` as `invoke.ts` flattens it.

use core_http_rs::port::headers::js_order;
use core_protobuf_rs::base64;
use http::HeaderMap;
use indexmap::IndexMap;

pub const OK: f64 = 0.0;
pub const CANCELLED: f64 = 1.0;
pub const UNKNOWN: f64 = 2.0;
pub const DEADLINE_EXCEEDED: f64 = 4.0;
pub const PERMISSION_DENIED: f64 = 7.0;
pub const RESOURCE_EXHAUSTED: f64 = 8.0;
pub const UNIMPLEMENTED: f64 = 12.0;
pub const INTERNAL: f64 = 13.0;
pub const UNAVAILABLE: f64 = 14.0;
pub const UNAUTHENTICATED: f64 = 16.0;

const NAMES: [&str; 17] = [
    "OK",
    "CANCELLED",
    "UNKNOWN",
    "INVALID_ARGUMENT",
    "DEADLINE_EXCEEDED",
    "NOT_FOUND",
    "ALREADY_EXISTS",
    "PERMISSION_DENIED",
    "RESOURCE_EXHAUSTED",
    "FAILED_PRECONDITION",
    "ABORTED",
    "OUT_OF_RANGE",
    "UNIMPLEMENTED",
    "INTERNAL",
    "UNAVAILABLE",
    "DATA_LOSS",
    "UNAUTHENTICATED",
];
/// Node's `kSingleValueHeaders`: a repeat of one of these is dropped, not joined.
const SINGLE_VALUE: [&str; 33] = [
    "access-control-allow-credentials",
    "access-control-max-age",
    "access-control-request-method",
    "age",
    "authorization",
    "content-encoding",
    "content-language",
    "content-length",
    "content-location",
    "content-md5",
    "content-range",
    "content-type",
    "date",
    "dnt",
    "etag",
    "expires",
    "from",
    "host",
    "if-match",
    "if-modified-since",
    "if-none-match",
    "if-range",
    "if-unmodified-since",
    "last-modified",
    "location",
    "max-forwards",
    "proxy-authorization",
    "range",
    "referer",
    "retry-after",
    "tk",
    "upgrade-insecure-requests",
    "user-agent",
];
const SET_COOKIE: &str = "set-cookie";
const COOKIE: &str = "cookie";
const BINARY_SUFFIX: &str = "-bin";
const RESERVED_PREFIX: &str = "grpc-";
/// What `decodeURI` leaves encoded.
const URI_RESERVED: &str = ";/?:@&=+$,#";

/// `grpc.status[code] ?? String(code)`.
pub fn code_name(code: f64) -> String {
    let named = (code.fract() == 0.0 && (0.0..=16.0).contains(&code)).then(|| NAMES[code as usize]);
    named.map_or_else(
        || core_yaml_rs::value::number_to_string(code),
        str::to_owned,
    )
}

/// One metadata value: a string, or the bytes of a `-bin` key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MetaValue {
    Text(String),
    Binary(Vec<u8>),
}

/// grpc-js's `Metadata`: keys in first-insertion order, each with its values.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Metadata(IndexMap<String, Vec<MetaValue>>);

fn legal_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase() || b":_.-".contains(&b))
}

fn legal_text(value: &str) -> bool {
    value.bytes().all(|b| (b' '..=b'~').contains(&b))
}

impl Metadata {
    /// `add`; grpc-js logs and drops an entry it finds illegal when it reads headers.
    fn add(&mut self, key: &str, value: MetaValue) {
        let legal = legal_key(key)
            && match &value {
                MetaValue::Text(text) => !key.ends_with(BINARY_SUFFIX) && legal_text(text),
                MetaValue::Binary(_) => key.ends_with(BINARY_SUFFIX),
            };
        if legal {
            self.0.entry(key.to_owned()).or_default().push(value);
        }
    }

    pub fn remove(&mut self, key: &str) {
        self.0.shift_remove(key);
    }

    /// The first value of `key`, if it is a string.
    pub fn first_text(&self, key: &str) -> Option<&str> {
        match self.0.get(key)?.first()? {
            MetaValue::Text(text) => Some(text),
            MetaValue::Binary(_) => None,
        }
    }

    /// `fromHttp2Headers`, over the header object Node builds from the frame.
    pub fn from_headers(headers: &HeaderMap) -> Self {
        let mut metadata = Self::default();
        for name in headers.keys() {
            let key = name.as_str();
            let values: Vec<String> = headers
                .get_all(name)
                .iter()
                .map(|v| v.as_bytes().iter().map(|&b| char::from(b)).collect())
                .collect();
            let joined = match key {
                SET_COOKIE => values,
                _ if SINGLE_VALUE.contains(&key) => values.into_iter().take(1).collect(),
                COOKIE => vec![values.join("; ")],
                _ => vec![values.join(", ")],
            };
            for value in joined {
                if !key.ends_with(BINARY_SUFFIX) {
                    metadata.add(key, MetaValue::Text(value));
                } else if key.starts_with(RESERVED_PREFIX) {
                    metadata.add(key, MetaValue::Binary(base64::node_decode(&value)));
                } else {
                    for part in value.split(',') {
                        let decoded = base64::node_decode(part.trim());
                        metadata.add(key, MetaValue::Binary(decoded));
                    }
                }
            }
        }
        metadata
    }

    /// `flatten(md)` in `invoke.ts`: `getMap`'s first value of each key, as a string.
    pub fn flatten(&self) -> IndexMap<String, String> {
        let map = self
            .0
            .iter()
            .filter_map(|(key, values)| {
                let text = match values.first()? {
                    MetaValue::Text(text) => text.clone(),
                    MetaValue::Binary(bytes) => String::from_utf8_lossy(bytes).into_owned(),
                };
                Some((key.clone(), text))
            })
            .collect();
        js_order(map)
    }
}

/// A call's end as grpc-js reports it. `code` is `None` where grpc-js ends a call with an
/// undefined status (a compressed message it cannot decompress).
#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub code: Option<f64>,
    pub details: Option<String>,
    pub metadata: Metadata,
}

impl Status {
    pub fn new(code: f64, details: impl Into<String>) -> Self {
        Self {
            code: Some(code),
            details: Some(details.into()),
            metadata: Metadata::default(),
        }
    }

    /// `callErrorFromStatus`'s message: `${code} ${Status[code]}: ${details}`.
    pub fn error_message(&self) -> String {
        let code = self.code.map_or(
            "undefined".to_owned(),
            core_yaml_rs::value::number_to_string,
        );
        let name = self
            .code
            .filter(|c| c.fract() == 0.0 && (0.0..=16.0).contains(c))
            .map_or("undefined".to_owned(), code_name);
        let details = self.details.as_deref().unwrap_or("undefined");
        format!("{code} {name}: {details}")
    }
}

/// `mapHttpStatusCode`.
pub fn http_status(code: u16) -> Status {
    let mapped = match code {
        400 => INTERNAL,
        401 => UNAUTHENTICATED,
        403 => PERMISSION_DENIED,
        404 => UNIMPLEMENTED,
        429 | 502 | 503 | 504 => UNAVAILABLE,
        _ => UNKNOWN,
    };
    Status::new(mapped, format!("Received HTTP status code {code}"))
}

/// `decodeURI`, or `None` where it throws a `URIError`.
fn decode_uri(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    let hex = |at: usize| -> Option<u8> {
        let pair = text.get(at + 1..at + 3)?;
        u8::from_str_radix(pair, 16)
            .ok()
            .filter(|_| pair.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    while index < bytes.len() {
        if bytes[index] != b'%' {
            let c = text[index..].chars().next()?;
            out.push(c);
            index += c.len_utf8();
            continue;
        }
        let first = hex(index)?;
        if first < 0x80 {
            let c = char::from(first);
            if URI_RESERVED.contains(c) {
                out.push_str(&text[index..index + 3]);
            } else {
                out.push(c);
            }
            index += 3;
            continue;
        }
        let count = match first {
            0xc0..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xf7 => 4,
            _ => return None,
        };
        let mut sequence = vec![first];
        for k in 1..count {
            let at = index + 3 * k;
            (bytes.get(at) == Some(&b'%')).then_some(())?;
            sequence.push(hex(at)?);
        }
        out.push_str(std::str::from_utf8(&sequence).ok()?);
        index += 3 * count;
    }
    Some(out)
}

/// `handleTrailers`: the status a trailer block (or a trailers-only response) carries.
pub fn from_trailers(headers: &HeaderMap, http_status_code: Option<u16>) -> Status {
    let mut metadata = Metadata::from_headers(headers);
    let status = metadata.first_text("grpc-status").map(str::to_owned);
    if let Some(status) = status {
        let code = core_protobuf_rs::jsval::string_to_number(&status);
        metadata.remove("grpc-status");
        let mut details = String::new();
        if let Some(message) = metadata.first_text("grpc-message").map(str::to_owned) {
            details = decode_uri(&message).unwrap_or(message);
            metadata.remove("grpc-message");
        }
        return Status {
            code: Some(code),
            details: Some(details),
            metadata,
        };
    }
    let mut status = match http_status_code.filter(|&c| c != 0) {
        Some(code) => http_status(code),
        None => Status::new(UNKNOWN, "No status information received"),
    };
    status.metadata = metadata;
    status
}

#[cfg(test)]
#[expect(
    non_snake_case,
    reason = "tests are named givenX_whenY_thenZ (AGENTS.md)"
)]
mod tests {
    use super::*;

    #[test]
    fn givenPercentEncodedMessage_whenDecoded_thenFollowsDecodeUri() {
        assert_eq!(decode_uri("a%20b%2Fc").as_deref(), Some("a b%2Fc"));
        assert_eq!(decode_uri("caf%C3%A9").as_deref(), Some("café"));
        assert_eq!(decode_uri("%E0%A4%A"), None);
        assert_eq!(decode_uri("%C0%80"), None);
        assert_eq!(decode_uri("100%"), None);
    }

    #[test]
    fn givenStatusNumbers_whenNamed_thenGrpcJsNames() {
        assert_eq!(code_name(14.0), "UNAVAILABLE");
        assert_eq!(code_name(99.0), "99");
        assert_eq!(code_name(f64::NAN), "NaN");
    }
}
