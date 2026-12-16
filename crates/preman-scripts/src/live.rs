//! Port of `scripts/property-list.ts` and `scripts/live-request.ts`: the request a script edits.
//!
//! The state lives here, in Rust, because the HTTP and gRPC paths read it after the scripts ran;
//! the `pm.request` objects a script sees are a JavaScript facade over it (`js/pm.ts`).

use indexmap::IndexMap;
use preman_errors::PremanError;

pub const FROZEN_REQUEST_MESSAGE: &str = "pm.request is read-only after the request has been sent";
const DEFAULT_PROTOCOL: &str = "http";

/// One entry of a [`PropertyList`]. Values are strings: the facade passes `String(value)`, where
/// the TypeScript kept whatever the script gave and stringified it only on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Property {
    pub key: String,
    pub value: String,
    pub disabled: bool,
    /// What a multipart part carries besides its key and value; `None` on every other list.
    pub part: Option<FormPart>,
}

impl Property {
    pub fn new(key: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            value: value.into(),
            disabled: false,
            part: None,
        }
    }
}

/// A `pm.request.body.formdata` entry's `type`, `src` and `contentType`, as the v3 schema
/// writes a part. `src` is a list because one file part may name several files.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FormPart {
    pub kind: Option<String>,
    pub src: Option<FormSource>,
    pub content_type: Option<String>,
}

/// A file part's `src`: one path, or several, kept in the shape the author wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormSource {
    One(String),
    Many(Vec<String>),
}

/// What a script passes to `add`/`upsert`: the key is `None` when it was not a string.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NewProperty {
    pub key: Option<String>,
    pub value: String,
    pub disabled: bool,
    pub part: Option<FormPart>,
}

fn frozen_error() -> PremanError {
    PremanError::new(FROZEN_REQUEST_MESSAGE)
}

/// Postman's `PropertyList` (`PropertyList`): an ordered, duplicate-friendly key/value list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertyList {
    entries: Vec<Property>,
    case_insensitive: bool,
    label: String,
    frozen: bool,
    changed: bool,
}

impl PropertyList {
    pub fn new(entries: Vec<Property>, case_insensitive: bool, label: impl Into<String>) -> Self {
        Self {
            entries,
            case_insensitive,
            label: label.into(),
            frozen: false,
            changed: false,
        }
    }

    /// Request headers and gRPC metadata: keys match case-insensitively.
    pub fn headers(entries: Vec<Property>) -> Self {
        Self::new(entries, true, "request headers")
    }

    pub fn metadata(entries: Vec<Property>) -> Self {
        Self::new(entries, true, "request metadata")
    }

    pub fn query(entries: Vec<Property>) -> Self {
        Self::new(entries, false, "request query parameters")
    }

    pub fn form(entries: Vec<Property>) -> Self {
        Self::new(entries, false, "request body fields")
    }

    pub fn form_parts(entries: Vec<Property>) -> Self {
        Self::new(entries, false, "request body parts")
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn is_frozen(&self) -> bool {
        self.frozen
    }

    /// Whether any edit went through this list (the TypeScript's `onChange`).
    pub fn changed(&self) -> bool {
        self.changed
    }

    fn assert_mutable(&self) -> Result<(), PremanError> {
        if self.frozen {
            Err(frozen_error())
        } else {
            Ok(())
        }
    }

    fn keys_match(&self, a: &str, b: &str) -> bool {
        if self.case_insensitive {
            js_lower(a) == js_lower(b)
        } else {
            a == b
        }
    }

    fn normalize(&self, entry: NewProperty) -> Result<Property, PremanError> {
        match entry.key {
            Some(key) if !key.is_empty() => Ok(Property {
                key,
                value: entry.value,
                disabled: entry.disabled,
                part: entry.part,
            }),
            _ => Err(PremanError::new("add() needs a key")
                .with_details([format!("Could not add to {}.", self.label)])),
        }
    }

    pub fn add(&mut self, entry: NewProperty) -> Result<(), PremanError> {
        self.assert_mutable()?;
        let entry = self.normalize(entry)?;
        self.entries.push(entry);
        self.changed = true;
        Ok(())
    }

    pub fn upsert(&mut self, entry: NewProperty) -> Result<(), PremanError> {
        self.assert_mutable()?;
        let entry = self.normalize(entry)?;
        match self
            .entries
            .iter()
            .position(|e| self.keys_match(&e.key, &entry.key))
        {
            Some(index) => self.entries[index] = entry,
            None => self.entries.push(entry),
        }
        self.changed = true;
        Ok(())
    }

    pub fn remove(&mut self, key: &str) -> Result<(), PremanError> {
        self.assert_mutable()?;
        let before = self.entries.len();
        let case_insensitive = self.case_insensitive;
        self.entries.retain(|e| {
            !(if case_insensitive {
                js_lower(&e.key) == js_lower(key)
            } else {
                e.key == key
            })
        });
        if self.entries.len() != before {
            self.changed = true;
        }
        Ok(())
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|e| self.keys_match(&e.key, key))
            .map(|e| e.value.as_str())
    }

