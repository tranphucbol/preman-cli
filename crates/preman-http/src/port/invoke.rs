//! `invoke.ts`: one HTTP exchange, redirects included, resolved for success and failure alike.

use std::io::Read;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine;
use core_scripts_rs::send::HeaderValue;
use core_tls_rustls_rs::certs::TlsCertOptions;
use indexmap::IndexMap;
use url::Url;

use super::body::BodyBytes;
use super::cookies::CookieJar;
use super::headers::{KeyValue, find_header, to_outgoing_headers};
pub use super::pool::ConnectionPool;
pub use super::transport::{AbortSignal, HttpStreamOpen, HttpStreamSink};
use super::transport::{CANCELLED_MESSAGE, Hop, Limits, RawResponse, first_value, send};

/// The status of an exchange no response arrived for.
pub const NO_RESPONSE_STATUS: u16 = 0;
const DEFAULT_MAX_REDIRECTS: usize = 5;
const REDIRECT_STATUSES: [u16; 5] = [301, 302, 303, 307, 308];
const SEE_OTHER: u16 = 303;
const GET: &str = "GET";
const HEAD: &str = "HEAD";
const CONTENT_LENGTH: &str = "content-length";
const CONTENT_TYPE: &str = "content-type";
const CONTENT_ENCODING: &str = "content-encoding";
const COOKIE: &str = "Cookie";
/// Not forwarded to another origin: they were scoped to the first one.
const CROSS_ORIGIN_STRIPPED: [&str; 2] = ["authorization", "cookie"];
const IDENTITY_ENCODINGS: [&str; 2] = ["", "identity"];
/// zlib's words for an input that stops early, which is also an empty one.
const UNEXPECTED_END: &str = "unexpected end of file";
const INVALID_URL: &str = "Invalid URL";

pub struct HttpInvokeOptions<'a> {
    pub url: Url,
    pub method: String,
    /// Exact casing is preserved; a `Cookie` entry here wins over the jar.
    pub headers: Vec<KeyValue>,
    pub body: Option<BodyBytes>,
    /// Budget for the whole exchange, redirects included.
    pub timeout_ms: u64,
    pub jar: Option<&'a Mutex<CookieJar>>,
    pub max_redirects: Option<usize>,
    /// Resolved certificate material; inert on an `http:` hop.
    pub tls_certs: &'a TlsCertOptions,
    pub signal: Option<AbortSignal>,
    /// Reads a `text/event-stream` response as it arrives; without one the exchange is buffered.
    pub stream: Option<&'a mut dyn HttpStreamSink>,
    /// Keeps sockets open between exchanges; `None` dials for every hop. See [`ConnectionPool`].
    pub pool: Option<&'a ConnectionPool>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RedirectHop {
    pub status: u16,
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpInvokeResult {
    /// True for 2xx only.
    pub ok: bool,
    pub status_code: u16,
    pub status_message: String,
    /// Transport error text; empty when a response arrived.
    pub message: String,
    /// Method of the final hop, which a redirect may have rewritten.
    pub method: String,
    pub url: String,
    pub final_url: String,
    /// Headers actually sent on the final hop.
    pub request_headers: IndexMap<String, HeaderValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_body: Option<String>,
    pub body: String,
    pub headers: IndexMap<String, HeaderValue>,
    pub set_cookies: Vec<String>,
    pub redirects: Vec<RedirectHop>,
    pub duration_ms: f64,
    /// Why a stream stopped before the server closed it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cut_short: Option<String>,
    pub warnings: Vec<String>,
}

/// zlib's message for a failed inflate, as close as flate2 lets it be (ADR-003).
fn zlib_message(error: &std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::UnexpectedEof => UNEXPECTED_END.to_owned(),
        _ if error.to_string().contains("header") => "incorrect header check".to_owned(),
        _ => error.to_string(),
    }
}

