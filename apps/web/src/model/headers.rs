//! The header names and values the Headers grid offers (record 117). A page constant: the names
//! are the HTTP standard's, not the workspace's, so no engine call is spent on them.

/// The request headers worth a list, in their registered spelling. Response-only headers are
/// left out: nobody sends them.
pub const HEADER_NAMES: &[&str] = &[
    "Accept",
    "Accept-Charset",
    "Accept-Encoding",
    "Accept-Language",
    "Access-Control-Request-Headers",
    "Access-Control-Request-Method",
    "Authorization",
    "Cache-Control",
    "Connection",
    "Content-Disposition",
    "Content-Encoding",
    "Content-Language",
    "Content-Length",
    "Content-Type",
    "Cookie",
    "Date",
    "Expect",
    "Forwarded",
    "From",
    "Host",
    "Idempotency-Key",
    "If-Match",
    "If-Modified-Since",
    "If-None-Match",
    "If-Range",
    "If-Unmodified-Since",
    "Origin",
    "Pragma",
    "Prefer",
    "Proxy-Authorization",
    "Range",
    "Referer",
    "TE",
    "Upgrade",
    "User-Agent",
    "Via",
    "X-Api-Key",
    "X-Correlation-ID",
    "X-Forwarded-For",
    "X-Forwarded-Host",
    "X-Forwarded-Proto",
    "X-Request-ID",
    "traceparent",
];

const CONTENT_TYPES: &[&str] = &[
    "application/json",
    "application/x-www-form-urlencoded",
    "multipart/form-data",
    "text/plain",
    "application/xml",
    "text/xml",
    "application/octet-stream",
];
const ACCEPTS: &[&str] = &[
    "application/json",
    "*/*",
    "text/plain",
    "application/xml",
    "text/html",
    "text/event-stream",
];
/// What `preman-http`'s `decode` inflates (`invoke.rs`): asking for another codec gets a body
/// preman shows undecoded.
const ENCODINGS: &[&str] = &["gzip", "br", "deflate", "gzip, deflate, br"];
/// The scheme words; the credential after them is typed, or picked from the variables after `{{`.
const AUTHORIZATIONS: &[&str] = &["Bearer ", "Basic "];
const CACHE_CONTROLS: &[&str] = &["no-cache", "no-store", "max-age=0"];
const CONNECTIONS: &[&str] = &["keep-alive", "close"];

const VALUES: &[(&str, &[&str])] = &[
    ("Content-Type", CONTENT_TYPES),
    ("Accept", ACCEPTS),
    ("Accept-Encoding", ENCODINGS),
    ("Authorization", AUTHORIZATIONS),
    ("Cache-Control", CACHE_CONTROLS),
    ("Connection", CONNECTIONS),
];

/// The values offered for header `name`, matched case-insensitively as HTTP matches header
/// names; empty for a header with no short list of values.
pub fn header_values(name: &str) -> &'static [&'static str] {
    let name = name.trim();
    VALUES
        .iter()
        .find(|(header, _)| header.eq_ignore_ascii_case(name))
        .map_or(&[], |(_, values)| values)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The codecs `preman-http/src/invoke.rs` `decode` inflates. `apps/web` may not depend on the
    /// engine, so the list is pinned here rather than shared.
    const DECODED: &[&str] = &["gzip", "br", "deflate"];

    #[test]
    fn given_lowercase_content_type_when_values_are_asked_then_json_is_offered() {
        assert!(header_values("content-type").contains(&"application/json"));
        assert!(header_values(" CONTENT-TYPE ").contains(&"application/json"));
    }

    #[test]
    fn given_accept_encoding_when_values_are_asked_then_only_decoded_codecs_are_offered() {
        let values = header_values("accept-encoding");
        assert!(!values.is_empty());
        for value in values {
            for codec in value.split(',') {
                assert!(DECODED.contains(&codec.trim()), "{codec} is not decoded");
            }
        }
    }

    #[test]
    fn given_a_header_without_a_short_list_when_values_are_asked_then_none_are_offered() {
        assert!(header_values("X-Request-ID").is_empty());
    }

    #[test]
    fn given_the_names_when_read_then_none_is_listed_twice() {
        for (at, name) in HEADER_NAMES.iter().enumerate() {
            assert!(
                !HEADER_NAMES[at + 1..]
                    .iter()
                    .any(|other| other.eq_ignore_ascii_case(name)),
                "{name} twice"
            );
        }
        for (header, _) in VALUES {
            assert!(HEADER_NAMES.contains(header), "{header} has values but no name");
        }
    }
}
