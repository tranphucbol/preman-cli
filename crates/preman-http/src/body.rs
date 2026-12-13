//! `http/body.ts`: every authored body mode as wire bytes.

use preman_errors::PremanError;
use preman_scripts::live::{FormPart, FormSource, Property};
use preman_vars::interpolate::{DynamicSource, interpolate_strict};
use preman_vars::store::VariableStore;
use preman_workspace::files::FileReader;
use serde_json::Value;

use super::headers::{KeyValue, js_trim, normalize_properties};
use super::json::stringify;
use crate::js;

pub const URLENCODED_MODE: &str = "urlencoded";
pub const FORM_DATA_MODE: &str = "formdata";
pub const FILE_MODE: &str = "file";
pub const GRAPHQL_MODE: &str = "graphql";
pub const RAW_MODE: &str = "raw";

/// `BODY_CONTENT_TYPES`.
pub fn body_content_type(mode: &str) -> Option<&'static str> {
    Some(match mode {
        "json" | "graphql" => "application/json",
        "text" => "text/plain",
        "xml" => "application/xml",
        "html" => "text/html",
        "javascript" => "application/javascript",
        "urlencoded" => URLENCODED_CONTENT_TYPE,
        _ => return None,
    })
}

const URLENCODED_CONTENT_TYPE: &str = "application/x-www-form-urlencoded";
const MULTIPART_PREFIX: &str = "multipart/form-data; boundary=";
const BOUNDARY_LEAD: &str = "--------------------------";
const BOUNDARY_BYTES: usize = 12;
const CRLF: &str = "\r\n";
const DEFAULT_FILE_TYPE: &str = "application/octet-stream";
const GRAPHQL_CONTENT_TYPE: &str = "application/json";

/// `RequestBody`: the authored body before variables.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RequestBody {
    /// `body.type`, trimmed and lower-cased; empty when the request declares none.
    pub mode: String,
    /// The authored text payload; empty when the body is a form.
    pub raw: String,
    /// Form fields, in order; only for a urlencoded body.
    pub urlencoded: Option<Vec<KeyValue>>,
}

/// The bytes of a body: text goes out as UTF-8, a file or a multipart form as read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyBytes {
    Text(String),
    Binary(Vec<u8>),
}

impl BodyBytes {
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            BodyBytes::Text(text) => text.as_bytes(),
            BodyBytes::Binary(bytes) => bytes,
        }
    }
}

/// `WireBody`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WireBody {
    /// `None` means no body at all.
    pub content: Option<BodyBytes>,
    /// Set only if the request does not already carry a Content-Type.
    pub content_type: Option<String>,
}

/// `BuildBodyOptions`.
pub struct BuildBodyOptions<'a> {
    /// The request's `body` as the JS value the schema produced.
    pub body: Option<&'a Value>,
    pub store: &'a VariableStore,
    /// `None` stands for `NO_FILES`: a file-backed body is then an error.
    pub files: Option<&'a FileReader>,
    pub dynamic: &'a mut dyn DynamicSource,
    /// Pins the multipart boundary in tests.
    pub boundary: Option<String>,
    /// Request name or URL included in errors.
    pub request_label: Option<String>,
}

fn field<'a>(value: Option<&'a Value>, name: &str) -> Option<&'a Value> {
    value
        .and_then(Value::as_object)
        .and_then(|o| o.get(name))
        .filter(|v| !js::is_undefined(v))
}

fn text_field(value: Option<&Value>, name: &str) -> Option<String> {
    field(value, name)
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn strict(
    text: &str,
    store: &VariableStore,
    label: &str,
    dynamic: &mut dyn DynamicSource,
) -> Result<String, PremanError> {
    interpolate_strict(text, store, label, &mut Vec::new(), dynamic)
}

/// `basename` of a POSIX path.
fn basename(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    trimmed.rsplit('/').next().unwrap_or(trimmed)
}

/// `extname(path).toLowerCase()` mapped through `FILE_TYPES`.
fn file_type(path: &str) -> &'static str {
    let name = basename(path);
    let ext = match name.rfind('.') {
        Some(dot) if dot > 0 => name[dot..].to_lowercase(),
        _ => String::new(),
    };
    match ext.as_str() {
        ".json" => "application/json",
        ".pdf" => "application/pdf",
        ".png" => "image/png",
        ".jpg" | ".jpeg" => "image/jpeg",
        ".gif" => "image/gif",
        ".txt" => "text/plain",
        ".csv" => "text/csv",
        ".xml" => "application/xml",
        ".zip" => "application/zip",
        _ => DEFAULT_FILE_TYPE,
    }
}

