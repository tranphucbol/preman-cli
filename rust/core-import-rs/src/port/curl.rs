//! `import/curl.ts`: a split `curl` command line to the fields of an HTTP request.

use core_errors_rs::PremanError;
use core_workspace_rs::port::paths::sanitise_segment;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use super::plan::{
    DroppedFlag, Flag, KeyValueEntry, drop_flag, require_value, strip_command, usage,
};
use super::text::js_trim;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormDataEntry {
    pub key: String,
    /// `text` or `file`.
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub src: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    /// A `-F name` with no `=`: the original builds that entry without a `contentType` key at
    /// all, where every other entry has one, if only `undefined`. Only the bridge's shape sees it.
    #[serde(skip)]
    pub bare: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ParsedBody {
    Raw { content: String },
    Urlencoded { urlencoded: Vec<KeyValueEntry> },
    Formdata { formdata: Vec<FormDataEntry> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedAuth {
    /// `basic` or `bearer`.
    #[serde(rename = "type")]
    pub kind: String,
    pub credentials: IndexMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedCurl {
    pub method: String,
    pub url: String,
    pub headers: Vec<KeyValueEntry>,
    pub query_params: Vec<KeyValueEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<ParsedBody>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth: Option<ParsedAuth>,
    pub dropped: Vec<DroppedFlag>,
    pub warnings: Vec<String>,
}

const DASH: &str = "-";
const LONG_PREFIX: &str = "--";
const END_OF_FLAGS: &str = "--";
const CURL_COMMANDS: [&str; 2] = ["curl", "curl.exe"];
const PAIR_TYPE_SUFFIX: &str = ";type=";
const GET: &str = "GET";
const POST: &str = "POST";
const HEAD: &str = "HEAD";
const CONTENT_TYPE_HEADER: &str = "content-type";
const JSON_CONTENT_TYPE: &str = "application/json";
const USER_AGENT_HEADER: &str = "user-agent";
const REFERER_HEADER: &str = "referer";
const COOKIE_HEADER: &str = "cookie";
const DEFAULT_SCHEME: &str = "https://";
const FALLBACK_NAME: &str = "Imported request";

fn short_flag_with_value(letter: char) -> Option<&'static str> {
    Some(match letter {
        'X' => "request",
        'H' => "header",
        'd' => "data",
        'F' => "form",
        'u' => "user",
        'A' => "user-agent",
        'e' => "referer",
        'b' => "cookie",
        'c' => "cookie-jar",
        'o' => "output",
        'x' => "proxy",
        'E' => "cert",
        'm' => "max-time",
        'T' => "upload-file",
        'w' => "write-out",
        'D' => "dump-header",
        'U' => "proxy-user",
        'r' => "range",
        'z' => "time-cond",
        _ => return None,
    })
}

fn short_flag(letter: char) -> Option<&'static str> {
    Some(match letter {
        'G' => "get",
        'L' => "location",
        'k' => "insecure",
        's' => "silent",
        'S' => "show-error",
        'v' => "verbose",
        'i' => "include",
        'I' => "head",
        'O' => "remote-name",
        'f' => "fail",
        'j' => "junk-session-cookies",
        'N' => "no-buffer",
        'g' => "globoff",
        'q' => "disable",
        '#' => "progress-bar",
        '4' => "ipv4",
        '6' => "ipv6",
        _ => return None,
    })
}

const LONG_FLAGS_WITH_VALUE: &[&str] = &[
    "request",
    "header",
    "data",
    "data-raw",
    "data-binary",
    "data-ascii",
    "data-urlencode",
    "form",
    "form-string",
    "json",
    "user",
    "user-agent",
    "referer",
    "cookie",
    "cookie-jar",
    "output",
    "proxy",
    "proxy-user",
    "noproxy",
    "interface",
    "resolve",
    "connect-to",
    "unix-socket",
    "cacert",
    "capath",
    "cert",
    "cert-type",
    "key",
    "key-type",
    "pass",
    "ciphers",
    "max-time",
    "connect-timeout",
    "max-redirs",
    "retry",
    "retry-delay",
    "retry-max-time",
    "limit-rate",
    "range",
    "upload-file",
    "write-out",
    "dump-header",
    "time-cond",
    "url",
    "oauth2-bearer",
    "aws-sigv4",
    "local-port",
];

/// Whether a body flag's leading `@` means "read a file".
fn raw_body_flag(name: &str) -> Option<bool> {
    match name {
        "data" | "data-binary" | "data-ascii" => Some(true),
        "data-raw" => Some(false),
        _ => None,
    }
}

const TLS_REASON: &str = "preman layers TLS through --ssl-*, --insecure and .postman/preman.yaml";
const RUN_OPTION_REASON: &str = "a preman run option, not a request field";
const OUTPUT_REASON: &str = "output only";
const ENCODING_REASON: &str = "preman already negotiates response encoding";
const NO_REPRESENTATION_REASON: &str = "a request file has no field for it";
const BODY_FILE_REASON: &str = "reads the body from a file; paste the body text instead";
const COOKIE_FILE_REASON: &str = "reads cookies from a file; paste the Cookie header instead";
const HEADER_REMOVAL_REASON: &str = "removes a header curl adds; preman adds none";

fn drop_reason(name: &str) -> Option<&'static str> {
    Some(match name {
        "insecure" | "cacert" | "capath" | "cert" | "cert-type" | "key" | "key-type" | "pass"
        | "ciphers" | "tlsv1" | "tlsv1.0" | "tlsv1.1" | "tlsv1.2" | "tlsv1.3" => TLS_REASON,
        "location" | "location-trusted" | "max-redirs" | "max-time" | "connect-timeout"
        | "retry" | "retry-delay" | "retry-max-time" | "limit-rate" => RUN_OPTION_REASON,
        "output" | "remote-name" | "silent" | "show-error" | "verbose" | "include" | "fail"
        | "fail-with-body" | "progress-bar" | "no-progress-meter" | "write-out" | "dump-header"
        | "trace" | "trace-ascii" => OUTPUT_REASON,
        "compressed" => ENCODING_REASON,
        "proxy"
        | "proxy-user"
        | "noproxy"
        | "interface"
        | "resolve"
        | "connect-to"
        | "unix-socket"
        | "cookie-jar"
        | "upload-file"
        | "range"
        | "time-cond"
        | "aws-sigv4"
        | "local-port"
        | "globoff"
        | "disable"
        | "no-buffer"
        | "junk-session-cookies"
        | "ipv4"
        | "ipv6"
        | "http1.0"
        | "http1.1"
        | "http2"
        | "http2-prior-knowledge"
        | "http3" => NO_REPRESENTATION_REASON,
        _ => return None,
    })
}

/// `SCHEME_PATTERN`: `^[a-zA-Z][a-zA-Z0-9+.-]*://`; the byte length of the match.
fn scheme_len(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    if !bytes.first()?.is_ascii_alphabetic() {
        return None;
    }
    let mut at = 1;
    while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || b"+.-".contains(&bytes[at])) {
        at += 1;
    }
    text[at..].starts_with("://").then_some(at + 3)
}

