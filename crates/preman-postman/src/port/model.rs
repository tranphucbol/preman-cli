//! Port of `model.ts`: the shapes preman relies on in Postman's undocumented proxy responses, and
//! the source tree `fetch` builds out of them for `convert`.

use core_errors_rs::{Exit, PremanError};
use core_yaml_rs::check::Default::EmptyArray;
use core_yaml_rs::check::Schema::{Array, Bool, Null, Num, Object, Str, Union};
use core_yaml_rs::check::{Schema, default, field, optional, safe_parse};
use core_yaml_rs::value::{Map, Value};

const ROOT_PATH: &str = "<root>";
const UNDOCUMENTED: &str = "this is an undocumented Postman API; it may have changed";

/// `parseResponse`: the parsed value, or a transport failure listing zod's issues.
pub fn parse_response(schema: &Schema, value: &Value, source: &str) -> Result<Value, PremanError> {
    safe_parse(schema, value).map_err(|issues| {
        PremanError::new(format!("Postman returned an unexpected shape for {source}"))
            .with_exit_code(Exit::Transport)
            .with_details(
                issues
                    .iter()
                    .map(|issue| issue.line(ROOT_PATH))
                    .chain([UNDOCUMENTED.to_owned()]),
            )
    })
}

/// `parseResponse` of a value that may be `undefined` (`None`), which zod reports as `Required`.
pub fn parse_maybe(
    schema: &Schema,
    value: Option<&Value>,
    source: &str,
) -> Result<Value, PremanError> {
    match value {
        Some(value) => parse_response(schema, value, source),
        None => Err(
            PremanError::new(format!("Postman returned an unexpected shape for {source}"))
                .with_exit_code(Exit::Transport)
                .with_details([format!("{ROOT_PATH}: Required"), UNDOCUMENTED.to_owned()]),
        ),
    }
}

/// `proxyErrorSchema` without its refine, which [`proxy_error`] applies.
static PROXY_ERROR: Schema = Object(&[field(
    "error",
    Object(&[
        optional("name", Str),
        optional("code", Str),
        optional("message", Str),
    ]),
)]);

/// A proxy refusal's `{name, code, message}`, when `payload` is one.
pub fn proxy_error(payload: &Value) -> Option<(Option<String>, Option<String>, Option<String>)> {
    let parsed = safe_parse(&PROXY_ERROR, payload).ok()?;
    let error = parsed.get("error")?;
    let text = |key: &str| error.get(key).and_then(Value::as_str).map(str::to_owned);
    let (name, code) = (text("name"), text("code"));
    // The refine: an error envelope names its failure with either `name` or `code`.
    (name.is_some() || code.is_some()).then(|| (name, code, text("message")))
}

static ENVIRONMENT_VALUE: Schema = Object(&[
    field("key", Str),
    optional("value", Union(&[Str, Num, Bool, Null])),
    optional("enabled", Bool),
    optional("type", Str),
]);

pub static CLOUD_ENVIRONMENT: Schema = Object(&[
    field("name", Str),
    default("values", Array(&ENVIRONMENT_VALUE), EmptyArray),
]);

/// `workspaceSchema` less the `{}` default of `dependencies`, which [`parse_workspace`] supplies.
static WORKSPACE: Schema = Object(&[
    field("id", Str),
    field("name", Str),
    optional(
        "dependencies",
        Object(&[
            default("collections", Array(&Str), EmptyArray),
            default("extensibleCollections", Array(&Str), EmptyArray),
            default("environments", Array(&Str), EmptyArray),
        ]),
    ),
]);

static WORKSPACE_SUMMARY: Schema = Object(&[
    field("id", Str),
    field("name", Str),
    optional("type", Str),
    optional("team", Union(&[Str, Num, Null])),
]);

pub static WORKSPACE_LIST: Schema = Array(&WORKSPACE_SUMMARY);

static CLOUD_ITEM_STUB: Schema = Object(&[field("id", Str), field("$kind", Str)]);

pub static CLOUD_COLLECTION: Schema = Object(&[
    field("name", Str),
    optional("description", Str),
    optional("auth", Array(&Object(&[field("type", Str)]))),
    optional("scripts", Array(&Object(&[field("type", Str)]))),
    optional("variables", Array(&Object(&[field("key", Str)]))),
    default("items", Array(&CLOUD_ITEM_STUB), EmptyArray),
]);

pub static ITEM_DETAIL: Schema = Object(&[
    field("name", Str),
    default("items", Array(&CLOUD_ITEM_STUB), EmptyArray),
]);

/// `parseResponse(workspaceSchema, value, source)`: zod applies `dependencies`' `{}` default
/// before parsing it, so its own defaults fill an absent object.
pub fn parse_workspace(value: &Value, source: &str) -> Result<Value, PremanError> {
    let mut input = value.clone();
    if let Value::Map(map) = &mut input
        && !map.contains_key("dependencies")
    {
        map.insert("dependencies", Value::Map(Map::new()));
    }
    parse_response(&WORKSPACE, &input, source)
}

/// `unwrapEnvelope`: `payload[key]` when the payload is an object holding `key`.
pub fn unwrap_envelope(payload: &Value, key: &str) -> Value {
    match payload {
        Value::Map(map) => map.get(key).cloned().unwrap_or_else(|| payload.clone()),
        _ => payload.clone(),
    }
}

/// A workspace as the picker lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudWorkspace {
    pub id: String,
    pub name: String,
    pub r#type: Option<String>,
}

/// One item of a collection's tree: `kind` is Postman's `$kind`, or `folder`.
#[derive(Clone, Debug, PartialEq)]
pub struct PostmanSourceItem {
    pub kind: String,
    pub name: String,
    pub detail: Option<Value>,
    pub children: Vec<PostmanSourceItem>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PostmanSourceCollection {
    pub id: String,
    pub detail: Value,
    pub items: Vec<PostmanSourceItem>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PostmanWorkspaceSource {
    pub workspace_id: String,
    pub name: String,
    pub collections: Vec<PostmanSourceCollection>,
    pub environments: Vec<Value>,
}

/// A string field of a parsed value; the schema already proved it is there.
pub(crate) fn text_of(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// A parsed array field's items.
pub(crate) fn items_of<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    match value.get(key) {
        Some(Value::Seq(items)) => items,
        _ => &[],
    }
}