    pub fn has(&self, key: &str) -> bool {
        self.entries.iter().any(|e| self.keys_match(&e.key, key))
    }

    pub fn count(&self) -> usize {
        self.entries.len()
    }

    pub fn idx(&self, index: usize) -> Option<&Property> {
        self.entries.get(index)
    }

    pub fn all(&self) -> &[Property] {
        &self.entries
    }

    /// Entries not switched off (`enabled`).
    pub fn enabled(&self) -> impl Iterator<Item = &Property> {
        self.entries.iter().filter(|e| !e.disabled)
    }

    /// Last write wins; keys lowercased when the list is case-insensitive (`toObject`).
    pub fn to_object(&self) -> IndexMap<String, String> {
        preman_vars::store::js_object(self.entries.iter().map(|e| {
            let key = if self.case_insensitive {
                js_lower(&e.key)
            } else {
                e.key.clone()
            };
            (key, e.value.clone())
        }))
    }

    pub fn freeze(&mut self) {
        self.frozen = true;
    }

    /// Replace every entry, as the runner does after resolving templates. Not a script edit.
    pub fn replace_all(&mut self, entries: Vec<Property>) {
        self.entries = entries;
    }
}

/// `String.prototype.toLowerCase` for the keys HTTP and gRPC use.
fn js_lower(text: &str) -> String {
    text.to_lowercase()
}

const URI_UNRESERVED: &[u8] = b"-_.!~*'()";

/// `encodeURIComponent`.
pub fn encode_uri_component(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || URI_UNRESERVED.contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// `decodeURIComponent`, `None` where it would throw a URIError.
pub fn decode_uri_component(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = text.get(index + 1..index + 3)?;
            out.push(
                u8::from_str_radix(hex, 16)
                    .ok()
                    .filter(|_| hex.bytes().all(|b| b.is_ascii_hexdigit()))?,
            );
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn decode_query_part(value: &str) -> String {
    let spaced = value.replace('+', " ");
    decode_uri_component(&spaced).unwrap_or_else(|| value.to_string())
}

fn restore_braces(encoded: String) -> String {
    encoded.replace("%7B", "{").replace("%7D", "}")
}

fn encode_query_part(value: &str) -> String {
    restore_braces(encode_uri_component(value).replace("%20", "+"))
}

/// `encodeURIComponent`, but an already-encoded `%XX` stays as it was.
fn encode_path_part(value: &str) -> String {
    let encoded = encode_uri_component(value);
    let mut out = String::with_capacity(encoded.len());
    let mut rest = encoded.as_str();
    while let Some(at) = rest.find("%25") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 3..];
        let hex = after
            .get(..2)
            .filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()));
        if let Some(hex) = hex {
            out.push('%');
            out.push_str(hex);
            rest = &after[2..];
        } else {
            out.push_str("%25");
            rest = after;
        }
    }
    out.push_str(rest);
    restore_braces(out)
}

/// The `application/x-www-form-urlencoded` serializer `URLSearchParams.toString` uses.
pub fn form_urlencode(
    pairs: impl IntoIterator<Item = (impl AsRef<str>, impl AsRef<str>)>,
) -> String {
    fn byte_serialize(text: &str, out: &mut String) {
        for byte in text.bytes() {
            match byte {
                b' ' => out.push('+'),
                b'*' | b'-' | b'.' | b'_' => out.push(char::from(byte)),
                _ if byte.is_ascii_alphanumeric() => out.push(char::from(byte)),
                _ => out.push_str(&format!("%{byte:02X}")),
            }
        }
    }
    let mut out = String::new();
    for (key, value) in pairs {
        if !out.is_empty() {
            out.push('&');
        }
        byte_serialize(key.as_ref(), &mut out);
        out.push('=');
        byte_serialize(value.as_ref(), &mut out);
    }
    out
}

fn parse_query(raw: Option<&str>) -> Vec<Property> {
    let Some(raw) = raw.filter(|r| !r.is_empty()) else {
        return Vec::new();
    };
    raw.split('&')
        .map(|pair| match pair.split_once('=') {
            Some((key, value)) => Property::new(decode_query_part(key), decode_query_part(value)),
            None => Property::new(decode_query_part(pair), ""),
        })
        .collect()
}

