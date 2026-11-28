//! The part of Node's global `fetch` (undici) that `proxy.ts` and `session.ts` use: one request
//! with undici's header list, its redirect rule and decompression, and `response.json()`.
//!
//! The wire is `core_http_rs::port::transport`, the same hand-written HTTP/1.1 client the http/
//! port sends with; this module only decides what undici would put on it. Every failure to get a
//! response is undici's `TypeError: fetch failed`.

use std::io::Read;
use std::time::{Duration, Instant};

use core_http_rs::port::pool::ConnectionPool;
use core_http_rs::port::transport::{Hop, Limits, first_value, send};
use core_scripts_rs::send::HeaderValue;
use core_tls_rustls_rs::certs::TlsCertOptions;
use core_yaml_rs::value::Value;
use indexmap::IndexMap;
use url::Url;

pub const FETCH_FAILED: &str = "fetch failed";
const UNEXPECTED_END: &str = "Unexpected end of JSON input";
const MAX_REDIRECTS: usize = 20;
/// undici's `headersTimeout` and `bodyTimeout`, the only clock a bare `fetch` runs under.
const UNDICI_TIMEOUT: Duration = Duration::from_secs(300);
const REDIRECT_STATUSES: [u16; 5] = [301, 302, 303, 307, 308];
const NULL_BODY_STATUSES: [u16; 4] = [101, 204, 205, 304];
const REQUEST_BODY_HEADERS: [&str; 4] = [
    "content-type",
    "content-encoding",
    "content-language",
    "content-location",
];
const V8_CONTEXT: usize = 10;

pub struct Response {
    pub status: u16,
    body: Result<Vec<u8>, String>,
}

impl Response {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// `response.json()`: UTF-8 with a BOM dropped, then `JSON.parse`.
    pub fn json(&self) -> Result<Value, String> {
        let bytes = self.body.as_ref().map_err(Clone::clone)?;
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        json_parse(&String::from_utf8_lossy(bytes))
    }
}

/// The headers undici writes, in its order: `host` and `connection` first, the caller's next,
/// then the defaults the caller did not set.
fn undici_headers(
    url: &Url,
    headers: &[(String, String)],
    body: Option<&[u8]>,
) -> IndexMap<String, HeaderValue> {
    let mut out = IndexMap::new();
    let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
    let host = format!("{}{port}", url.host_str().unwrap_or_default());
    let put = |out: &mut IndexMap<String, HeaderValue>, name: &str, value: String| {
        if !out.contains_key(name) {
            out.insert(name.to_owned(), HeaderValue::One(value));
        }
    };
    put(&mut out, "host", host);
    put(&mut out, "connection", "keep-alive".into());
    for (name, value) in headers {
        out.insert(name.to_ascii_lowercase(), HeaderValue::One(value.clone()));
    }
    let encodings = if url.scheme() == "https" {
        "br, gzip, deflate"
    } else {
        "gzip, deflate"
    };
    for (name, value) in [
        ("accept", "*/*"),
        ("accept-language", "*"),
        ("sec-fetch-mode", "cors"),
        ("user-agent", "node"),
        ("accept-encoding", encodings),
    ] {
        put(&mut out, name, value.into());
    }
    if let Some(body) = body {
        put(&mut out, "content-length", body.len().to_string());
    }
    out
}

/// `fetch(url, {method, headers, body})`. `pool` stands in for undici's global dispatcher, which
/// keeps a socket alive for the next request to the same origin; `None` dials every time.
pub async fn fetch(
    url: &str,
    method: &str,
    headers: &[(String, String)],
    body: Option<&[u8]>,
    tls: &TlsCertOptions,
    pool: Option<&ConnectionPool>,
) -> Result<Response, String> {
    let mut current = Url::parse(url).map_err(|_| format!("Failed to parse URL from {url}"))?;
    let (mut method, mut headers, mut body) = (method.to_owned(), headers.to_vec(), body);
    let started = Instant::now();
    for _ in 0..=MAX_REDIRECTS {
        if !matches!(current.scheme(), "http" | "https") {
            break;
        }
        let wire = undici_headers(&current, &headers, body);
        let hop = Hop {
            url: &current,
            method: &method,
            headers: &wire,
            body,
            tls,
            pool,
        };
        let limits = Limits {
            deadline: Instant::now() + UNDICI_TIMEOUT,
            timeout_ms: 0,
            signal: None,
            started,
        };
        let raw = send(&hop, &limits, None)
            .await
            .map_err(|_| FETCH_FAILED.to_owned())?;
        let next = raw.location.as_deref().map(|l| current.join(l));
        match next {
            Some(Ok(next)) if REDIRECT_STATUSES.contains(&raw.status) => {
                let to_get = (matches!(raw.status, 301 | 302) && method == "POST")
                    || (raw.status == 303 && !matches!(method.as_str(), "GET" | "HEAD"));
                if to_get {
                    method = "GET".into();
                    body = None;
                    headers.retain(|(n, _)| !REQUEST_BODY_HEADERS.contains(&n.as_str()));
                }
                current = next;
            }
            Some(Err(_)) if REDIRECT_STATUSES.contains(&raw.status) => break,
            _ => {
                let empty = NULL_BODY_STATUSES.contains(&raw.status) || method == "HEAD";
                let encoding = first_value(&raw.headers, "content-encoding");
                let body = if empty {
                    Ok(Vec::new())
                } else {
                    decode(raw.buffer, encoding.unwrap_or(""))
                };
                return Ok(Response {
                    status: raw.status,
                    body,
                });
            }
        }
    }
    Err(FETCH_FAILED.to_owned())
}