fn escape_disposition(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn part_header_value(value: &str, label: &str) -> Result<String, PremanError> {
    if value.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}') {
        return Err(PremanError::new(format!(
            "{label} contains a control character that cannot be used in multipart headers"
        )));
    }
    Ok(value.to_string())
}

const NO_FILES_MESSAGE: &str = "file-backed request bodies require a configured working directory";

/// `NO_FILES` in `request.ts`: a reader that refuses every file.
fn files(reader: Option<&FileReader>) -> Result<&FileReader, PremanError> {
    reader.ok_or_else(|| PremanError::new(NO_FILES_MESSAGE))
}

/// A fresh `--------------------------<24 hex>` boundary.
pub fn random_boundary() -> String {
    let mut bytes = [0u8; BOUNDARY_BYTES];
    // An OS without randomness leaves zeros: still a valid, merely guessable boundary.
    let _ = getrandom::fill(&mut bytes);
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("{BOUNDARY_LEAD}{hex}")
}

/// The `src` of a file part: one path, or a list of paths that each become a part (the v3
/// spec's multi-file field). Empty paths are dropped, so a list of blanks has no source.
pub fn file_sources(src: Option<&Value>) -> Vec<String> {
    let sources = match src {
        Some(Value::Array(paths)) => paths.iter().map(|p| scalar_text(Some(p))).collect(),
        other => vec![scalar_text(other)],
    };
    sources.into_iter().filter(|s| !s.is_empty()).collect()
}

/// The parts a formdata body sends. preman's own `body.formdata` wins, as `body.urlencoded`
/// does; otherwise the parts are the v3 `body.content` list, the key Postman reads.
pub fn form_parts(body: &Value) -> Option<&Value> {
    field(Some(body), FORM_DATA_MODE)
        .or_else(|| field(Some(body), CONTENT_KEY).filter(|content| content.is_array()))
}

/// A formdata body's parts as `pm.request.body.formdata` holds them, `{{variables}}` and all.
pub fn form_part_properties(body: Option<&Value>) -> Vec<Property> {
    let parts = body.and_then(form_parts).and_then(Value::as_array);
    parts
        .map(|parts| parts.iter().map(form_part_property).collect())
        .unwrap_or_default()
}

fn form_part_property(entry: &Value) -> Property {
    let src = match field(Some(entry), "src") {
        Some(Value::Array(paths)) => Some(FormSource::Many(
            paths.iter().map(|p| scalar_text(Some(p))).collect(),
        )),
        Some(path) => Some(FormSource::One(scalar_text(Some(path)))),
        None => None,
    };
    Property {
        key: text_field(Some(entry), "key").unwrap_or_default(),
        value: scalar_text(field(Some(entry), "value")),
        disabled: field(Some(entry), "disabled").and_then(Value::as_bool) == Some(true),
        part: Some(FormPart {
            kind: text_field(Some(entry), "type"),
            src,
            content_type: text_field(Some(entry), "contentType"),
        }),
    }
}

/// A formdata body whose parts are the ones a script left, for `build_body` to encode.
pub fn form_body_of(parts: &[Property]) -> Value {
    let parts = parts.iter().map(|part| {
        let mut entry = serde_json::Map::new();
        entry.insert("key".into(), Value::String(part.key.clone()));
        entry.insert("value".into(), Value::String(part.value.clone()));
        if part.disabled {
            entry.insert("disabled".into(), Value::Bool(true));
        }
        let form = part.part.clone().unwrap_or_default();
        if let Some(kind) = form.kind {
            entry.insert("type".into(), Value::String(kind));
        }
        match form.src {
            Some(FormSource::One(src)) => {
                entry.insert("src".into(), Value::String(src));
            }
            Some(FormSource::Many(srcs)) => {
                entry.insert(
                    "src".into(),
                    Value::Array(srcs.into_iter().map(Value::String).collect()),
                );
            }
            None => {}
        }
        if let Some(content_type) = form.content_type {
            entry.insert("contentType".into(), Value::String(content_type));
        }
        Value::Object(entry)
    });
    serde_json::json!({ "type": FORM_DATA_MODE, CONTENT_KEY: parts.collect::<Vec<_>>() })
}