const JS_LINE_TERMINATORS: [char; 4] = ['\n', '\r', '\u{2028}', '\u{2029}'];

/// The pieces `URL_PATTERN` captures.
struct UrlParts<'a> {
    scheme: &'a str,
    authority: &'a str,
    path: &'a str,
    query: Option<&'a str>,
    hash: Option<&'a str>,
}

fn split_url(text: &str) -> Option<UrlParts<'_>> {
    let (scheme, rest) = text.split_once("://")?;
    if !is_scheme(scheme) {
        return None;
    }
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, rest) = rest.split_at(authority_end);
    let path_end = rest.find(['?', '#']).unwrap_or(rest.len());
    let (path, rest) = rest.split_at(path_end);
    let (query, rest) = match rest.strip_prefix('?') {
        Some(after) => {
            let end = after.find('#').unwrap_or(after.len());
            (Some(&after[..end]), &after[end..])
        }
        None => (None, rest),
    };
    let hash = rest.strip_prefix('#');
    if hash.is_some_and(|h| h.contains(JS_LINE_TERMINATORS)) {
        return None;
    }
    Some(UrlParts {
        scheme,
        authority,
        path,
        query,
        hash,
    })
}

fn is_scheme(scheme: &str) -> bool {
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
}

/// `/^[a-z][a-z0-9+.-]*:\/\//i`.
fn has_scheme(text: &str) -> bool {
    text.split_once("://")
        .is_some_and(|(scheme, _)| is_scheme(scheme))
}

/// Postman's `Url` (`Url`): the parts a script reads and writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url {
    protocol: String,
    host: Vec<String>,
    port: Option<String>,
    path: Vec<String>,
    authored_path: Vec<String>,
    raw_path: String,
    query: PropertyList,
    raw_query: Option<String>,
    /// How many query entries came from `raw_query`; the rest were passed in beside the url.
    raw_count: usize,
    /// The url was written without a scheme, so it is shown without one: `{{base_url}}/pay`
    /// must not turn into `http://{{base_url}}/pay` before the variable is resolved.
    implicit_protocol: bool,
    hash: Option<String>,
    frozen: bool,
}

fn invalid_url(raw: &str) -> PremanError {
    PremanError::new(format!("request url \"{raw}\" is not a valid url"))
}

impl Url {
    /// `Url.parse`: `extra_query` is appended after the url's own parameters.
    pub fn parse(raw: &str, extra_query: Vec<Property>) -> Result<Self, PremanError> {
        Self::parse_with(raw, extra_query, false)
    }

    /// A url that may still hold `{{variables}}`, as Postman hands it to a pre-request script:
    /// without a scheme of its own it is shown without one, so resolving the text it prints
    /// gives back the url the author wrote.
    pub fn parse_template(raw: &str, extra_query: Vec<Property>) -> Result<Self, PremanError> {
        Self::parse_with(raw, extra_query, true)
    }

    fn parse_with(
        raw: &str,
        extra_query: Vec<Property>,
        keep_implicit: bool,
    ) -> Result<Self, PremanError> {
        let text = raw.trim();
        let implicit_protocol = keep_implicit && !has_scheme(text);
        let absolute = if has_scheme(text) {
            text.to_string()
        } else {
            format!("{DEFAULT_PROTOCOL}://{text}")
        };
        let UrlParts {
            scheme,
            authority,
            path: raw_path,
            query: raw_query,
            hash,
        } = split_url(&absolute).ok_or_else(|| invalid_url(raw))?;
        let (hostname, port) = if let Some(inner) = authority.strip_prefix('[') {
            let close = inner.find(']').ok_or_else(|| invalid_url(raw))?;
            let tail = &inner[close + 1..];
            let port = tail.strip_prefix(':').filter(|p| !p.is_empty());
            (&inner[..close], port)
        } else {
            match authority.rfind(':') {
                Some(at) => (
                    &authority[..at],
                    Some(&authority[at + 1..]).filter(|p| !p.is_empty()),
                ),
                None => (authority, None),
            }
        };
        if hostname.is_empty() {
            return Err(PremanError::new(format!(
                "request url \"{raw}\" has no host"
            )));
        }
        let host = if hostname.contains(':') {
            vec![hostname.to_string()]
        } else {
            hostname.split('.').map(str::to_string).collect()
        };
        let path: Vec<String> = if raw_path.len() > 1 {
            raw_path[1..].split('/').map(str::to_string).collect()
        } else {
            Vec::new()
        };
        let mut query = parse_query(raw_query);
        let raw_count = query.len();
        query.extend(extra_query);
        Ok(Self {
            protocol: scheme.to_lowercase(),
            host,
            port: port.map(str::to_string),
            authored_path: path.clone(),
            path,
            raw_path: raw_path.to_string(),
            query: PropertyList::query(query),
            raw_query: raw_query.map(str::to_string),
            raw_count,
            implicit_protocol,
            hash: hash.filter(|h| !h.is_empty()).map(str::to_string),
            frozen: false,
        })
    }