/// zlib's wording for the two failures a truncated or foreign body produces.
fn inflate(mut reader: impl Read) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    reader.read_to_end(&mut out).map_err(|e| match e.kind() {
        std::io::ErrorKind::UnexpectedEof => "unexpected end of file".to_owned(),
        _ if e.to_string().contains("header") => "incorrect header check".to_owned(),
        _ => e.to_string(),
    })?;
    Ok(out)
}

/// undici's decoders: each listed coding undone, last first; an unknown one leaves the body raw.
fn decode(buffer: Vec<u8>, encoding: &str) -> Result<Vec<u8>, String> {
    let codings: Vec<String> = encoding
        .split(',')
        .map(|c| c.trim().to_ascii_lowercase())
        .filter(|c| !c.is_empty())
        .collect();
    if codings
        .iter()
        .any(|c| !matches!(c.as_str(), "gzip" | "x-gzip" | "deflate" | "br"))
    {
        return Ok(buffer);
    }
    let mut body = buffer;
    for coding in codings.iter().rev() {
        body = match coding.as_str() {
            "br" => inflate(brotli_decompressor::Decompressor::new(&body[..], 4096))?,
            // undici sniffs the zlib header and inflates raw deflate without it.
            "deflate" if body.first().is_some_and(|b| b & 0x0f != 0x08) => {
                inflate(flate2::read::DeflateDecoder::new(&body[..]))?
            }
            "deflate" => inflate(flate2::read::ZlibDecoder::new(&body[..]))?,
            _ => inflate(flate2::read::MultiGzDecoder::new(&body[..]))?,
        };
    }
    Ok(body)
}

/// `JSON.parse`. V8's text for empty or truncated input and for a stray first token, the two a
/// non-JSON answer (an HTML error page, an empty body) produces; serde_json's for the rest
/// (ADR-003: library error text).
pub fn json_parse(text: &str) -> Result<Value, String> {
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(json) => Ok(Value::from_json(&json)),
        Err(error) => {
            let trimmed = text.trim_start_matches([' ', '\t', '\n', '\r']);
            match trimmed.chars().next() {
                None => Err(UNEXPECTED_END.to_owned()),
                _ if error.classify() == serde_json::error::Category::Eof => {
                    Err(UNEXPECTED_END.to_owned())
                }
                Some(c) if !matches!(c, '{' | '[' | '"' | '-' | '0'..='9' | 't' | 'f' | 'n') => {
                    Err(unexpected_token(text, text.len() - trimmed.len(), c))
                }
                _ => Err(stray(text, &error)
                    .or_else(|| trailing(text))
                    .unwrap_or_else(|| error.to_string())),
            }
        }
    }
}

/// A token where a value or a literal's next letter belongs: V8 names it as it does a first one.
fn stray(text: &str, error: &serde_json::Error) -> Option<String> {
    let what = error.to_string();
    if !(what.starts_with("expected value") || what.starts_with("expected ident")) {
        return None;
    }
    let line_start = text
        .split_inclusive('\n')
        .take(error.line().saturating_sub(1))
        .map(str::len)
        .sum::<usize>();
    let at = line_start + error.column().checked_sub(1)?;
    let token = text.get(at..)?.chars().next()?;
    Some(unexpected_token(text, at, token))
}

/// V8's text for a value followed by more than whitespace, with its UTF-16 position.
fn trailing(text: &str) -> Option<String> {
    let mut values = serde_json::Deserializer::from_str(text).into_iter::<serde_json::Value>();
    values.next()?.ok()?;
    let end = values.byte_offset();
    let rest = &text[end..];
    let at = end + rest.len() - rest.trim_start_matches([' ', '\t', '\n', '\r']).len();
    let before = &text[..at];
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    Some(format!(
        "Unexpected non-whitespace character after JSON at position {} (line {} column {})",
        before.encode_utf16().count(),
        before.matches('\n').count() + 1,
        before[line_start..].encode_utf16().count() + 1
    ))
}

/// V8's `Unexpected token` message, with up to ten UTF-16 units of context either side.
fn unexpected_token(text: &str, byte_at: usize, token: char) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    let at = text[..byte_at].encode_utf16().count();
    let slice = |from: usize, to: usize| String::from_utf16_lossy(&units[from..to]);
    let source = if units.len() <= V8_CONTEXT * 2 + 1 {
        format!("\"{text}\"")
    } else if at < V8_CONTEXT {
        format!("\"{}\"...", slice(0, at + V8_CONTEXT))
    } else if at >= units.len() - V8_CONTEXT {
        format!("...\"{}\"", slice(at - V8_CONTEXT, units.len()))
    } else {
        format!("...\"{}\"...", slice(at - V8_CONTEXT, at + V8_CONTEXT))
    };
    format!("Unexpected token '{token}', {source} is not valid JSON")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_errors_read_as_v8_for_non_json_answers() {
        let cases = [
            ("", "Unexpected end of JSON input"),
            ("  \n", "Unexpected end of JSON input"),
            ("{\"a\":", "Unexpected end of JSON input"),
            (
                "<html>",
                "Unexpected token '<', \"<html>\" is not valid JSON",
            ),
            (
                "<html><body>bad gateway</body></html>",
                "Unexpected token '<', \"<html><bod\"... is not valid JSON",
            ),
            (
                "not json!",
                "Unexpected token 'o', \"not json!\" is not valid JSON",
            ),
            (
                "{\"é\":\n [1, x]}",
                "Unexpected token 'x', \"{\"é\":\n [1, x]}\" is not valid JSON",
            ),
            (
                "{\"a\":\"é\"}\n  x",
                "Unexpected non-whitespace character after JSON at position 12 (line 2 column 3)",
            ),
        ];
        for (text, message) in cases {
            assert_eq!(json_parse(text).unwrap_err(), message, "{text:?}");
        }
    }
}
