//! Reading a request document and naming the paths an edit writes. Port of
//! `packages/desktop/src/renderer/model/request.ts`.
//!
//! The engine validated the file before handing it over, so this narrows structurally: every
//! reader answers "what should the field show", and a field the file lacks reads as empty.

#![allow(dead_code, reason = "the panes that read it land in the same round")]

use protocol::{CatalogNode, CatalogProtocol, FieldEdit, PathStep};
use serde_json::{Map, Value};

use crate::model::format::{js_trim, number_text};
use crate::model::suggest::ScriptPhase;

const HTTP_KIND: &str = "http-request";
const GRPC_KIND: &str = "grpc-request";
const KAFKA_KIND: &str = "kafka-request";
const SQL_KIND: &str = "sql-request";
const KAFKA_MODE_FIELD: &str = "mode";
const KAFKA_CONSUMER_MODE: &str = "consumer";
const DEFAULT_METHOD: &str = "GET";
const KIND_FIELD: &str = "$kind";

/// Postman's own verb list, in the order its method picker uses.
pub const HTTP_METHODS: [&str; 7] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

/// The `body.type` values core's `src/http/body.ts` acts on, plus "none".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BodyType {
    None,
    Raw,
    Urlencoded,
    Formdata,
    File,
    Graphql,
}

impl BodyType {
    pub const ALL: [Self; 6] = [
        Self::None,
        Self::Raw,
        Self::Urlencoded,
        Self::Formdata,
        Self::File,
        Self::Graphql,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Raw => "raw",
            Self::Urlencoded => "urlencoded",
            Self::Formdata => "formdata",
            Self::File => "file",
            Self::Graphql => "graphql",
        }
    }
}

pub const NO_BODY: BodyType = BodyType::None;

/// The key under `body` that holds the payload, per the v3 format.
const BODY_CONTENT_KEY: &str = "content";

/// Every `type` spelling core's `scripts/chain.ts` accepts for each phase, lower-cased. Copied by
/// hand (the renderer may not import core); without them an `afterResponse` script reads as empty.
const PRE_SCRIPT_ALIASES: &[&str] = &["beforeinvoke", "beforerequest", "prerequest", "pre-request"];
const POST_SCRIPT_ALIASES: &[&str] = &["afterresponse", "test", "postresponse", "post-response"];
/// A Kafka request runs Postman's own Kafka events beside the general ones (record 124), so its
/// slots are found by either spelling and written with the Kafka one.
const BEFORE_PRODUCE_ALIASES: &[&str] = &[
    "beforeproduce",
    "beforeinvoke",
    "beforerequest",
    "prerequest",
    "pre-request",
];
const AFTER_PRODUCE_ALIASES: &[&str] = &["afterproduce", "afterresponse", "test", "postresponse", "post-response"];
const BEFORE_CONSUME_ALIASES: &[&str] = &[
    "beforeconsume",
    "beforeinvoke",
    "beforerequest",
    "prerequest",
    "pre-request",
];
const AFTER_CONSUME_ALIASES: &[&str] = &["afterconsume", "afterresponse", "test", "postresponse", "post-response"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptTypeDef {
    /// The `type` this editor writes when it creates a slot that does not exist yet.
    pub canonical: &'static str,
    /// Every lower-cased `type` value core treats as this phase.
    pub aliases: &'static [&'static str],
}

/// gRPC and HTTP name their pre-call slot differently, which is Postman's doing.
pub const HTTP_SCRIPT_TYPES: [ScriptTypeDef; 2] = [
    ScriptTypeDef {
        canonical: "prerequest",
        aliases: PRE_SCRIPT_ALIASES,
    },
    ScriptTypeDef {
        canonical: "test",
        aliases: POST_SCRIPT_ALIASES,
    },
];
pub const GRPC_SCRIPT_TYPES: [ScriptTypeDef; 2] = [
    ScriptTypeDef {
        canonical: "beforeInvoke",
        aliases: PRE_SCRIPT_ALIASES,
    },
    ScriptTypeDef {
        canonical: "test",
        aliases: POST_SCRIPT_ALIASES,
    },
];
pub const KAFKA_PRODUCER_SCRIPT_TYPES: [ScriptTypeDef; 2] = [
    ScriptTypeDef {
        canonical: "beforeProduce",
        aliases: BEFORE_PRODUCE_ALIASES,
    },
    ScriptTypeDef {
        canonical: "afterProduce",
        aliases: AFTER_PRODUCE_ALIASES,
    },
];
pub const KAFKA_CONSUMER_SCRIPT_TYPES: [ScriptTypeDef; 2] = [
    ScriptTypeDef {
        canonical: "beforeConsume",
        aliases: BEFORE_CONSUME_ALIASES,
    },
    ScriptTypeDef {
        canonical: "afterConsume",
        aliases: AFTER_CONSUME_ALIASES,
    },
];

/// The script slots a request kind offers.
pub fn script_types(data: &Value) -> &'static [ScriptTypeDef] {
    if is_grpc(data) {
        &GRPC_SCRIPT_TYPES
    } else if is_kafka_consumer(data) {
        &KAFKA_CONSUMER_SCRIPT_TYPES
    } else if is_kafka(data) {
        &KAFKA_PRODUCER_SCRIPT_TYPES
    } else {
        &HTTP_SCRIPT_TYPES
    }
}

