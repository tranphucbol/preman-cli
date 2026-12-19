//! `packages/cli/src/render/`: how each command's result looks in a terminal, and as `--json`.

pub mod command;
pub mod env;
pub mod flow;
pub mod import;
pub mod lint;
pub mod list;
pub mod migrate;
pub mod outcome;
pub mod protos;
pub mod sql;

use preman_protobuf::json::stringify;
use preman_protobuf::jsval::js_order;
use serde::Serialize;
use serde_json::Value;

const JSON_INDENT: usize = 2;

/// Object keys in the order V8 enumerates them, at every depth.
pub fn js_ordered(value: Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            js_order(map)
                .into_iter()
                .map(|(k, v)| (k, js_ordered(v)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(js_ordered).collect()),
        other => other,
    }
}

/// `JSON.stringify(value, null, 2)`.
pub fn to_json<T: Serialize + ?Sized>(value: &T) -> String {
    let value = serde_json::to_value(value).unwrap_or(Value::Null);
    stringify(&js_ordered(value), JSON_INDENT)
}

/// `JSON.stringify(value, null, 2)` over a value already in JS order.
pub fn value_json(value: &Value) -> String {
    stringify(value, JSON_INDENT)
}