/// Warned when a body declares parts under both keys.
pub const FORM_DATA_CONTENT_IGNORED: &str = "body.content ignored because body.formdata is present";

const CONTENT_KEY: &str = "content";
const FILE_PART: &str = "file";

fn multipart_body(
    options: &mut BuildBodyOptions<'_>,
    entries: Option<&Value>,
) -> Result<WireBody, PremanError> {
    let enabled: Vec<&Value> = entries
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter(|e| field(Some(e), "disabled").and_then(Value::as_bool) != Some(true))
                .collect()
        })
        .unwrap_or_default();
    if enabled.is_empty() {
        return Ok(WireBody::default());
    }

    let boundary = options.boundary.clone().unwrap_or_else(random_boundary);
    let mut out: Vec<u8> = Vec::new();
    for entry in enabled {
        let key = text_field(Some(entry), "key").unwrap_or_default();
        let name = escape_disposition(&part_header_value(&key, "formdata field name")?);
        if text_field(Some(entry), "type").as_deref() == Some(FILE_PART) {
            let sources = file_sources(field(Some(entry), "src"));
            if sources.is_empty() {
                return Err(PremanError::new(format!(
                    "formdata field \"{key}\" has no file source"
                )));
            }
            let label = format!("formdata field \"{key}\"");
            for src in sources {
                let src = strict(
                    &src,
                    options.store,
                    &format!("{label} source"),
                    options.dynamic,
                )?;
                files(options.files)?.resolve(&src, &label)?;
                let filename = escape_disposition(&part_header_value(
                    basename(&src),
                    &format!("{label} filename"),
                )?);
                let content_type = part_header_value(
                    &text_field(Some(entry), "contentType")
                        .unwrap_or_else(|| file_type(&src).to_string()),
                    &format!("{label} contentType"),
                )?;
                out.extend_from_slice(format!("--{boundary}{CRLF}").as_bytes());
                out.extend_from_slice(
                    format!(
                        "Content-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"{CRLF}Content-Type: {content_type}{CRLF}{CRLF}"
                    )
                    .as_bytes(),
                );
                out.extend_from_slice(&files(options.files)?.read(&src, &label)?);
                out.extend_from_slice(CRLF.as_bytes());
            }
        } else {
            out.extend_from_slice(format!("--{boundary}{CRLF}").as_bytes());
            let raw = scalar_text(field(Some(entry), "value"));
            let value = strict(
                &raw,
                options.store,
                &format!("formdata field \"{key}\""),
                options.dynamic,
            )?;
            out.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{name}\"{CRLF}{CRLF}{value}{CRLF}")
                    .as_bytes(),
            );
        }
    }
    out.extend_from_slice(format!("--{boundary}--{CRLF}").as_bytes());
    Ok(WireBody {
        content: Some(BodyBytes::Binary(out)),
        content_type: Some(format!("{MULTIPART_PREFIX}{boundary}")),
    })
}

/// `scalarText`: `String(value)`, empty for null and undefined.
fn scalar_text(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(v) => js::as_number(v).map_or_else(String::new, js::number_to_string),
    }
}

fn mode_of(body: &Value) -> String {
    text_field(Some(body), "type")
        .map(|t| js_trim(&t).to_lowercase())
        .unwrap_or_default()
}

/// The result of `buildBody`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BuiltBody {
    pub wire: WireBody,
    pub warnings: Vec<String>,
}