/// The paths a control may write: the contract between a control and the file, in one place.
pub mod field {
    pub const NAME: &[&str] = &["name"];
    pub const DESCRIPTION: &[&str] = &["description"];
    pub const URL: &[&str] = &["url"];
    pub const METHOD: &[&str] = &["method"];
    pub const METHOD_PATH: &[&str] = &["methodPath"];
    pub const MESSAGE: &[&str] = &["message", "content"];
    pub const BODY_TYPE: &[&str] = &["body", "type"];
    pub const BODY_CONTENT: &[&str] = &["body", "content"];
    pub const GRAPHQL_QUERY: &[&str] = &["body", "graphql", "query"];
    pub const GRAPHQL_VARIABLES: &[&str] = &["body", "graphql", "variables"];
    pub const FILE_SRC: &[&str] = &["body", "file", "src"];
    pub const SCHEMA_LOCATION: &[&str] = &["schema", "location"];
    pub const SCHEMA_SOURCE: &[&str] = &["schema", "source"];
    pub const AUTH_TYPE: &[&str] = &["auth", "type"];
}

/// A path of map keys as the steps a `FieldEdit` carries.
pub fn steps(keys: &[&str]) -> Vec<PathStep> {
    keys.iter().map(|key| PathStep::from(*key)).collect()
}

/// `value` `None` deletes the key, as `undefined` does in the TypeScript.
pub fn edit(path: Vec<PathStep>, value: Option<Value>) -> FieldEdit {
    FieldEdit { path, value }
}

/// The document as the editor shows it: what is on disk with the unsaved edits laid over it.
///
/// A step through a missing container creates it, as `doc.setIn` does in core. An edit with an
/// empty path and no value leaves no document at all, which reads as `null` here.
pub fn project(data: &Value, edits: &[FieldEdit]) -> Value {
    let mut result = Some(data.clone());
    for change in edits {
        result = write(result, &change.path, change.value.as_ref());
    }
    result.unwrap_or(Value::Null)
}

fn write(target: Option<Value>, path: &[PathStep], value: Option<&Value>) -> Option<Value> {
    let Some((step, rest)) = path.split_first() else {
        return value.cloned();
    };
    match step {
        PathStep::Index(index) => {
            let mut list = match target {
                Some(Value::Array(list)) => list,
                _ => Vec::new(),
            };
            if rest.is_empty() && value.is_none() {
                if *index < list.len() {
                    list.remove(*index);
                }
                return Some(Value::Array(list));
            }
            let current = list.get(*index).cloned();
            let next = write(current, rest, value).unwrap_or(Value::Null);
            // An index past the end leaves holes, which JSON writes as `null`.
            if *index >= list.len() {
                list.resize(*index + 1, Value::Null);
            }
            list[*index] = next;
            Some(Value::Array(list))
        }
        PathStep::Key(key) => {
            let mut next = match target {
                Some(Value::Object(map)) => map,
                _ => Map::new(),
            };
            if rest.is_empty() && value.is_none() {
                next.shift_remove(key);
                return Some(Value::Object(next));
            }
            let current = next.get(key).cloned();
            match write(current, rest, value) {
                Some(written) => {
                    next.insert(key.clone(), written);
                }
                None => {
                    next.shift_remove(key);
                }
            }
            Some(Value::Object(next))
        }
    }
}

pub(crate) fn record(value: Option<&Value>) -> Option<&Map<String, Value>> {
    value.and_then(Value::as_object)
}

/// A string as itself, a number or a boolean as JavaScript's `String()` writes it, else empty.
pub(crate) fn text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number_text(number),
        Some(Value::Bool(flag)) => flag.to_string(),
        _ => String::new(),
    }
}

fn at<'a>(data: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut cursor = Some(data);
    for step in path {
        cursor = record(cursor)?.get(*step);
    }
    cursor
}

/// What sits at a path of map keys and list indexes, the way a `FieldEdit` addresses it.
pub fn value_at<'a>(data: &'a Value, path: &[PathStep]) -> Option<&'a Value> {
    let mut cursor = Some(data);
    for step in path {
        cursor = match step {
            PathStep::Key(key) => record(cursor)?.get(key),
            PathStep::Index(index) => cursor?.as_array()?.get(*index),
        };
    }
    cursor
}

/// Read one field as a string, for a control's value.
pub fn read_text(data: &Value, path: &[&str]) -> String {
    text(at(data, path))
}

/// Whether the document carries this key at all. For `auth:` that is the whole distinction:
/// an absent block inherits and an empty one does not.
pub fn declares(data: &Value, path: &[&str]) -> bool {
    at(data, path).is_some()
}

pub fn read_kind(data: &Value) -> String {
    read_text(data, &[KIND_FIELD])
}

pub fn is_http(data: &Value) -> bool {
    read_kind(data) == HTTP_KIND
}

pub fn is_grpc(data: &Value) -> bool {
    read_kind(data) == GRPC_KIND
}

pub fn is_kafka(data: &Value) -> bool {
    read_kind(data) == KAFKA_KIND
}

pub fn is_sql(data: &Value) -> bool {
    read_kind(data) == SQL_KIND
}

/// A Kafka request reads when its `mode` says so; anything else produces, as the runner decides.
pub fn is_kafka_consumer(data: &Value) -> bool {
    is_kafka(data) && read_text(data, &[KAFKA_MODE_FIELD]) == KAFKA_CONSUMER_MODE
}

pub fn read_method(data: &Value) -> String {
    let raw = read_text(data, field::METHOD);
    if raw.is_empty() {
        DEFAULT_METHOD.to_owned()
    } else {
        raw.to_uppercase()
    }
}