    fn assert_mutable(&self) -> Result<(), PremanError> {
        if self.frozen {
            Err(frozen_error())
        } else {
            Ok(())
        }
    }

    pub fn protocol(&self) -> &str {
        &self.protocol
    }
    pub fn host(&self) -> &[String] {
        &self.host
    }
    pub fn port(&self) -> Option<&str> {
        self.port.as_deref()
    }
    pub fn path(&self) -> &[String] {
        &self.path
    }
    pub fn hash(&self) -> Option<&str> {
        self.hash.as_deref()
    }
    pub fn query(&self) -> &PropertyList {
        &self.query
    }
    pub fn is_frozen(&self) -> bool {
        self.frozen
    }

    /// The query list for an edit; a frozen url's list refuses it itself.
    pub fn query_mut(&mut self) -> &mut PropertyList {
        &mut self.query
    }

    /// Takes `String(value)`; a trailing `:` is dropped, as `location.protocol` allows.
    pub fn set_protocol(&mut self, value: &str) -> Result<(), PremanError> {
        self.assert_mutable()?;
        self.protocol = value.strip_suffix(':').unwrap_or(value).to_lowercase();
        self.implicit_protocol = false;
        Ok(())
    }

    pub fn set_host(&mut self, value: Vec<String>) -> Result<(), PremanError> {
        self.assert_mutable()?;
        self.host = value;
        Ok(())
    }

    pub fn set_path(&mut self, value: Vec<String>) -> Result<(), PremanError> {
        self.assert_mutable()?;
        self.path = value;
        Ok(())
    }

    /// `None` or an empty string clears the port.
    pub fn set_port(&mut self, value: Option<&str>) -> Result<(), PremanError> {
        self.assert_mutable()?;
        self.port = value.filter(|v| !v.is_empty()).map(str::to_string);
        Ok(())
    }

    pub fn set_hash(&mut self, value: Option<&str>) -> Result<(), PremanError> {
        self.assert_mutable()?;
        self.hash = value
            .filter(|v| !v.is_empty())
            .map(|v| v.strip_prefix('#').unwrap_or(v).to_string());
        Ok(())
    }

    /// `pm.request.url.query = ...` is refused: the list is edited through its methods.
    pub fn refuse_query_assignment(&self) -> PremanError {
        self.assert_mutable().err().unwrap_or_else(|| {
            PremanError::new("pm.request.url.query must be edited through its PropertyList methods")
        })
    }

    pub fn freeze(&mut self) {
        self.frozen = true;
        self.query.freeze();
    }
}

impl std::fmt::Display for Url {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let joined = self.host.join(".");
        let host = if joined.contains(':') {
            format!("[{joined}]")
        } else {
            joined
        };
        let port = self
            .port
            .as_ref()
            .map(|p| format!(":{p}"))
            .unwrap_or_default();
        let path = if self.path == self.authored_path {
            self.raw_path.clone()
        } else if self.path.is_empty() {
            String::new()
        } else {
            format!(
                "/{}",
                self.path
                    .iter()
                    .map(|p| encode_path_part(p))
                    .collect::<Vec<_>>()
                    .join("/")
            )
        };
        let encoded = |entries: &mut dyn Iterator<Item = &Property>| {
            entries
                .filter(|e| !e.disabled)
                .map(|e| {
                    format!(
                        "{}={}",
                        encode_query_part(&e.key),
                        encode_query_part(&e.value)
                    )
                })
                .collect::<Vec<_>>()
                .join("&")
        };
        let search = match &self.raw_query {
            // The url's own query keeps its authored spelling; params passed in beside it follow.
            Some(raw) if !self.query.changed() => {
                let extra = encoded(&mut self.query.all().iter().skip(self.raw_count));
                match (raw.is_empty(), extra.is_empty()) {
                    (_, true) => format!("?{raw}"),
                    (true, false) => format!("?{extra}"),
                    (false, false) => format!("?{raw}&{extra}"),
                }
            }
            _ => {
                let joined = encoded(&mut self.query.all().iter());
                if joined.is_empty() {
                    joined
                } else {
                    format!("?{joined}")
                }
            }
        };
        let hash = self
            .hash
            .as_ref()
            .map(|h| format!("#{h}"))
            .unwrap_or_default();
        if self.implicit_protocol {
            return write!(f, "{host}{port}{path}{search}{hash}");
        }
        write!(f, "{}://{host}{port}{path}{search}{hash}", self.protocol)
    }
}

