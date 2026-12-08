//! Every node kind preman runs. Adding one is a file here and a line in [`KINDS`]; nothing else
//! in the engine, the wire or the protocol names a type id (decision 6).

mod bool_;
mod collect;
mod condition;
mod create_variable;
mod data;
mod date;
mod date_time;
mod delay;
mod evaluate;
mod for_;
mod get_configuration;
mod get_variable;
mod if_;
mod list;
mod loops;
mod module;
mod mustache;
mod now;
mod null;
mod number;
mod or;
mod output;
mod portal;
mod record;
mod repeat;
mod request;
mod script;
mod select;
mod start;
mod string;
mod template;
pub mod validate;
mod vars;

use serde_json::Value;

use crate::engine::PortDef;
use crate::file::RawNode;
use crate::kind::{KindDescriptor, NodeKind, PortRole};

pub static KINDS: &[&dyn NodeKind] = &[
    &request::Request,
    &portal::In,
    &evaluate::Evaluate,
    &if_::If,
    &condition::Condition,
    &validate::Validate,
    &delay::Delay,
    &or::Or,
    &repeat::Repeat,
    &for_::For,
    &collect::Collect,
    &string::Text,
    &bool_::Bool,
    &number::Number,
    &null::Null,
    &select::Select,
    &now::Now,
    &date::Date,
    &date_time::DateTime,
    &list::List,
    &record::Record,
    &create_variable::CreateVariable,
    &get_variable::GetVariable,
    &template::Template,
    &get_configuration::GetConfiguration,
    &start::Start,
    &output::Output,
    &output::Viewer,
    &module::Module,
];

/// Every kind's descriptor, in palette order: what the page and `preman flow kinds` show.
#[must_use]
pub fn kinds() -> Vec<&'static KindDescriptor> {
    KINDS.iter().map(|kind| kind.descriptor()).collect()
}

/// The entries of the config list `list` that carry an `id`.
pub(crate) fn config_entries<'a>(node: &'a RawNode, list: &str) -> impl Iterator<Item = &'a Value> {
    node.config()
        .get(list)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|entry| entry_str(entry, "id").is_some())
}

/// A string member of a config entry, when present and not empty.
pub(crate) fn entry_str<'a>(entry: &'a Value, key: &str) -> Option<&'a str> {
    entry
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}

/// One port per entry of `list`: `<prefix><id>`, labelled by the entry's `label` key, else its id.
pub(crate) fn list_ports(
    node: &RawNode,
    list: &str,
    prefix: &str,
    label: &str,
    role: PortRole,
    required: impl Fn(&Value) -> bool,
) -> Vec<PortDef> {
    config_entries(node, list)
        .map(|entry| {
            let id = entry_str(entry, "id").unwrap_or_default();
            PortDef::new(
                format!("{prefix}{id}"),
                entry_str(entry, label).unwrap_or(id),
                role,
                required(entry),
            )
        })
        .collect()
}

/// A packet as a request variable or a viewer line: strings bare, anything else as JSON.
pub(crate) fn as_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}