/// A gRPC `url` as the two things the request bar edits: the lock, and the authority beside it.
/// `grpcs://` is the one place a request can say TLS, so the scheme is the lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrpcUrl {
    /// `grpcs://` is present, pinning TLS on regardless of port or host.
    pub tls: bool,
    /// Everything after the scheme: `host:port`, or the `{{token}}` that resolves to one.
    pub authority: String,
}

const SCHEME_END: &str = "://";
const SECURE_GRPC_SCHEME: &str = "grpcs";
/// The schemes `grpc/target.ts:shouldUseTls` treats as "TLS, decided".
const SECURE_GRPC_SCHEMES: [&str; 2] = [SECURE_GRPC_SCHEME, "https"];

/// `^([a-z][a-z0-9+.-]*)://`, case-insensitively: the scheme and the length of the whole prefix.
fn scheme_of(text: &str) -> Option<(&str, usize)> {
    let mut chars = text.char_indices();
    let (_, first) = chars.next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    let end = chars
        .find(|(_, char)| !(char.is_ascii_alphanumeric() || matches!(char, '+' | '.' | '-')))
        .map_or(text.len(), |(index, _)| index);
    text[end..]
        .starts_with(SCHEME_END)
        .then(|| (&text[..end], end + SCHEME_END.len()))
}

pub fn parse_grpc_url(raw: &str) -> GrpcUrl {
    let trimmed = js_trim(raw);
    match scheme_of(trimmed) {
        None => GrpcUrl {
            tls: false,
            authority: trimmed.to_owned(),
        },
        Some((scheme, prefix)) => GrpcUrl {
            tls: SECURE_GRPC_SCHEMES.contains(&scheme.to_lowercase().as_str()),
            authority: trimmed[prefix..].to_owned(),
        },
    }
}

pub fn read_grpc_url(data: &Value) -> GrpcUrl {
    parse_grpc_url(&read_text(data, field::URL))
}

/// Unlocking drops the scheme rather than writing `grpc://`: core would still turn TLS on for
/// `:443`, so absent ("the target decides") is the truthful other state.
pub fn format_grpc_url(url: &GrpcUrl) -> String {
    if url.tls {
        format!("{SECURE_GRPC_SCHEME}{SCHEME_END}{}", url.authority)
    } else {
        url.authority.clone()
    }
}

pub fn edit_grpc_tls(data: &Value, tls: bool) -> Vec<FieldEdit> {
    let authority = read_grpc_url(data).authority;
    let url = format_grpc_url(&GrpcUrl { tls, authority });
    vec![edit(steps(field::URL), Some(Value::String(url)))]
}

/// Commit what was typed into the authority field. A typed scheme moves the lock; without one
/// the lock is left alone, or any edit to the host of a pinned request would unlock it.
pub fn edit_grpc_authority(data: &Value, typed: &str) -> Vec<FieldEdit> {
    let parsed = parse_grpc_url(typed);
    let tls = if scheme_of(js_trim(typed)).is_some() {
        parsed.tls
    } else {
        read_grpc_url(data).tls
    };
    let url = format_grpc_url(&GrpcUrl {
        tls,
        authority: parsed.authority,
    });
    vec![edit(steps(field::URL), Some(Value::String(url)))]
}

pub fn read_body_type(data: &Value) -> BodyType {
    let raw = read_text(data, field::BODY_TYPE);
    BodyType::ALL
        .into_iter()
        .find(|candidate| candidate.as_str() == raw)
        .unwrap_or(if raw.is_empty() { NO_BODY } else { BodyType::Raw })
}

/// The raw `body.type` the engine checks as JSON (record 123): `preman lint` reads it trimmed and
/// in any case, so the editor does too. Every other raw type is sent as text nobody parses.
pub fn is_json_body(data: &Value) -> bool {
    js_trim(&read_text(data, field::BODY_TYPE)).eq_ignore_ascii_case(JSON_BODY_TYPE)
}

const JSON_BODY_TYPE: &str = "json";

/// Where a url-encoded or form-data body keeps its list, under `body`. The format puts it in
/// `content`; preman's own `urlencoded` and `formdata` keys win when a file has them, as the engine
/// reads them first, so the grid edits what is sent.
pub fn form_field(data: &Value, kind: BodyType) -> &'static str {
    let legacy = kind.as_str();
    let has_legacy = matches!(kind, BodyType::Urlencoded | BodyType::Formdata)
        && data.get("body").and_then(|body| body.get(legacy)).is_some();
    if has_legacy { legacy } else { BODY_CONTENT_KEY }
}

/// A url-encoded body written as one text `content` is edited as text, not as a grid of nothing.
pub fn is_text_form(data: &Value, kind: BodyType) -> bool {
    kind == BodyType::Urlencoded
        && form_field(data, kind) == BODY_CONTENT_KEY
        && matches!(at(data, field::BODY_CONTENT), Some(Value::String(_)))
}

/// Decision 7: the app never regenerates `methodDescriptor`, it only reports whether one is there.
pub fn has_descriptor(data: &Value) -> bool {
    !read_text(data, &["methodDescriptor"]).is_empty()
}

/// The `schema.source` that asks the server for the schema (plan 037, D18): the engine's spelling.
pub const REFLECTION_SOURCE: &str = "reflection";

/// The request reads its schema from the server rather than a `.proto`.
pub fn uses_reflection(data: &Value) -> bool {
    read_text(data, field::SCHEMA_SOURCE) == REFLECTION_SOURCE
}