const BODY_CONTENT_TYPES: [(&str, &str); 7] = [
    ("json", "application/json"),
    ("text", "text/plain"),
    ("xml", "application/xml"),
    ("html", "text/html"),
    ("javascript", "application/javascript"),
    ("urlencoded", "application/x-www-form-urlencoded"),
    ("graphql", "application/json"),
];

/// The request body a script can edit (`LiveBody`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveBody {
    mode: Option<String>,
    raw: String,
    urlencoded: PropertyList,
    formdata: PropertyList,
    changed: bool,
    frozen: bool,
}

impl LiveBody {
    pub fn new(mode: Option<&str>, raw: impl Into<String>, urlencoded: Vec<Property>) -> Self {
        Self {
            mode: mode.filter(|m| !m.is_empty()).map(str::to_string),
            raw: raw.into(),
            urlencoded: PropertyList::form(urlencoded),
            formdata: PropertyList::form_parts(Vec::new()),
            changed: false,
            frozen: false,
        }
    }

    /// The same body with its multipart parts, which only a formdata body has.
    pub fn with_formdata(mut self, parts: Vec<Property>) -> Self {
        self.formdata = PropertyList::form_parts(parts);
        self
    }

    fn assert_mutable(&self) -> Result<(), PremanError> {
        if self.frozen {
            Err(frozen_error())
        } else {
            Ok(())
        }
    }

    pub fn mode(&self) -> Option<&str> {
        self.mode.as_deref()
    }
    pub fn raw(&self) -> &str {
        &self.raw
    }
    pub fn urlencoded(&self) -> &PropertyList {
        &self.urlencoded
    }
    pub fn urlencoded_mut(&mut self) -> &mut PropertyList {
        &mut self.urlencoded
    }
    pub fn formdata(&self) -> &PropertyList {
        &self.formdata
    }
    pub fn formdata_mut(&mut self) -> &mut PropertyList {
        &mut self.formdata
    }

    /// Whether a script edited the body, so the caller re-encodes it.
    pub fn changed(&self) -> bool {
        self.changed || self.urlencoded.changed() || self.formdata.changed()
    }

    pub fn set_mode(&mut self, value: Option<&str>) -> Result<(), PremanError> {
        self.assert_mutable()?;
        self.mode = value.filter(|v| !v.is_empty()).map(str::to_lowercase);
        self.changed = true;
        Ok(())
    }

    pub fn set_raw(&mut self, value: &str) -> Result<(), PremanError> {
        self.assert_mutable()?;
        self.raw = value.to_string();
        self.changed = true;
        Ok(())
    }

    pub fn refuse_urlencoded_assignment(&self) -> PremanError {
        self.assert_mutable().err().unwrap_or_else(|| {
            PremanError::new(
                "pm.request.body.urlencoded must be edited through its PropertyList methods",
            )
        })
    }

    pub fn refuse_formdata_assignment(&self) -> PremanError {
        self.assert_mutable().err().unwrap_or_else(|| {
            PremanError::new(
                "pm.request.body.formdata must be edited through its PropertyList methods",
            )
        })
    }

    /// The bytes to send (`toWire`): `None` when there is nothing to send.
    pub fn to_wire(&self) -> Option<String> {
        if self.mode.as_deref() == Some("urlencoded") {
            let pairs: Vec<_> = self
                .urlencoded
                .enabled()
                .map(|e| (e.key.as_str(), e.value.as_str()))
                .collect();
            return if pairs.is_empty() {
                None
            } else {
                Some(form_urlencode(pairs))
            };
        }
        if self.raw.is_empty() {
            None
        } else {
            Some(self.raw.clone())
        }
    }

    /// The content type the mode implies, when there is a body (`contentType`).
    pub fn content_type(&self) -> Option<&'static str> {
        self.to_wire()?;
        let mode = self.mode.as_deref()?;
        BODY_CONTENT_TYPES
            .iter()
            .find(|(m, _)| *m == mode)
            .map(|(_, t)| *t)
    }

    pub fn freeze(&mut self) {
        self.frozen = true;
        self.urlencoded.freeze();
        self.formdata.freeze();
    }
}