/// `buildBody`: every authored body mode as replayable wire bytes.
pub fn build_body(mut options: BuildBodyOptions<'_>) -> Result<BuiltBody, PremanError> {
    let Some(body) = options.body.filter(|b| !js::is_undefined(b)) else {
        return Ok(BuiltBody::default());
    };
    let mode = mode_of(body);
    let mut warnings = Vec::new();
    let built = |wire: WireBody, warnings: Vec<String>| Ok(BuiltBody { wire, warnings });

    if mode == FORM_DATA_MODE {
        if field(Some(body), FORM_DATA_MODE).is_some() && field(Some(body), CONTENT_KEY).is_some() {
            warnings.push(FORM_DATA_CONTENT_IGNORED.into());
        }
        let wire = multipart_body(&mut options, form_parts(body))?;
        return built(wire, warnings);
    }
    if mode == FILE_MODE {
        let src = text_field(field(Some(body), "file"), "src").unwrap_or_default();
        if src.is_empty() {
            return built(WireBody::default(), warnings);
        }
        let src = strict(&src, options.store, "file body source", options.dynamic)?;
        files(options.files)?.resolve(&src, "file body")?;
        let wire = WireBody {
            content: Some(BodyBytes::Binary(
                files(options.files)?.read(&src, "file body")?,
            )),
            content_type: Some(file_type(&src).to_string()),
        };
        return built(wire, warnings);
    }
    if mode == GRAPHQL_MODE {
        let Some(graphql) = field(Some(body), "graphql") else {
            return built(WireBody::default(), warnings);
        };
        let query_text = text_field(Some(graphql), "query").unwrap_or_default();
        let query = strict(&query_text, options.store, "GraphQL query", options.dynamic)?;
        let variables = match text_field(Some(graphql), "variables") {
            Some(source) => {
                let source = strict(&source, options.store, "GraphQL variables", options.dynamic)?;
                graphql_variables(&source, options.request_label.as_deref())?
            }
            None => None,
        };
        let mut payload = serde_json::Map::new();
        payload.insert("query".into(), Value::String(query));
        if let Some(variables) = variables {
            payload.insert("variables".into(), variables);
        }
        let wire = WireBody {
            content: Some(BodyBytes::Text(stringify(&Value::Object(payload)))),
            content_type: Some(GRAPHQL_CONTENT_TYPE.into()),
        };
        return built(wire, warnings);
    }
    if mode == URLENCODED_MODE
        && let Some(fields) = field(Some(body), "urlencoded")
    {
        if field(Some(body), "content").is_some() {
            warnings.push("body.content ignored because body.urlencoded is present".into());
        }
        let entries: Vec<KeyValue> = normalize_properties(Some(fields), "body.urlencoded")?
            .into_iter()
            .filter(|e| e.disabled != Some(true))
            .collect();
        let content = urlencoded_wire(&entries, options.store, options.dynamic)?;
        let content_type = content
            .as_ref()
            .map(|_| URLENCODED_CONTENT_TYPE.to_string());
        let wire = WireBody {
            content: content.map(BodyBytes::Text),
            content_type,
        };
        return built(wire, warnings);
    }

    let label = options
        .request_label
        .clone()
        .unwrap_or_else(|| "request".into());
    let parsed = read_request_body(Some(body), &label)?;
    let content = render_body(&parsed, options.store, options.dynamic)?;
    let content_type = match &content {
        Some(_) if !mode.is_empty() => body_content_type(&mode),
        _ => None,
    };
    if content.is_some() && !mode.is_empty() && mode != RAW_MODE && content_type.is_none() {
        warnings.push(format!(
            "unknown body type \"{mode}\"; content sent without a generated Content-Type"
        ));
    }
    built(
        WireBody {
            content: content.map(BodyBytes::Text),
            content_type: content_type.map(str::to_string),
        },
        warnings,
    )
}

/// The GraphQL `variables` text as JSON. Comments are not data (decision 047), and a source that
/// masks to nothing but comments sends no `variables` key.
fn graphql_variables(source: &str, label: Option<&str>) -> Result<Option<Value>, PremanError> {
    parse_graphql_variables(source).map_err(|cause| {
        let label = label.map_or_else(|| "request".to_string(), |l| format!("request {l}"));
        let message = cause.to_string();
        let mut details = vec![message];
        if let Some(line) = source.split('\n').nth(cause.line().saturating_sub(1)) {
            details.push(format!("  line {}: {}", cause.line(), js_trim(line)));
        }
        PremanError::new(format!("GraphQL variables in {label} are not valid JSON"))
            .with_details(details)
    })
}

/// The JSON judgement of the GraphQL `variables` text, which lint shares with the runner. `None`
/// is a source of nothing but comments.
pub fn parse_graphql_variables(source: &str) -> Result<Option<Value>, serde_json::Error> {
    // INFALLIBLE: mask_comments returns Err only for arguments the bridge could not read.
    let masked = preman_json::mask_comments(source.to_string()).unwrap_or_default();
    let all_comments = !js_trim(source).is_empty() && js_trim(&masked).is_empty();
    if all_comments {
        return Ok(None);
    }
    serde_json::from_str::<Value>(&masked).map(Some)
}