/// A gRPC request with no method yet: there is nothing to send, and the engine's answer to an
/// empty `methodPath` is a parse error that does not say what to do.
pub fn lacks_method(data: &Value) -> bool {
    is_grpc(data) && js_trim(&read_text(data, field::METHOD_PATH)).is_empty()
}

/// [`lacks_method`] for a request no tab holds: its catalog label is the method's last segment.
pub fn node_lacks_method(node: &CatalogNode) -> bool {
    node.protocol == Some(CatalogProtocol::Grpc) && node.label.as_deref().is_none_or(|label| js_trim(label).is_empty())
}

/// Headers and params are a YAML map in some files and an array in others; the editor writes
/// back the shape it found, so a keystroke never restructures a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PairShape {
    Map,
    Array,
    Absent,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pair {
    pub key: String,
    pub value: String,
    pub disabled: bool,
    /// Where this pair lives: the map key, or the array index.
    pub at: PathStep,
    /// The entry an array-shaped pair was read from, so a rewrite keeps the keys the grid does not
    /// model (a form-data file field's `type`, `src` and `contentType`).
    pub source: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PairList {
    pub shape: PairShape,
    pub pairs: Vec<Pair>,
}

pub fn read_pairs(data: &Value, field: &str) -> PairList {
    read_pairs_at(data, &[field])
}

/// `read_pairs` for a nested list. The two shapes are one rule, so there is one reader of them.
pub fn read_pairs_at(data: &Value, path: &[&str]) -> PairList {
    match at(data, path) {
        Some(Value::Array(entries)) => PairList {
            shape: PairShape::Array,
            pairs: entries
                .iter()
                .enumerate()
                .map(|(index, entry)| {
                    let holder = entry.as_object();
                    Pair {
                        key: text(holder.and_then(|holder| holder.get("key"))),
                        value: text(holder.and_then(|holder| holder.get("value"))),
                        disabled: holder.and_then(|holder| holder.get("disabled")) == Some(&Value::Bool(true)),
                        at: PathStep::Index(index),
                        source: holder.cloned(),
                    }
                })
                .collect(),
        },
        Some(Value::Object(holder)) => PairList {
            shape: PairShape::Map,
            pairs: map_pairs(holder),
        },
        _ => PairList {
            shape: PairShape::Absent,
            pairs: Vec::new(),
        },
    }
}

fn map_pairs(holder: &Map<String, Value>) -> Vec<Pair> {
    holder
        .iter()
        .map(|(key, value)| Pair {
            key: key.clone(),
            value: text(Some(value)),
            disabled: false,
            at: PathStep::Key(key.clone()),
            source: None,
        })
        .collect()
}

/// gRPC metadata is a pair list like any other, in either shape.
pub fn read_metadata(data: &Value) -> Vec<Pair> {
    read_pairs(data, "metadata").pairs
}

/// The edit that changes one pair's value in place.
///
/// These writers branch on `Map` and treat every other shape as the array: an absent field is
/// one the file has not written yet, and the format's default for every pair list is the array.
pub fn edit_pair_value(field: &str, list: &PairList, pair: &Pair, value: &str) -> FieldEdit {
    match list.shape {
        PairShape::Map => edit(
            vec![field.into(), pair.key.clone().into()],
            Some(Value::String(value.to_owned())),
        ),
        PairShape::Absent => {
            let entry = as_entry(&Pair {
                value: value.to_owned(),
                ..pair.clone()
            });
            edit(vec![field.into()], Some(Value::Array(vec![entry])))
        }
        PairShape::Array => edit(
            vec![field.into(), pair.at.clone(), "value".into()],
            Some(Value::String(value.to_owned())),
        ),
    }
}

/// Renaming a map key is a delete plus an add, which drops any comment on the old key.
pub fn edit_pair_key(field: &str, list: &PairList, pair: &Pair, key: &str) -> Vec<FieldEdit> {
    match list.shape {
        PairShape::Map => vec![
            edit(vec![field.into(), pair.key.clone().into()], None),
            edit(vec![field.into(), key.into()], Some(Value::String(pair.value.clone()))),
        ],
        PairShape::Absent => {
            let entry = as_entry(&Pair {
                key: key.to_owned(),
                ..pair.clone()
            });
            vec![edit(vec![field.into()], Some(Value::Array(vec![entry])))]
        }
        PairShape::Array => vec![edit(
            vec![field.into(), pair.at.clone(), "key".into()],
            Some(Value::String(key.to_owned())),
        )],
    }
}

pub fn edit_pair_removed(field: &str, list: &PairList, pair: &Pair) -> Vec<FieldEdit> {
    if list.shape != PairShape::Array {
        return vec![edit(vec![field.into(), pair.key.clone().into()], None)];
    }
    let remaining = list
        .pairs
        .iter()
        .filter(|candidate| candidate.at != pair.at)
        .map(as_entry)
        .collect();
    vec![edit(vec![field.into()], Some(Value::Array(remaining)))]
}

pub fn edit_pair_added(field: &str, list: &PairList, key: &str, value: &str) -> Vec<FieldEdit> {
    if list.shape == PairShape::Map {
        return vec![edit(
            vec![field.into(), key.into()],
            Some(Value::String(value.to_owned())),
        )];
    }
    let mut entries: Vec<Value> = list.pairs.iter().map(as_entry).collect();
    entries.push(
        PairEntry {
            key: key.to_owned(),
            value: value.to_owned(),
            disabled: false,
        }
        .to_value(),
    );
    vec![edit(vec![field.into()], Some(Value::Array(entries)))]
}

/// Toggling `disabled` needs the array shape, so a map-shaped field is migrated whole; the caller
/// warns first. The flag goes through `as_entry` so a row can be switched back on, not only off.
pub fn edit_pair_enabled(field: &str, list: &PairList, pair: &Pair, disabled: bool) -> Vec<FieldEdit> {
    let entries = list
        .pairs
        .iter()
        .map(|candidate| {
            as_entry(&Pair {
                disabled: if candidate.at == pair.at {
                    disabled
                } else {
                    candidate.disabled
                },
                ..candidate.clone()
            })
        })
        .collect();
    vec![edit(vec![field.into()], Some(Value::Array(entries)))]
}

/// One entry of an array-shaped pair list as the bulk editor parses it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairEntry {
    pub key: String,
    pub value: String,
    /// Written only when true.
    pub disabled: bool,
}

