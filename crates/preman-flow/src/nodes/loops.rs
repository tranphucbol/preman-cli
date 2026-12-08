//! What For and Repeat share.

use serde_json::Value;

use crate::kind::{PortRole, PortSpec, ValueShape, text};

pub(crate) const START: &str = "start";

/// Starts the loop when something is wired to it: the loop then waits for it as well.
pub(crate) const START_PORT: PortSpec = PortSpec {
    id: text(START),
    label: text("Start"),
    role: PortRole::Trigger,
    required: false,
    shape: ValueShape::Any,
};

/// How an error names a value that is not what a loop wanted.
pub(crate) fn kind_of(value: &Value) -> String {
    match value {
        Value::Null => "nothing".to_owned(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number.to_string(),
        Value::String(_) => "text".to_owned(),
        Value::Array(_) => "a list".to_owned(),
        Value::Object(_) => "an object".to_owned(),
    }
}