/// `LiveHttpRequest` and `LiveGrpcRequest`: what `pm.request` is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveRequest {
    Http {
        url: Url,
        method: String,
        headers: PropertyList,
        body: LiveBody,
    },
    Grpc {
        url: Url,
        method_path: String,
        metadata: PropertyList,
        body: LiveBody,
    },
    /// A Kafka request's first message: the first broker as the URL, the topic as the method,
    /// its headers and its value (record 124).
    Kafka {
        url: Url,
        topic: String,
        headers: PropertyList,
        body: LiveBody,
    },
}

impl LiveRequest {
    pub fn http(
        url: Url,
        method: impl Into<String>,
        headers: Vec<Property>,
        body: LiveBody,
    ) -> Self {
        Self::Http {
            url,
            method: method.into(),
            headers: PropertyList::headers(headers),
            body,
        }
    }

    pub fn grpc(
        url: Url,
        method_path: impl Into<String>,
        metadata: Vec<Property>,
        body: LiveBody,
    ) -> Self {
        Self::Grpc {
            url,
            method_path: method_path.into(),
            metadata: PropertyList::metadata(metadata),
            body,
        }
    }

    pub fn kafka(
        url: Url,
        topic: impl Into<String>,
        headers: Vec<Property>,
        body: LiveBody,
    ) -> Self {
        Self::Kafka {
            url,
            topic: topic.into(),
            headers: PropertyList::headers(headers),
            body,
        }
    }