impl PairEntry {
    pub fn to_value(&self) -> Value {
        let mut entry = Map::new();
        entry.insert(KEY_KEY.to_owned(), Value::String(self.key.clone()));
        entry.insert(VALUE_KEY.to_owned(), Value::String(self.value.clone()));
        if self.disabled {
            entry.insert(DISABLED_KEY.to_owned(), Value::Bool(true));
        }
        Value::Object(entry)
    }
}

const KEY_KEY: &str = "key";
const VALUE_KEY: &str = "value";
const DISABLED_KEY: &str = "disabled";
/// The three keys the grid owns; anything else on the source entry is the file's to keep.
const MODELLED_KEYS: [&str; 3] = [KEY_KEY, VALUE_KEY, DISABLED_KEY];

fn as_entry(pair: &Pair) -> Value {
    let mut entry = Map::new();
    for (name, value) in pair.source.iter().flatten() {
        if !MODELLED_KEYS.contains(&name.as_str()) {
            entry.insert(name.clone(), value.clone());
        }
    }
    entry.insert(KEY_KEY.to_owned(), Value::String(pair.key.clone()));
    entry.insert(VALUE_KEY.to_owned(), Value::String(pair.value.clone()));
    if pair.disabled {
        entry.insert(DISABLED_KEY.to_owned(), Value::Bool(true));
    }
    Value::Object(entry)
}

/// `key: value` per line, the text form of a grid. Blank lines and `#` comments are skipped.
const BULK_SEPARATOR: &str = ":";
const BULK_COMMENT: &str = "#";
const BULK_LINE_BREAK: &str = "\n";
const DISABLED_PREFIX: &str = "//";

pub fn pairs_to_text(pairs: &[Pair]) -> String {
    pairs
        .iter()
        .map(|pair| {
            let prefix = if pair.disabled { DISABLED_PREFIX } else { "" };
            format!("{prefix}{}{BULK_SEPARATOR} {}", pair.key, pair.value)
        })
        .collect::<Vec<_>>()
        .join(BULK_LINE_BREAK)
}