/// `readRequestBody`: the body off a parsed request, without touching variables.
pub fn read_request_body(body: Option<&Value>, url: &str) -> Result<RequestBody, PremanError> {
    let Some(body) = body.filter(|b| !js::is_undefined(b)) else {
        return Ok(RequestBody::default());
    };
    let mode = mode_of(body);
    let content = field(Some(body), "content");
    if mode == URLENCODED_MODE
        && let Some(fields) = field(Some(body), "urlencoded")
    {
        let label = format!("body.urlencoded in {url}");
        return Ok(RequestBody {
            mode,
            raw: String::new(),
            urlencoded: Some(normalize_properties(Some(fields), &label)?),
        });
    }
    match content {
        None => Ok(RequestBody {
            mode,
            ..RequestBody::default()
        }),
        Some(Value::String(raw)) => Ok(RequestBody {
            mode,
            raw: raw.clone(),
            urlencoded: None,
        }),
        // The v3 formdata parts; build_body reads them, so the text and fields stay empty.
        Some(Value::Array(_)) if mode == FORM_DATA_MODE => Ok(RequestBody {
            mode,
            ..RequestBody::default()
        }),
        Some(_) if mode == FORM_DATA_MODE => Err(PremanError::new(format!(
            "body.content in {url} must be a list of parts when body.type is {FORM_DATA_MODE}"
        ))
        .with_details([
            "each part is { key, type: text, value } or { key, type: file, src }".to_string(),
        ])),
        // A structured payload under any other type would send bytes the author never wrote.
        Some(_) if mode != URLENCODED_MODE => {
            let named = if mode.is_empty() {
                "not set".to_string()
            } else {
                format!("\"{mode}\"")
            };
            Err(PremanError::new(format!(
                "body.content in {url} must be text unless body.type is {URLENCODED_MODE}"
            ))
            .with_details([
                format!("body.type is {named}"),
                "write the payload as a string, or set body.type: urlencoded".into(),
            ]))
        }
        Some(fields) => {
            let label = format!("body.content in {url}");
            Ok(RequestBody {
                mode,
                raw: String::new(),
                urlencoded: Some(normalize_properties(Some(fields), &label)?),
            })
        }
    }
}

/// `serializeUrlencoded`: browser form encoding, so `&`, `=` and spaces cannot forge fields.
pub fn serialize_urlencoded(entries: &[KeyValue]) -> String {
    preman_scripts::live::form_urlencode(entries.iter().map(|e| (&e.key, &e.value)))
}

fn urlencoded_wire(
    enabled: &[KeyValue],
    store: &VariableStore,
    dynamic: &mut dyn DynamicSource,
) -> Result<Option<String>, PremanError> {
    if enabled.is_empty() {
        return Ok(None);
    }
    // Interpolated per field, then encoded: a `{{sig}}` holding `a+b` reaches the server as
    // that value, not as two characters the form parser splits on.
    let mut resolved = Vec::with_capacity(enabled.len());
    for entry in enabled {
        let label = format!("body field \"{}\"", entry.key);
        resolved.push(KeyValue {
            key: entry.key.clone(),
            value: strict(&entry.value, store, &label, dynamic)?,
            disabled: None,
        });
    }
    Ok(Some(serialize_urlencoded(&resolved)))
}

/// `renderBody`: resolve `{{tokens}}` and produce the text to send, or `None` for no body.
pub fn render_body(
    body: &RequestBody,
    store: &VariableStore,
    dynamic: &mut dyn DynamicSource,
) -> Result<Option<String>, PremanError> {
    if let Some(fields) = &body.urlencoded {
        let enabled: Vec<KeyValue> = fields
            .iter()
            .filter(|e| e.disabled != Some(true))
            .cloned()
            .collect();
        return urlencoded_wire(&enabled, store, dynamic);
    }
    // Sent verbatim: a JSON round trip would reformat the payload.
    if body.raw.is_empty() {
        return Ok(None);
    }
    strict(&body.raw, store, "request body", dynamic).map(Some)
}