/// `nameForUrl`: the request name a URL proposes.
pub fn name_for_url(url: &str) -> String {
    let without_scheme = &url[scheme_len(url).unwrap_or(0)..];
    let authority = without_scheme.split(['?', '#']).next().unwrap_or_default();
    let segments: Vec<&str> = authority.split('/').filter(|s| !s.is_empty()).collect();
    let host = segments.first().copied();
    let last = if segments.len() > 1 {
        segments.last().copied()
    } else {
        host
    };
    for candidate in [last, host].into_iter().flatten() {
        if let Ok(name) = sanitise_segment(candidate) {
            return name;
        }
    }
    FALLBACK_NAME.to_string()
}

/// `looksLikeUrl`.
pub fn looks_like_url(word: &str) -> bool {
    if scheme_len(word).is_some() {
        return true;
    }
    let authority = word.split('/').next().unwrap_or_default();
    authority.contains('.') || authority.contains(':')
}

fn tokenise(words: &[String]) -> (Vec<Flag>, Vec<String>) {
    let mut flags = Vec::new();
    let mut positionals = Vec::new();
    let mut at = 0;
    let mut flags_ended = false;

    while at < words.len() {
        let word = &words[at];
        at += 1;

        if flags_ended || !word.starts_with(DASH) || word == DASH {
            positionals.push(word.clone());
            continue;
        }
        if word == END_OF_FLAGS {
            flags_ended = true;
            continue;
        }

        if let Some(rest) = word.strip_prefix(LONG_PREFIX) {
            let (name, inline) = match rest.find('=') {
                Some(equals) => (&rest[..equals], Some(rest[equals + 1..].to_string())),
                None => (rest, None),
            };
            let takes_value = inline.is_none() && LONG_FLAGS_WITH_VALUE.contains(&name);
            let value = if takes_value {
                at += 1;
                words.get(at - 1).cloned()
            } else {
                inline
            };
            flags.push(Flag {
                name: name.to_string(),
                spelling: format!("{LONG_PREFIX}{name}"),
                value,
            });
            continue;
        }

        // A short cluster: `-sSL`, and `-XPOST` where the rest of the cluster is the value.
        // The original walks UTF-16 units; a letter outside the BMP is two flags there.
        let cluster: Vec<u16> = word[1..].encode_utf16().collect();
        for index in 0..cluster.len() {
            let unit = cluster[index];
            let letter = char::from_u32(u32::from(unit));
            let spelling = format!("{DASH}{}", String::from_utf16_lossy(&[unit]));
            if let Some(with_value) = letter.and_then(short_flag_with_value) {
                let attached = String::from_utf16_lossy(&cluster[index + 1..]);
                let value = if attached.is_empty() {
                    at += 1;
                    words.get(at - 1).cloned()
                } else {
                    Some(attached)
                };
                flags.push(Flag {
                    name: with_value.to_string(),
                    spelling,
                    value,
                });
                break;
            }
            let name = match letter.and_then(short_flag) {
                Some(name) => name.to_string(),
                None => String::from_utf16_lossy(&[unit]),
            };
            flags.push(Flag {
                name,
                spelling,
                value: None,
            });
        }
    }

    (flags, positionals)
}