pub fn text_to_pairs(value: &str) -> Vec<PairEntry> {
    let mut entries = Vec::new();
    for line in value.split(BULK_LINE_BREAK) {
        let trimmed = js_trim(line);
        if trimmed.is_empty() || trimmed.starts_with(BULK_COMMENT) {
            continue;
        }
        let disabled = trimmed.starts_with(DISABLED_PREFIX);
        let body = if disabled {
            js_trim(&trimmed[DISABLED_PREFIX.len()..])
        } else {
            trimmed
        };
        let (key, text) = match body.find(BULK_SEPARATOR) {
            None => (body, ""),
            Some(split) => (&body[..split], js_trim(&body[split + BULK_SEPARATOR.len()..])),
        };
        let key = js_trim(key);
        if key.is_empty() {
            continue;
        }
        entries.push(PairEntry {
            key: key.to_owned(),
            value: text.to_owned(),
            disabled,
        });
    }
    entries
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptSlot {
    pub r#type: String,
    pub code: String,
    /// Index in the `scripts` array, or `None` when the file has no such slot yet.
    pub at: Option<usize>,
}

const SCRIPTS_FIELD: &str = "scripts";
const SCRIPT_LANGUAGE: &str = "javascript";

fn script_entries(data: &Value) -> &[Value] {
    at(data, &[SCRIPTS_FIELD])
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// Which side of the call a script slot's `type` runs on, by the aliases core accepts; `None`
/// for a type core would not run.
pub fn script_phase(r#type: &str) -> Option<ScriptPhase> {
    let kind = js_trim(r#type).to_lowercase();
    if BEFORE_PRODUCE_ALIASES.contains(&kind.as_str()) || BEFORE_CONSUME_ALIASES.contains(&kind.as_str()) {
        Some(ScriptPhase::Before)
    } else if AFTER_PRODUCE_ALIASES.contains(&kind.as_str()) || AFTER_CONSUME_ALIASES.contains(&kind.as_str()) {
        Some(ScriptPhase::After)
    } else {
        None
    }
}

pub fn read_scripts(data: &Value, types: &[ScriptTypeDef]) -> Vec<ScriptSlot> {
    let existing = script_entries(data);
    types
        .iter()
        .map(|def| {
            let index = existing.iter().position(|entry| {
                let kind = text(record(Some(entry)).and_then(|holder| holder.get("type")));
                def.aliases.contains(&js_trim(&kind).to_lowercase().as_str())
            });
            let holder = index.and_then(|index| record(existing.get(index)));
            ScriptSlot {
                r#type: def.canonical.to_owned(),
                code: text(holder.and_then(|holder| holder.get("code"))),
                at: index,
            }
        })
        .collect()
}

pub fn edit_script(data: &Value, slot: &ScriptSlot, code: &str) -> Vec<FieldEdit> {
    if let Some(index) = slot.at {
        return vec![edit(
            vec![SCRIPTS_FIELD.into(), index.into(), "code".into()],
            Some(Value::String(code.to_owned())),
        )];
    }
    let mut entry = Map::new();
    entry.insert("type".to_owned(), Value::String(slot.r#type.clone()));
    entry.insert("language".to_owned(), Value::String(SCRIPT_LANGUAGE.to_owned()));
    entry.insert("code".to_owned(), Value::String(code.to_owned()));
    vec![edit(
        vec![SCRIPTS_FIELD.into(), script_entries(data).len().into()],
        Some(Value::Object(entry)),
    )]
}

/// `settings` is an open record, so the editor surfaces the keys the file already has.
pub fn read_settings(data: &Value) -> Vec<Pair> {
    record(at(data, &["settings"])).map_or_else(Vec::new, map_pairs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn given_every_slot_type_when_its_phase_is_read_then_aliases_land_on_their_side() {
        assert_eq!(script_phase("beforeInvoke"), Some(ScriptPhase::Before));
        assert_eq!(script_phase("prerequest"), Some(ScriptPhase::Before));
        assert_eq!(script_phase(" Pre-Request "), Some(ScriptPhase::Before));
        assert_eq!(script_phase("test"), Some(ScriptPhase::After));
        assert_eq!(script_phase("afterResponse"), Some(ScriptPhase::After));
        assert_eq!(script_phase("onMessage"), None);
    }

    fn scripts_of(entries: &[(&str, &str)]) -> Value {
        let scripts: Vec<Value> = entries
            .iter()
            .map(|(kind, code)| json!({ "type": kind, "code": code, "language": "javascript" }))
            .collect();
        json!({ "scripts": scripts })
    }

    fn slot_of(slots: &[ScriptSlot], kind: &str) -> ScriptSlot {
        slots
            .iter()
            .find(|candidate| candidate.r#type == kind)
            .cloned()
            .unwrap_or_else(|| panic!("no \"{kind}\" slot in {slots:?}"))
    }

    fn edits_json(edits: &[FieldEdit]) -> Value {
        serde_json::to_value(edits).unwrap()
    }

    #[test]
    fn given_a_grpc_request_with_a_blank_method_path_when_checked_then_it_lacks_a_method() {
        assert!(lacks_method(&json!({ "$kind": "grpc-request", "methodPath": "  " })));
        assert!(lacks_method(&json!({ "$kind": "grpc-request" })));
        assert!(!lacks_method(
            &json!({ "$kind": "grpc-request", "methodPath": "test.echo.EchoService.Echo" })
        ));
        assert!(!lacks_method(&json!({ "$kind": "http-request", "url": "x" })));
    }

    #[test]
    fn given_a_catalog_row_when_checked_then_only_a_grpc_one_without_a_label_lacks_a_method() {
        let row = |speaks, label: Option<&str>| CatalogNode {
            id: "a.request.yaml".to_owned(),
            kind: protocol::CatalogNodeKind::Request,
            name: "a".to_owned(),
            file: "/w/a.request.yaml".to_owned(),
            parent_id: None,
            depth: 0,
            order: 0.0,
            protocol: Some(speaks),
            label: label.map(str::to_owned),
            auth: None,
        };
        assert!(node_lacks_method(&row(CatalogProtocol::Grpc, Some(""))));
        assert!(node_lacks_method(&row(CatalogProtocol::Grpc, None)));
        assert!(!node_lacks_method(&row(CatalogProtocol::Grpc, Some("Echo"))));
        assert!(!node_lacks_method(&row(CatalogProtocol::Http, Some("GET"))));
    }

    #[test]
    fn given_after_response_type_on_grpc_request_when_read_then_fills_the_test_slot() {
        let data = scripts_of(&[("afterResponse", "pm.test('x', () => {});")]);
        let slots = read_scripts(&data, &GRPC_SCRIPT_TYPES);
        let test = slot_of(&slots, "test");
        assert_eq!(test.code, "pm.test('x', () => {});");
        assert_eq!(test.at, Some(0));
    }

    #[test]
    fn given_before_request_type_on_http_request_when_read_then_fills_the_prerequest_slot() {
        let data = scripts_of(&[("beforeRequest", "pm.environment.set('a', '1');")]);
        let slots = read_scripts(&data, &HTTP_SCRIPT_TYPES);
        let pre = slot_of(&slots, "prerequest");
        assert_eq!(pre.code, "pm.environment.set('a', '1');");
        assert_eq!(pre.at, Some(0));
    }

    #[test]
    fn given_post_response_type_on_http_request_when_read_then_fills_the_test_slot() {
        let data = scripts_of(&[("post-response", "pm.test('y', () => {});")]);
        let slots = read_scripts(&data, &HTTP_SCRIPT_TYPES);
        assert_eq!(slot_of(&slots, "test").code, "pm.test('y', () => {});");
    }

    #[test]
    fn given_mixed_case_type_when_read_then_still_matches() {
        let data = scripts_of(&[("AfterResponse", "1;")]);
        assert_eq!(slot_of(&read_scripts(&data, &GRPC_SCRIPT_TYPES), "test").code, "1;");
    }

    #[test]
    fn given_no_scripts_when_read_then_every_canonical_slot_is_empty_and_unindexed() {
        let slots = read_scripts(&json!({}), &GRPC_SCRIPT_TYPES);
        let kinds: Vec<&str> = slots.iter().map(|slot| slot.r#type.as_str()).collect();
        assert_eq!(kinds, ["beforeInvoke", "test"]);
        for slot in slots {
            assert_eq!(slot.code, "");
            assert_eq!(slot.at, None);
        }
    }

    #[test]
    fn given_unrelated_script_type_when_read_then_the_slot_stays_unfilled() {
        let data = scripts_of(&[("onMessage", "1;")]);
        assert_eq!(slot_of(&read_scripts(&data, &GRPC_SCRIPT_TYPES), "test").at, None);
    }

    #[test]
    fn given_an_aliased_existing_slot_when_edited_then_patches_it_in_place_rather_than_appending() {
        let data = scripts_of(&[("afterResponse", "old();")]);
        let slot = slot_of(&read_scripts(&data, &GRPC_SCRIPT_TYPES), "test");
        let edits = edit_script(&data, &slot, "new();");
        // Appending instead would leave both scripts in the file, both running on every call.
        assert_eq!(
            edits_json(&edits),
            json!([{ "path": ["scripts", 0, "code"], "value": "new();" }])
        );
    }

    #[test]
    fn given_no_existing_slot_when_edited_then_appends_one_under_the_canonical_type() {
        let data = scripts_of(&[]);
        let slot = slot_of(&read_scripts(&data, &GRPC_SCRIPT_TYPES), "test");
        let edits = edit_script(&data, &slot, "new();");
        assert_eq!(
            edits_json(&edits),
            json!([{ "path": ["scripts", 0], "value": { "type": "test", "language": "javascript", "code": "new();" } }])
        );
        // The appended entry keeps the key order the TypeScript writes.
        assert_eq!(
            serde_json::to_string(&edits[0].value).unwrap(),
            r#"{"type":"test","language":"javascript","code":"new();"}"#
        );
    }

    // Not in the Vitest suite: the projection, the pair-list shapes and the gRPC url split are
    // exercised there only through the panes, so the rules they state are pinned here.

    #[test]
    fn given_edits_through_missing_containers_when_projected_then_they_are_created() {
        let data = json!({ "name": "a" });
        let next = project(&data, &[edit(steps(field::GRAPHQL_QUERY), Some(json!("{ me }")))]);
        assert_eq!(
            next,
            json!({ "name": "a", "body": { "graphql": { "query": "{ me }" } } })
        );
        assert_eq!(data, json!({ "name": "a" }));
    }

    #[test]
    fn given_an_undefined_value_when_projected_then_the_key_or_index_is_deleted_in_order() {
        let data = json!({ "a": 1, "b": 2, "c": 3, "list": ["x", "y", "z"] });
        let next = project(
            &data,
            &[
                edit(steps(&["b"]), None),
                edit(vec!["list".into(), 1.into()], None),
                edit(steps(&["d"]), Some(Value::Null)),
            ],
        );
        assert_eq!(
            serde_json::to_string(&next).unwrap(),
            r#"{"a":1,"c":3,"list":["x","z"],"d":null}"#
        );
    }

    #[test]
    fn given_map_shaped_headers_when_value_edited_then_map_key_written() {
        let data = json!({ "headers": { "Accept": "*/*" } });
        let list = read_pairs(&data, "headers");
        assert_eq!(list.shape, PairShape::Map);
        let change = edit_pair_value("headers", &list, &list.pairs[0], "text/plain");
        assert_eq!(
            project(&data, &[change]),
            json!({ "headers": { "Accept": "text/plain" } })
        );
    }

    #[test]
    fn given_absent_metadata_when_a_pair_is_added_then_it_is_written_as_an_array() {
        let data = json!({});
        let list = read_pairs(&data, "metadata");
        assert_eq!(list.shape, PairShape::Absent);
        let next = project(&data, &edit_pair_added("metadata", &list, "x-id", "1"));
        assert_eq!(next, json!({ "metadata": [{ "key": "x-id", "value": "1" }] }));
    }

    #[test]
    fn given_a_disabled_row_when_enabled_then_the_flag_is_dropped_and_extra_keys_survive() {
        let data = json!({ "body": { "formdata": [
            { "key": "f", "value": "", "type": "file", "src": "/a.png", "disabled": true },
            { "key": "t", "value": "v" }
        ] } });
        let list = read_pairs_at(&data, &["body", "formdata"]);
        let edits = edit_pair_enabled("formdata", &list, &list.pairs[0], false);
        assert_eq!(
            serde_json::to_string(&edits[0].value).unwrap(),
            r#"[{"type":"file","src":"/a.png","key":"f","value":""},{"key":"t","value":"v"}]"#
        );
    }

    #[test]
    fn given_a_v3_form_body_when_its_field_is_read_then_the_grid_lists_body_content() {
        let list = json!({ "body": { "type": "urlencoded", "content": [
            { "key": "appid", "value": "{{app_id}}" },
            { "key": "note", "value": "hello" }
        ] } });
        let map = json!({ "body": { "type": "urlencoded", "content": { "appid": "1", "note": "hello" } } });
        let parts = json!({ "body": { "type": "formdata", "content": [
            { "key": "clientid", "type": "text", "value": "1" },
            { "key": "upload", "type": "file", "src": "a.png" }
        ] } });
        let read = |data: &Value, kind| {
            let holder = data.get("body").cloned().unwrap_or(Value::Null);
            let field = form_field(data, kind);
            (field, read_pairs(&holder, field))
        };
        let (field, pairs) = read(&list, BodyType::Urlencoded);
        assert_eq!(field, "content");
        assert_eq!(pairs.shape, PairShape::Array);
        assert_eq!(
            pairs
                .pairs
                .iter()
                .map(|pair| (pair.key.as_str(), pair.value.as_str()))
                .collect::<Vec<_>>(),
            [("appid", "{{app_id}}"), ("note", "hello")]
        );
        let (_, pairs) = read(&map, BodyType::Urlencoded);
        assert_eq!(pairs.shape, PairShape::Map);
        assert_eq!(pairs.pairs.len(), 2);
        let (field, pairs) = read(&parts, BodyType::Formdata);
        assert_eq!(field, "content");
        assert_eq!(pairs.pairs.len(), 2);
        assert!(!is_text_form(&list, BodyType::Urlencoded));
    }

    #[test]
    fn given_a_legacy_form_key_when_its_field_is_read_then_the_legacy_key_wins() {
        let data = json!({ "body": { "type": "formdata", "content": "ignored", "formdata": [] } });
        assert_eq!(form_field(&data, BodyType::Formdata), "formdata");
        let data = json!({ "body": { "type": "urlencoded", "urlencoded": { "a": "1" } } });
        assert_eq!(form_field(&data, BodyType::Urlencoded), "urlencoded");
    }

    #[test]
    fn given_text_urlencoded_content_when_checked_then_it_is_edited_as_text() {
        let data = json!({ "body": { "type": "urlencoded", "content": "a=1&b=2" } });
        assert!(is_text_form(&data, BodyType::Urlencoded));
        assert!(!is_text_form(&data, BodyType::Formdata));
    }

    #[test]
    fn given_an_empty_form_body_when_a_field_is_added_then_it_is_written_under_content() {
        let data = json!({ "body": { "type": "urlencoded" } });
        let field = form_field(&data, BodyType::Urlencoded);
        let holder = data.get("body").cloned().unwrap_or(Value::Null);
        let list = read_pairs(&holder, field);
        let next = project(&holder, &edit_pair_added(field, &list, "appid", "1"));
        assert_eq!(
            next,
            json!({ "type": "urlencoded", "content": [{ "key": "appid", "value": "1" }] })
        );
    }

    #[test]
    fn given_map_pairs_when_renamed_or_removed_then_the_map_keys_change() {
        let data = json!({ "headers": { "A": "1", "B": "2" } });
        let list = read_pairs(&data, "headers");
        let renamed = project(&data, &edit_pair_key("headers", &list, &list.pairs[0], "C"));
        assert_eq!(
            serde_json::to_string(&renamed).unwrap(),
            r#"{"headers":{"B":"2","C":"1"}}"#
        );
        let removed = project(&data, &edit_pair_removed("headers", &list, &list.pairs[1]));
        assert_eq!(removed, json!({ "headers": { "A": "1" } }));
    }

    #[test]
    fn given_bulk_text_when_parsed_then_comments_blanks_and_disabled_rows_are_read() {
        let entries = text_to_pairs("# note\n\nA: 1\n// B : two: x \n:nokey\nC");
        assert_eq!(
            entries,
            [
                PairEntry {
                    key: "A".into(),
                    value: "1".into(),
                    disabled: false
                },
                PairEntry {
                    key: "B".into(),
                    value: "two: x".into(),
                    disabled: true
                },
                PairEntry {
                    key: "C".into(),
                    value: String::new(),
                    disabled: false
                },
            ]
        );
        let list = read_pairs(
            &json!({ "h": [{ "key": "A", "value": "1", "disabled": true }, { "key": "B", "value": 2 }] }),
            "h",
        );
        assert_eq!(pairs_to_text(&list.pairs), "//A: 1\nB: 2");
    }

    #[test]
    fn given_grpc_urls_when_parsed_then_the_scheme_is_the_lock() {
        assert_eq!(
            parse_grpc_url(" GRPCS://host:443 "),
            GrpcUrl {
                tls: true,
                authority: "host:443".into()
            }
        );
        assert!(!parse_grpc_url("grpc://host").tls);
        assert_eq!(parse_grpc_url("{{host}}").authority, "{{host}}");
        let pinned = json!({ "url": "grpcs://a:1" });
        let typed = project(&pinned, &edit_grpc_authority(&pinned, "b:2"));
        assert_eq!(typed["url"], "grpcs://b:2");
        let unlocked = project(&pinned, &edit_grpc_tls(&pinned, false));
        assert_eq!(unlocked["url"], "a:1");
        assert_eq!(project(&pinned, &edit_grpc_authority(&pinned, "http://c"))["url"], "c");
    }

    #[test]
    fn given_documents_when_read_then_absent_fields_read_as_empty() {
        let data = json!({ "$kind": "http-request", "method": "post", "body": { "type": "weird" }, "port": 8080 });
        assert!(is_http(&data));
        assert!(!is_grpc(&data));
        assert_eq!(read_method(&data), "POST");
        assert_eq!(read_method(&json!({})), "GET");
        assert_eq!(read_body_type(&data), BodyType::Raw);
        assert_eq!(read_body_type(&json!({})), BodyType::None);
        assert!(!is_json_body(&data));
        assert!(is_json_body(&json!({ "body": { "type": " JSON " } })));
        assert_eq!(read_text(&data, &["port"]), "8080");
        assert!(declares(&data, &["body"]));
        assert!(!has_descriptor(&data));
        assert_eq!(
            read_settings(&json!({ "settings": { "timeout": 5, "on": true } }))[1].value,
            "true"
        );
    }
}