fn inflate(mut reader: impl Read, input: &[u8]) -> Result<Vec<u8>, String> {
    if input.is_empty() {
        return Err(UNEXPECTED_END.to_owned());
    }
    let mut out = Vec::new();
    reader.read_to_end(&mut out).map_err(|e| zlib_message(&e))?;
    Ok(out)
}

/// Decompress per `content-encoding`, degrading to the raw bytes with a warning.
fn decode(buffer: Vec<u8>, encoding: Option<&str>, warnings: &mut Vec<String>) -> Vec<u8> {
    let codec = encoding.unwrap_or("").trim().to_lowercase();
    if IDENTITY_ENCODINGS.contains(&codec.as_str()) {
        return buffer;
    }
    let decoded = match codec.as_str() {
        "gzip" | "x-gzip" => inflate(flate2::read::MultiGzDecoder::new(&buffer[..]), &buffer),
        "br" => inflate(
            brotli_decompressor::Decompressor::new(&buffer[..], 4096),
            &buffer,
        ),
        // Some servers send raw deflate without the zlib wrapper.
        "deflate" => inflate(flate2::read::ZlibDecoder::new(&buffer[..]), &buffer)
            .or_else(|_| inflate(flate2::read::DeflateDecoder::new(&buffer[..]), &buffer)),
        _ => {
            warnings.push(format!(
                "unknown content-encoding \"{codec}\"; body left as received"
            ));
            return buffer;
        }
    };
    decoded.unwrap_or_else(|message| {
        warnings.push(format!(
            "could not decode the {codec} response body: {message}"
        ));
        buffer
    })
}

/// `charsetOf`: the `Buffer` encoding a `charset=` names, `utf8` for any other.
fn charset_of(content_type: Option<&str>) -> &'static str {
    const ENCODINGS: [&str; 12] = [
        "utf8",
        "utf-8",
        "ucs2",
        "ucs-2",
        "utf16le",
        "utf-16le",
        "latin1",
        "binary",
        "base64",
        "base64url",
        "hex",
        "ascii",
    ];
    let text = content_type.unwrap_or("");
    let lower = text.to_ascii_lowercase();
    let mut found = None;
    for (at, _) in lower.match_indices("charset") {
        let rest = lower[at + 7..].trim_start_matches(|c: char| c.is_ascii_whitespace());
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace());
        let rest = rest.strip_prefix('"').unwrap_or(rest);
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        if !name.is_empty() {
            found = Some(name.replacen("utf-8", "utf8", 1));
            break;
        }
    }
    found
        .and_then(|name| ENCODINGS.iter().copied().find(|known| *known == name))
        .unwrap_or("utf8")
}