fn split_pairs(text: &str) -> Vec<KeyValueEntry> {
    text.split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| match pair.find('=') {
            None => KeyValueEntry::new(pair, ""),
            Some(equals) => KeyValueEntry::new(&pair[..equals], &pair[equals + 1..]),
        })
        .collect()
}

fn form_entry(raw: &str) -> FormDataEntry {
    let Some(equals) = raw.find('=') else {
        return FormDataEntry {
            key: raw.to_string(),
            kind: "text".into(),
            value: Some(String::new()),
            src: None,
            content_type: None,
            bare: true,
        };
    };
    let key = raw[..equals].to_string();
    let mut value = &raw[equals + 1..];
    let mut content_type = None;
    if let Some(type_at) = value.find(PAIR_TYPE_SUFFIX) {
        content_type = Some(value[type_at + PAIR_TYPE_SUFFIX.len()..].to_string());
        value = &value[..type_at];
    }
    if let Some(src) = value.strip_prefix('@').or_else(|| value.strip_prefix('<')) {
        return FormDataEntry {
            key,
            kind: "file".into(),
            value: None,
            src: Some(src.to_string()),
            content_type,
            bare: false,
        };
    }
    FormDataEntry {
        key,
        kind: "text".into(),
        value: Some(value.to_string()),
        src: None,
        content_type,
        bare: false,
    }
}

