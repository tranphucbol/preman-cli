//! JS values as the bridge and the error replay (`tests/errors.rs`) read them: the shapes
//! `record/original.mjs` hands the original.

use indexmap::IndexMap;
use preman_scripts::send::HeaderValue;
use preman_vars::store::{Scope, VariableStore};
use serde_json::{Map, Value, json};
use url::Url;

use preman_golden as js;
use preman_http::headers::KeyValue;

/// `String(value)` for the scalars a recording passes where the original interpolates one.
pub fn js_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => "null".to_owned(),
        Value::Bool(b) => b.to_string(),
        Value::Array(items) => items.iter().map(js_string).collect::<Vec<_>>().join(","),
        Value::Object(_) if js::is_undefined(value) => "undefined".to_owned(),
        Value::Object(_) => "[object Object]".to_owned(),
        Value::Number(_) => js::as_number(value).map_or_else(String::new, js::number_to_string),
    }
}

/// `new URL(String(value))`.
pub fn url_of(value: &Value) -> Result<Url, String> {
    Url::parse(&js_string(value)).map_err(|_| "TypeError: Invalid URL".to_owned())
}

/// A list of `{key, value, disabled?}` rows, as the helpers' callers build them.
pub fn key_values(value: &Value) -> Vec<KeyValue> {
    let rows = value.as_array().map(Vec::as_slice).unwrap_or_default();
    rows.iter()
        .map(|row| KeyValue {
            key: js_string(&row["key"]),
            value: js_string(&row["value"]),
            disabled: row["disabled"].as_bool(),
        })
        .collect()
}

pub fn key_value_json(entry: &KeyValue) -> Value {
    let mut row = json!({ "key": entry.key, "value": entry.value });
    if let (Some(disabled), Value::Object(fields)) = (entry.disabled, &mut row) {
        fields.insert("disabled".to_owned(), Value::Bool(disabled));
    }
    row
}

pub fn key_values_json(entries: &[KeyValue]) -> Value {
    Value::Array(entries.iter().map(key_value_json).collect())
}

pub fn header_map_json(headers: &IndexMap<String, HeaderValue>) -> Value {
    let object: Map<String, Value> = headers
        .iter()
        .map(|(name, value)| {
            let value = match value {
                HeaderValue::One(one) => json!(one),
                HeaderValue::Many(many) => json!(many),
            };
            (name.clone(), value)
        })
        .collect();
    Value::Object(object)
}

/// A `store` argument: a `VariableStore`'s own fields as they serialize, or the error the
/// original meets calling `store.get` on anything else. The reading preman-auth's bridge does.
pub fn store_from_js(value: &Value) -> Result<VariableStore, String> {
    let fields = value
        .as_object()
        .filter(|object| object.contains_key("scopes") && object.contains_key("dirty"));
    let Some(fields) = fields else {
        let receiver = if value.is_null() {
            "null"
        } else if js::is_undefined(value) {
            "undefined"
        } else {
            return Err("TypeError: store.get is not a function".to_owned()); // recorded-literal: V8's TypeError text
        };
        return Err(format!(
            "TypeError: Cannot read properties of {receiver} (reading 'get')"
        ));
    };
    let mut store = VariableStore::new();
    for scope in Scope::ALL {
        let entries = fields["scopes"][scope.name()]["$map"].as_array();
        let pairs = entries
            .into_iter()
            .flatten()
            .filter_map(|pair| Some((pair[0].as_str()?.to_owned(), pair[1].as_str()?.to_owned())));
        store = store.with_scope(scope, pairs.collect::<Vec<_>>());
    }
    Ok(store)
}
