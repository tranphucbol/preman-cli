//! Port of `model.ts`: the shapes preman relies on in Postman's undocumented proxy responses, and
//! the source tree `fetch` builds out of them for `convert`.

use preman_errors::{Exit, PremanError};
use preman_yaml::check::Default::EmptyArray;
use preman_yaml::check::Schema::{Array, Bool, Null, Num, Object, Str, Union};
use preman_yaml::check::{Field, Presence, Schema, default, field, optional, safe_parse};
use preman_yaml::value::{Map, Value};

const ROOT_PATH: &str = "<root>";
const UNDOCUMENTED: &str = "this is an undocumented Postman API; it may have changed";

/// `parseResponse`: the parsed value, or a transport failure listing zod's issues. The value's
/// `null` optional fields are read as absent first ([`absent_nulls`]).
pub fn parse_response(schema: &Schema, value: &Value, source: &str) -> Result<Value, PremanError> {
    safe_parse(schema, &absent_nulls(schema, value)).map_err(|issues| {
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

/// `value` without the `null` of each optional field `schema` gives no `null` to, at any depth.
///
/// Postman's v3 services answer an unset optional field with `null` rather than leaving it out:
/// a collection without auth comes back as `auth: null`, which `.optional()` rejects as
/// `Expected array, received null` and failed the whole migration, as the TypeScript did. A
/// `null` is dropped only where absence is already allowed, so it means exactly what absence
/// means; a required field's `null`, and a `null` the schema accepts (an environment value),
/// still reach the check.
pub fn absent_nulls(schema: &Schema, value: &Value) -> Value {
    match (schema, value) {
        (Schema::Object(fields), Value::Map(map)) => {
            let mut out = Map::new();
            for (key, item) in map.iter() {
                match fields.iter().find(|f| f.key == key) {
                    Some(f) if item == &Value::Null && dropped_when_null(f) => {}
                    Some(f) => out.insert(key.clone(), absent_nulls(&f.schema, item)),
                    None => out.insert(key.clone(), item.clone()),
                }
            }
            Value::Map(out)
        }
        (Schema::Record(item_schema), Value::Map(map)) => Value::Map(
            map.iter()
                .map(|(k, v)| (k.clone(), absent_nulls(item_schema, v)))
                .collect(),
        ),
        (Schema::Array(item_schema), Value::Seq(items)) => Value::Seq(
            items
                .iter()
                .map(|item| absent_nulls(item_schema, item))
                .collect(),
        ),
        (Schema::Union(options), _) => options
            .iter()
            .find(|option| same_container(option, value))
            .map_or_else(|| value.clone(), |option| absent_nulls(option, value)),
        _ => value.clone(),
    }
}

fn dropped_when_null(field: &Field) -> bool {
    !matches!(field.presence, Presence::Required) && !accepts_null(&field.schema)
}

fn accepts_null(schema: &Schema) -> bool {
    match schema {
        Schema::Null | Schema::Unknown => true,
        Schema::Union(options) => options.iter().any(accepts_null),
        _ => false,
    }
}

/// The union option a value is walked with: the first whose kind of container it is.
fn same_container(schema: &Schema, value: &Value) -> bool {
    matches!(
        (schema, value),
        (Schema::Object(_) | Schema::Record(_), Value::Map(_)) | (Schema::Array(_), Value::Seq(_))
    )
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
    let mut input = absent_nulls(&WORKSPACE, value);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn value(json: serde_json::Value) -> Value {
        Value::from_json(&json)
    }

    #[test]
    fn given_a_workspace_with_null_dependencies_when_parsed_then_every_list_is_empty() {
        let parsed = parse_workspace(
            &value(serde_json::json!({"id": "w", "name": "W", "dependencies": null})),
            "workspace",
        );
        let lists = parsed.ok().and_then(|w| w.get("dependencies").cloned());
        assert_eq!(
            lists,
            Some(value(serde_json::json!({
                "collections": [], "extensibleCollections": [], "environments": []
            })))
        );
        let parsed = parse_workspace(
            &value(
                serde_json::json!({"id": "w", "name": "W", "dependencies": {"collections": null}}),
            ),
            "workspace",
        );
        assert!(parsed.is_ok());
    }

    #[test]
    fn given_an_environment_with_nulls_when_parsed_then_only_a_null_value_survives() {
        let parsed = parse_response(
            &CLOUD_ENVIRONMENT,
            &value(serde_json::json!({
                "name": "staging",
                "values": [{"key": "k", "value": null, "enabled": null, "type": null}],
            })),
            "an environment",
        );
        assert_eq!(
            parsed.ok(),
            Some(value(
                serde_json::json!({"name": "staging", "values": [{"key": "k", "value": null}]})
            ))
        );
        let parsed = parse_response(
            &CLOUD_ENVIRONMENT,
            &value(serde_json::json!({"name": "staging", "values": null})),
            "an environment",
        );
        assert_eq!(
            parsed.ok(),
            Some(value(serde_json::json!({"name": "staging", "values": []})))
        );
    }

    #[test]
    fn given_a_workspace_list_with_a_null_type_when_parsed_then_it_reads_as_absent() {
        let parsed = parse_response(
            &WORKSPACE_LIST,
            &value(serde_json::json!([{"id": "w", "name": "W", "type": null, "team": null}])),
            "/workspaces",
        );
        assert_eq!(
            parsed.ok(),
            Some(value(
                serde_json::json!([{"id": "w", "name": "W", "team": null}])
            ))
        );
    }
}