#[derive(Default)]
struct CurlState {
    method: Option<String>,
    head: bool,
    get: bool,
    headers: Vec<KeyValueEntry>,
    raw: Vec<String>,
    urlencoded: Vec<KeyValueEntry>,
    formdata: Vec<FormDataEntry>,
    auth: Option<ParsedAuth>,
    urls: Vec<String>,
    dropped: Vec<DroppedFlag>,
    warnings: Vec<String>,
}

fn apply_header(state: &mut CurlState, flag: &Flag) -> Result<(), PremanError> {
    let value = require_value(flag)?;
    let raw = js_trim(&value);
    let Some(colon) = raw.find(':') else {
        let named = raw.strip_suffix(';').unwrap_or(raw);
        let spelling = format!("{} {named}", flag.spelling);
        drop_flag(&mut state.dropped, &spelling, HEADER_REMOVAL_REASON);
        return Ok(());
    };
    let key = js_trim(&raw[..colon]);
    let value = js_trim(&raw[colon + 1..]);
    if value.is_empty() {
        let spelling = format!("{} {key}:", flag.spelling);
        drop_flag(&mut state.dropped, &spelling, HEADER_REMOVAL_REASON);
        return Ok(());
    }
    state.headers.push(KeyValueEntry::new(key, value));
    Ok(())
}

fn credentials(pairs: &[(&str, String)]) -> IndexMap<String, String> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect()
}

fn apply_flag(state: &mut CurlState, flag: &Flag) -> Result<(), PremanError> {
    match flag.name.as_str() {
        "request" => {
            state.method = Some(require_value(flag)?.to_uppercase());
            return Ok(());
        }
        "head" => {
            state.head = true;
            return Ok(());
        }
        "get" => {
            state.get = true;
            return Ok(());
        }
        "url" => {
            state.urls.push(require_value(flag)?);
            return Ok(());
        }
        "header" => return apply_header(state, flag),
        "user-agent" => {
            let value = require_value(flag)?;
            state
                .headers
                .push(KeyValueEntry::new(USER_AGENT_HEADER, value));
            return Ok(());
        }
        "referer" => {
            let value = require_value(flag)?;
            state
                .headers
                .push(KeyValueEntry::new(REFERER_HEADER, value));
            return Ok(());
        }
        "cookie" => {
            let value = require_value(flag)?;
            if !value.contains('=') {
                drop_flag(&mut state.dropped, &flag.spelling, COOKIE_FILE_REASON);
                return Ok(());
            }
            state.headers.push(KeyValueEntry::new(COOKIE_HEADER, value));
            return Ok(());
        }
        "json" => {
            state.raw.push(require_value(flag)?);
            if !state
                .headers
                .iter()
                .any(|header| header.key.to_lowercase() == CONTENT_TYPE_HEADER)
            {
                state
                    .headers
                    .push(KeyValueEntry::new(CONTENT_TYPE_HEADER, JSON_CONTENT_TYPE));
            }
            return Ok(());
        }
        "data-urlencode" => {
            let value = require_value(flag)?;
            let equals = value.find('=');
            let at = value.find('@');
            if let Some(at) = at
                && equals.is_none_or(|equals| at < equals)
            {
                drop_flag(&mut state.dropped, &flag.spelling, BODY_FILE_REASON);
                return Ok(());
            }
            state.urlencoded.push(match equals {
                None => KeyValueEntry::new("", value),
                Some(equals) => KeyValueEntry::new(&value[..equals], &value[equals + 1..]),
            });
            return Ok(());
        }
        "form" | "form-string" => {
            let value = require_value(flag)?;
            state.formdata.push(form_entry(&value));
            return Ok(());
        }
        "user" => {
            let value = require_value(flag)?;
            let (username, password) = match value.find(':') {
                None => (value.clone(), String::new()),
                Some(colon) => (value[..colon].to_string(), value[colon + 1..].to_string()),
            };
            state.auth = Some(ParsedAuth {
                kind: "basic".into(),
                credentials: credentials(&[("username", username), ("password", password)]),
            });
            return Ok(());
        }
        "oauth2-bearer" => {
            let token = require_value(flag)?;
            state.auth = Some(ParsedAuth {
                kind: "bearer".into(),
                credentials: credentials(&[("token", token)]),
            });
            return Ok(());
        }
        _ => {}
    }

    if let Some(reads_file) = raw_body_flag(&flag.name) {
        let value = require_value(flag)?;
        if reads_file && value.starts_with('@') {
            drop_flag(&mut state.dropped, &flag.spelling, BODY_FILE_REASON);
            return Ok(());
        }
        state.raw.push(value);
        return Ok(());
    }

    if let Some(reason) = drop_reason(&flag.name) {
        drop_flag(&mut state.dropped, &flag.spelling, reason);
        return Ok(());
    }
    state.warnings.push(format!(
        "{} is not a flag preman knows; the request was imported without it",
        flag.spelling
    ));
    Ok(())
}