/// `buffer.toString(encoding)`. Lone UTF-16 surrogates become U+FFFD: a Rust string cannot hold one.
fn to_string(bytes: &[u8], encoding: &str) -> String {
    match encoding {
        "latin1" | "binary" => bytes.iter().map(|&b| char::from(b)).collect(),
        "ascii" => bytes.iter().map(|&b| char::from(b & 0x7f)).collect(),
        "ucs2" | "ucs-2" | "utf16le" | "utf-16le" => {
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| u16::from_le_bytes(*p))
                .collect();
            String::from_utf16_lossy(&units)
        }
        "base64" => base64::engine::general_purpose::STANDARD.encode(bytes),
        "base64url" => base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes),
        "hex" => bytes.iter().map(|b| format!("{b:02x}")).collect(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// RFC 7231 §6.4: only 307/308 preserve the method, and 303 always drops the body.
fn rewrite_for_redirect(status: u16, method: &str) -> (String, bool) {
    match status {
        307 | 308 => (method.to_owned(), false),
        SEE_OTHER => ((if method == HEAD { HEAD } else { GET }).to_owned(), true),
        _ if method == GET || method == HEAD => (method.to_owned(), false),
        _ => (GET.to_owned(), true),
    }
}

fn report_body(body: Option<&BodyBytes>) -> Option<String> {
    body.map(|body| match body {
        BodyBytes::Text(text) => text.clone(),
        BodyBytes::Binary(bytes) => format!("<{} bytes>", bytes.len()),
    })
}

/// Perform one HTTP exchange, following redirects. A 500 is a result, not an error; a response
/// that never arrived is reported as [`NO_RESPONSE_STATUS`].
pub async fn invoke_http(mut options: HttpInvokeOptions<'_>) -> HttpInvokeResult {
    let started = Instant::now();
    let elapsed_ms = || started.elapsed().as_secs_f64() * 1e3;
    let mut warnings = Vec::new();
    let mut redirects = Vec::new();
    let max_redirects = options.max_redirects.unwrap_or(DEFAULT_MAX_REDIRECTS);
    let deadline = started + Duration::from_millis(options.timeout_ms);
    let initial_url = options.url.to_string();
    let mut url = options.url.clone();
    let mut method = options.method.clone();
    let mut headers = options.headers.clone();
    let mut body = options.body.take();

    loop {
        let mut hop_headers = headers.clone();
        if find_header(&hop_headers, COOKIE).is_none() {
            let cookie = options
                .jar
                .and_then(|jar| jar.lock().ok()?.header_for(&url));
            if let Some(cookie) = cookie {
                hop_headers.push(KeyValue {
                    key: COOKIE.to_owned(),
                    value: cookie,
                    disabled: None,
                });
            }
        }
        if let Some(bytes) = &body
            && find_header(&hop_headers, CONTENT_LENGTH).is_none()
        {
            let value = bytes.as_bytes().len().to_string();
            hop_headers.push(KeyValue {
                key: CONTENT_LENGTH.to_owned(),
                value,
                disabled: None,
            });
        }
        let outgoing = to_outgoing_headers(&hop_headers);
        let signal = options.signal.as_ref();
        let attempt = if signal.is_some_and(AbortSignal::aborted) {
            Err(super::transport::Failure {
                message: CANCELLED_MESSAGE.to_owned(),
                hints: Vec::new(),
            })
        } else if Instant::now() >= deadline {
            Err(super::transport::Failure {
                message: format!("timed out after {}ms", options.timeout_ms),
                hints: Vec::new(),
            })
        } else {
            let hop = Hop {
                url: &url,
                method: &method,
                headers: &outgoing,
                body: body.as_ref().map(BodyBytes::as_bytes),
                tls: options.tls_certs,
                pool: options.pool,
            };
            let limits = Limits {
                deadline,
                timeout_ms: options.timeout_ms,
                signal,
                started,
            };
            send(&hop, &limits, options.stream.as_deref_mut()).await
        };
        let raw: RawResponse = match attempt {
            Ok(raw) => raw,
            Err(failure) => {
                warnings.extend(failure.hints);
                return HttpInvokeResult {
                    ok: false,
                    status_code: NO_RESPONSE_STATUS,
                    status_message: String::new(),
                    message: failure.message,
                    method,
                    url: initial_url,
                    final_url: url.to_string(),
                    request_headers: outgoing,
                    request_body: report_body(body.as_ref()),
                    body: String::new(),
                    headers: IndexMap::new(),
                    set_cookies: Vec::new(),
                    redirects,
                    duration_ms: elapsed_ms(),
                    cut_short: None,
                    warnings,
                };
            }
        };

        if let Some(jar) = options.jar
            && let Ok(mut jar) = jar.lock()
        {
            jar.store_from(&url, &raw.set_cookies);
        }

        let location = if REDIRECT_STATUSES.contains(&raw.status) {
            raw.location.clone()
        } else {
            None
        };
        if let Some(location) = &location {
            if redirects.len() < max_redirects {
                // `new URL(location, url)` throws out of `invokeHttp`; here it ends the exchange
                // the way a transport failure does, with the same text.
                let Ok(next) = url.join(location) else {
                    let mut failed = finished(
                        raw,
                        method,
                        initial_url,
                        &url,
                        outgoing,
                        body.as_ref(),
                        redirects,
                        elapsed_ms(),
                        warnings,
                    );
                    failed.message = INVALID_URL.to_owned();
                    return failed;
                };
                redirects.push(RedirectHop {
                    status: raw.status,
                    from: url.to_string(),
                    to: next.to_string(),
                });
                if next.origin() != url.origin() {
                    headers.retain(|h| {
                        !CROSS_ORIGIN_STRIPPED.contains(&h.key.to_lowercase().as_str())
                    });
                }
                let (rewritten, drop_body) = rewrite_for_redirect(raw.status, &method);
                method = rewritten;
                if drop_body {
                    body = None;
                    headers.retain(|h| h.key.to_lowercase() != CONTENT_TYPE);
                }
                url = next;
                continue;
            }
            warnings.push(format!("stopped after {max_redirects} redirects"));
        }
        if let Some(reason) = &raw.cut_short {
            warnings.push(format!("the stream ended early: {reason}"));
        }
        return finished(
            raw,
            method,
            initial_url,
            &url,
            outgoing,
            body.as_ref(),
            redirects,
            elapsed_ms(),
            warnings,
        );
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "the fields of the result the loop has gathered"
)]
fn finished(
    raw: RawResponse,
    method: String,
    url: String,
    final_url: &Url,
    request_headers: IndexMap<String, HeaderValue>,
    body: Option<&BodyBytes>,
    redirects: Vec<RedirectHop>,
    duration_ms: f64,
    mut warnings: Vec<String>,
) -> HttpInvokeResult {
    let decoded = decode(
        raw.buffer,
        first_value(&raw.headers, CONTENT_ENCODING),
        &mut warnings,
    );
    let text = to_string(
        &decoded,
        charset_of(first_value(&raw.headers, CONTENT_TYPE)),
    );
    HttpInvokeResult {
        ok: (200..=299).contains(&raw.status),
        status_code: raw.status,
        status_message: raw.status_message,
        message: String::new(),
        method,
        url,
        final_url: final_url.to_string(),
        request_headers,
        request_body: report_body(body),
        body: text,
        headers: raw.headers,
        set_cookies: raw.set_cookies,
        redirects,
        duration_ms,
        cut_short: raw.cut_short,
        warnings,
    }
}

/// [`invoke_http`] on a runtime of its own, for callers that are not async.
pub fn invoke_http_blocking(options: HttpInvokeOptions<'_>) -> HttpInvokeResult {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    match runtime {
        Ok(runtime) => runtime.block_on(invoke_http(options)),
        Err(error) => HttpInvokeResult {
            ok: false,
            status_code: NO_RESPONSE_STATUS,
            status_message: String::new(),
            message: error.to_string(),
            method: options.method,
            url: options.url.to_string(),
            final_url: options.url.to_string(),
            request_headers: IndexMap::new(),
            request_body: report_body(options.body.as_ref()),
            body: String::new(),
            headers: IndexMap::new(),
            set_cookies: Vec::new(),
            redirects: Vec::new(),
            duration_ms: 0.0,
            cut_short: None,
            warnings: Vec::new(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charset_follows_the_typescript_regex() {
        assert_eq!(charset_of(Some("text/plain; charset=UTF-8")), "utf8");
        assert_eq!(
            charset_of(Some("text/plain;charset = \"latin1\"")),
            "latin1"
        );
        assert_eq!(charset_of(Some("text/plain; charset=iso-8859-1")), "utf8");
        assert_eq!(charset_of(Some("text/plain; charset=")), "utf8");
        assert_eq!(charset_of(None), "utf8");
    }

    #[test]
    fn redirects_rewrite_methods_per_rfc_7231() {
        assert_eq!(rewrite_for_redirect(302, "POST"), ("GET".to_owned(), true));
        assert_eq!(
            rewrite_for_redirect(307, "POST"),
            ("POST".to_owned(), false)
        );
        assert_eq!(rewrite_for_redirect(303, "HEAD"), ("HEAD".to_owned(), true));
        assert_eq!(rewrite_for_redirect(301, "GET"), ("GET".to_owned(), false));
    }
}