    pub fn protocol(&self) -> &'static str {
        match self {
            Self::Http { .. } => "http",
            Self::Grpc { .. } => "grpc",
            Self::Kafka { .. } => "kafka",
        }
    }

    pub fn url(&self) -> &Url {
        match self {
            Self::Http { url, .. } | Self::Grpc { url, .. } | Self::Kafka { url, .. } => url,
        }
    }

    pub fn url_mut(&mut self) -> &mut Url {
        match self {
            Self::Http { url, .. } | Self::Grpc { url, .. } | Self::Kafka { url, .. } => url,
        }
    }

    pub fn body(&self) -> &LiveBody {
        match self {
            Self::Http { body, .. } | Self::Grpc { body, .. } | Self::Kafka { body, .. } => body,
        }
    }

    pub fn body_mut(&mut self) -> &mut LiveBody {
        match self {
            Self::Http { body, .. } | Self::Grpc { body, .. } | Self::Kafka { body, .. } => body,
        }
    }

    /// Headers for HTTP, metadata for gRPC.
    pub fn headers(&self) -> &PropertyList {
        match self {
            Self::Http { headers, .. } | Self::Kafka { headers, .. } => headers,
            Self::Grpc { metadata, .. } => metadata,
        }
    }

    pub fn headers_mut(&mut self) -> &mut PropertyList {
        match self {
            Self::Http { headers, .. } | Self::Kafka { headers, .. } => headers,
            Self::Grpc { metadata, .. } => metadata,
        }
    }

    /// The HTTP method or the gRPC method path.
    pub fn method(&self) -> &str {
        match self {
            Self::Http { method, .. } => method,
            Self::Grpc { method_path, .. } => method_path,
            Self::Kafka { topic, .. } => topic,
        }
    }

    pub fn is_frozen(&self) -> bool {
        self.url().is_frozen()
    }

    fn assert_mutable(&self) -> Result<(), PremanError> {
        if self.is_frozen() {
            Err(frozen_error())
        } else {
            Ok(())
        }
    }

    pub fn set_method(&mut self, value: &str) -> Result<(), PremanError> {
        self.assert_mutable()?;
        match self {
            Self::Http { method, .. } => *method = value.to_string(),
            Self::Grpc { method_path, .. } => *method_path = value.to_string(),
            Self::Kafka { topic, .. } => *topic = value.to_string(),
        }
        Ok(())
    }

    /// `pm.request.url = "..."`. A url is resolved after the scripts, so it may still hold
    /// `{{variables}}`.
    pub fn set_url(&mut self, raw: &str) -> Result<(), PremanError> {
        self.assert_mutable()?;
        *self.url_mut() = Url::parse_template(raw, Vec::new())?;
        Ok(())
    }

    /// Assigning `protocol`, `headers`, `metadata` or a foreign `body` is refused.
    pub fn refuse_assignment(&self, field: &str) -> PremanError {
        if let Err(frozen) = self.assert_mutable() {
            return frozen;
        }
        PremanError::new(match field {
            "protocol" => "pm.request.protocol is read-only",
            "body" => "pm.request.body must be a LiveBody",
            "metadata" => "pm.request.metadata must be edited through its PropertyList methods",
            _ => "pm.request.headers must be edited through its PropertyList methods",
        })
    }

    /// `freezeRequest`: after the request is sent, every edit is refused.
    pub fn freeze(&mut self) {
        self.url_mut().freeze();
        self.body_mut().freeze();
        self.headers_mut().freeze();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str, value: &str) -> NewProperty {
        NewProperty {
            key: Some(key.into()),
            value: value.into(),
            disabled: false,
            part: None,
        }
    }

    fn headers() -> PropertyList {
        PropertyList::headers(vec![Property::new("X-Tag", "one")])
    }

    #[test]
    fn given_duplicates_when_add_then_both_kept() {
        let mut list = headers();
        list.add(entry("X-Tag", "two")).unwrap();
        assert_eq!(list.count(), 2);
        assert_eq!(list.get("x-tag"), Some("one"));
    }

    #[test]
    fn given_existing_key_when_upsert_then_replaced_in_place() {
        let mut list =
            PropertyList::headers(vec![Property::new("a", "1"), Property::new("X-Tag", "one")]);
        list.upsert(entry("x-tag", "two")).unwrap();
        assert_eq!(list.idx(1).unwrap(), &Property::new("x-tag", "two"));
        assert_eq!(list.count(), 2);
    }

    #[test]
    fn given_new_key_when_upsert_then_appended() {
        let mut list = headers();
        list.upsert(entry("Other", "v")).unwrap();
        assert_eq!(list.count(), 2);
        assert_eq!(list.idx(1).unwrap().key, "Other");
    }

    #[test]
    fn given_no_key_when_add_then_actionable_error() {
        let mut list = headers();
        let error = list
            .add(NewProperty {
                key: None,
                ..Default::default()
            })
            .unwrap_err();
        assert_eq!(error.message, "add() needs a key");
        assert_eq!(error.details, ["Could not add to request headers."]);
        let empty = list.add(entry("", "x")).unwrap_err();
        assert_eq!(empty.message, "add() needs a key");
    }

    #[test]
    fn given_duplicates_when_remove_then_all_matches_go() {
        let mut list = PropertyList::headers(vec![
            Property::new("a", "1"),
            Property::new("A", "2"),
            Property::new("b", "3"),
        ]);
        list.remove("a").unwrap();
        assert_eq!(list.all(), [Property::new("b", "3")]);
    }

    #[test]
    fn given_case_sensitive_list_when_get_other_case_then_not_found() {
        let list = PropertyList::query(vec![Property::new("ID", "1")]);
        assert_eq!(list.get("id"), None);
        assert!(!list.has("id"));
        assert!(headers().has("X-TAG"));
    }

    #[test]
    fn given_disabled_entry_when_enabled_then_omitted() {
        let mut list = headers();
        list.add(NewProperty {
            key: Some("off".into()),
            value: "x".into(),
            disabled: true,
            part: None,
        })
        .unwrap();
        assert_eq!(list.enabled().count(), 1);
    }

    #[test]
    fn given_frozen_list_when_edited_then_refused() {
        let mut list = headers();
        list.freeze();
        for error in [
            list.clone().add(entry("a", "b")).unwrap_err(),
            list.clone().upsert(entry("a", "b")).unwrap_err(),
            list.remove("X-Tag").unwrap_err(),
        ] {
            assert_eq!(error.message, FROZEN_REQUEST_MESSAGE);
            assert_eq!(error.exit_code.code(), 1);
        }
    }

    #[test]
    fn given_repeated_keys_when_to_object_then_last_write_wins() {
        let list = PropertyList::headers(vec![
            Property::new("X-Tag", "first"),
            Property::new("x-tag", "second"),
        ]);
        assert_eq!(
            list.to_object(),
            IndexMap::from([("x-tag".to_string(), "second".to_string())])
        );
        let query = PropertyList::query(vec![
            Property::new("ID", "upper"),
            Property::new("id", "lower"),
        ]);
        assert_eq!(query.to_object().len(), 2);
    }

    #[test]
    fn given_full_url_when_parsed_then_parts() {
        let url = Url::parse(
            "https://api.example.com:8443/v1/orders?a=1#result",
            Vec::new(),
        )
        .unwrap();
        assert_eq!(url.protocol(), "https");
        assert_eq!(url.host(), ["api", "example", "com"]);
        assert_eq!(url.port(), Some("8443"));
        assert_eq!(url.path(), ["v1", "orders"]);
        assert_eq!(url.query().all(), [Property::new("a", "1")]);
        assert_eq!(url.hash(), Some("result"));
    }

    #[test]
    fn given_urls_when_round_tripped_then_unchanged() {
        for (raw, expected) in [
            ("api.example.com/x", "http://api.example.com/x"),
            ("http://[::1]:8080/x", "http://[::1]:8080/x"),
            ("http://host/a%2Fb", "http://host/a%2Fb"),
            ("grpcs://host:443", "grpcs://host:443"),
            (
                "http://{{host}}/v1/{{path}}?id={{id}}",
                "http://{{host}}/v1/{{path}}?id={{id}}",
            ),
            ("http://host/path?flag&q=a+b", "http://host/path?flag&q=a+b"),
            ("http://host/a:b+a;b=c", "http://host/a:b+a;b=c"),
        ] {
            assert_eq!(
                Url::parse(raw, Vec::new()).unwrap().to_string(),
                expected,
                "{raw}"
            );
        }
        assert_eq!(
            Url::parse("http://[::1]:8080/x", Vec::new())
                .unwrap()
                .host(),
            ["::1"]
        );
    }

    #[test]
    fn given_edited_path_when_serialised_then_segments_encoded() {
        let mut url = Url::parse("http://host/x", Vec::new()).unwrap();
        url.set_path(vec!["a/b".into(), "what?".into(), "hash#".into()])
            .unwrap();
        assert_eq!(url.to_string(), "http://host/a%2Fb/what%3F/hash%23");
    }

    #[test]
    fn given_query_added_when_serialised_then_appended() {
        let mut url = Url::parse("http://host/pay", Vec::new()).unwrap();
        url.query_mut().add(entry("ts", "123")).unwrap();
        assert_eq!(url.to_string(), "http://host/pay?ts=123");
    }

    #[test]
    fn given_template_without_scheme_when_serialised_then_none_is_added() {
        let mut url = Url::parse_template("{{base}}/pay?a={{a}}", Vec::new()).unwrap();
        assert_eq!(url.to_string(), "{{base}}/pay?a={{a}}");
        url.set_protocol("https").unwrap();
        assert_eq!(url.to_string(), "https://{{base}}/pay?a={{a}}");
    }

    #[test]
    fn given_template_with_params_when_serialised_then_they_follow_the_raw_query() {
        let params = vec![
            Property::new("b", "{{b}}"),
            Property {
                disabled: true,
                ..Property::new("off", "x")
            },
        ];
        let url = Url::parse_template("http://host/pay?a=x+y", params.clone()).unwrap();
        assert_eq!(url.to_string(), "http://host/pay?a=x+y&b={{b}}");
        let bare = Url::parse_template("http://host/pay", params).unwrap();
        assert_eq!(bare.to_string(), "http://host/pay?b={{b}}");
    }

    #[test]
    fn given_bad_urls_when_parsed_then_errors() {
        assert_eq!(
            Url::parse("http://", Vec::new()).unwrap_err().message,
            "request url \"http://\" has no host"
        );
        assert_eq!(
            Url::parse("http://[::1/x", Vec::new()).unwrap_err().message,
            "request url \"http://[::1/x\" is not a valid url"
        );
    }

    #[test]
    fn given_bodies_when_to_wire_then_bytes_and_type() {
        let json = LiveBody::new(Some("json"), "{\"a\":1}", Vec::new());
        assert_eq!(json.to_wire().as_deref(), Some("{\"a\":1}"));
        assert_eq!(json.content_type(), Some("application/json"));
        let empty = LiveBody::new(Some("json"), "", Vec::new());
        assert_eq!((empty.to_wire(), empty.content_type()), (None, None));
        let mut form = LiveBody::new(Some("urlencoded"), "", vec![Property::new("sig", "x")]);
        form.urlencoded_mut().upsert(entry("sig", "a+b")).unwrap();
        assert_eq!(form.to_wire().as_deref(), Some("sig=a%2Bb"));
        assert_eq!(
            form.content_type(),
            Some("application/x-www-form-urlencoded")
        );
        assert!(form.changed());
    }

    #[test]
    fn given_frozen_request_when_edited_then_refused() {
        let url = Url::parse("http://host/pay", Vec::new()).unwrap();
        let mut request =
            LiveRequest::http(url, "POST", Vec::new(), LiveBody::new(None, "", Vec::new()));
        assert_eq!(
            request.refuse_assignment("protocol").message,
            "pm.request.protocol is read-only"
        );
        request.freeze();
        assert_eq!(
            request.refuse_assignment("protocol").message,
            FROZEN_REQUEST_MESSAGE
        );
        assert_eq!(
            request.set_method("GET").unwrap_err().message,
            FROZEN_REQUEST_MESSAGE
        );
        assert_eq!(
            request.url_mut().set_hash(Some("x")).unwrap_err().message,
            FROZEN_REQUEST_MESSAGE
        );
        assert_eq!(
            request.url().refuse_query_assignment().message,
            FROZEN_REQUEST_MESSAGE
        );
    }
}