fn pairs_of(state: &CurlState) -> Vec<KeyValueEntry> {
    state
        .raw
        .iter()
        .flat_map(|raw| split_pairs(raw))
        .chain(state.urlencoded.iter().cloned())
        .collect()
}

fn body_for(state: &CurlState) -> Option<ParsedBody> {
    if !state.formdata.is_empty() {
        return Some(ParsedBody::Formdata {
            formdata: state.formdata.clone(),
        });
    }
    if state.get {
        return None;
    }
    if !state.urlencoded.is_empty() {
        return Some(ParsedBody::Urlencoded {
            urlencoded: pairs_of(state),
        });
    }
    if state.raw.is_empty() {
        return None;
    }
    Some(ParsedBody::Raw {
        content: state.raw.join("&"),
    })
}

fn url_for(
    state: &CurlState,
    positionals: &[String],
    warnings: &mut Vec<String>,
) -> Result<String, PremanError> {
    let candidates: Vec<&String> = state
        .urls
        .iter()
        .chain(positionals.iter().filter(|word| looks_like_url(word)))
        .collect();
    for word in positionals {
        if looks_like_url(word) {
            continue;
        }
        warnings.push(format!("\"{word}\" is not a flag or a URL and was ignored"));
    }
    match candidates.as_slice() {
        [] => Err(usage(
            "the command names no URL".into(),
            vec!["a request needs somewhere to go".into()],
        )),
        [url] => Ok(if scheme_len(url).is_some() {
            (*url).clone()
        } else {
            format!("{DEFAULT_SCHEME}{url}")
        }),
        _ => {
            let mut details: Vec<String> = candidates.iter().map(|c| format!("  {c}")).collect();
            details.push("one request file addresses one URL; import them one at a time".into());
            Err(usage("the command names more than one URL".into(), details))
        }
    }
}

/// `parseCurl`.
pub fn parse_curl(words: &[String]) -> Result<ParsedCurl, PremanError> {
    let (flags, positionals) = tokenise(strip_command(words, &CURL_COMMANDS));
    let mut state = CurlState::default();
    for flag in &flags {
        apply_flag(&mut state, flag)?;
    }

    let body = body_for(&state);
    let mut warnings = std::mem::take(&mut state.warnings);
    let url = url_for(&state, &positionals, &mut warnings)?;
    let method = match (&state.method, state.head, &body) {
        (Some(method), _, _) => method.clone(),
        (None, true, _) => HEAD.into(),
        (None, false, None) => GET.into(),
        (None, false, Some(_)) => POST.into(),
    };
    let query_params = if state.get {
        pairs_of(&state)
    } else {
        Vec::new()
    };
    Ok(ParsedCurl {
        method,
        url,
        headers: state.headers,
        query_params,
        body,
        auth: state.auth,
        dropped: state.dropped,
        warnings,
    })
}
