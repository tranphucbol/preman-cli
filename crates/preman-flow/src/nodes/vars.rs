//! A block's inserted variables, as Postman writes them on a request and on Evaluate: a config
//! list of `{id, key, kind, value}`, each fed by the port `<prefix><id>` or holding its own value.
//! A `reference` variable reads a path of its packet (empty: the whole packet); any other kind is
//! a literal used when nothing is connected.

use indexmap::IndexMap;
use preman_errors::PremanError;
use serde_json::Value;

use super::{config_entries, entry_str, list_ports};
use crate::engine::{Inputs, NodeCtx, PortDef};
use crate::file::RawNode;
use crate::kind::{EntryModes, PortRole, text};
use crate::path::ValuePath;
use crate::wire::ResolvedInput;

/// A variable of this kind reads a path of its packet; any other takes the packet whole.
pub(crate) const REFERENCE_KIND: &str = "reference";
/// The kind the canvas writes for a variable holding its own value: anything but a reference is
/// one.
pub(crate) const LITERAL_KIND: &str = "string";
pub(crate) const MODE: &str = "kind";
pub(crate) const VALUE: &str = "value";
/// The type Postman writes on every inserted variable.
pub(crate) const VARIABLE_TYPE: &str = "value/reference@2";

/// How the canvas writes a new variable, the same on every block that has them.
pub(crate) const MODES: EntryModes = EntryModes {
    key: text(MODE),
    reference: text(REFERENCE_KIND),
    literal: text(LITERAL_KIND),
    value: text(VALUE),
    entry_type: text(VARIABLE_TYPE),
};

struct Variable {
    port: String,
    key: String,
    /// The path read from the port's packet, for a reference variable.
    path: Option<ValuePath>,
    /// The value when nothing is connected.
    literal: Option<Value>,
}

pub(crate) struct Variables {
    list: Vec<Variable>,
    /// How a miss names one: "request variable", "variable".
    noun: &'static str,
}

fn is_reference(entry: &Value) -> bool {
    entry_str(entry, MODE) == Some(REFERENCE_KIND)
}

impl Variables {
    /// The variables of `node`'s config list `list`, and the input port each reads.
    pub(crate) fn compile(
        node: &RawNode,
        list: &str,
        prefix: &str,
        noun: &'static str,
    ) -> Result<(Vec<PortDef>, Self), PremanError> {
        let ports = list_ports(node, list, prefix, "key", PortRole::Data, is_reference);
        let mut variables = Vec::new();
        for entry in config_entries(node, list) {
            let id = entry_str(entry, "id").unwrap_or_default();
            let key = entry_str(entry, "key").unwrap_or(id).to_owned();
            let reference = is_reference(entry);
            let path = match entry_str(entry, VALUE) {
                Some(path) if reference => Some(ValuePath::parse(path)?),
                _ => None,
            };
            let literal = if reference {
                None
            } else {
                entry.get(VALUE).cloned()
            };
            variables.push(Variable {
                port: format!("{prefix}{id}"),
                key,
                path,
                literal,
            });
        }
        Ok((
            ports,
            Self {
                list: variables,
                noun,
            },
        ))
    }

    /// Each variable's value, and what each wired one read, told before any miss fails the
    /// firing so the reader sees every value the firing found.
    pub(crate) fn resolve(
        &self,
        ctx: &NodeCtx,
        inputs: &Inputs,
    ) -> Result<IndexMap<String, Value>, PremanError> {
        let mut vars = IndexMap::new();
        let mut read = Vec::new();
        let mut first_miss = None;
        for variable in &self.list {
            let value = match (inputs.get(&variable.port), &variable.path) {
                (Some(packet), path) => {
                    let found = match path {
                        Some(path) => path.lookup(packet).cloned(),
                        None => Some(packet.clone()),
                    };
                    let miss = match (&found, path) {
                        (None, Some(path)) => Some(format!(
                            "{} \"{}\": the packet has nothing at \"{}\"",
                            self.noun, variable.key, path.text
                        )),
                        _ => None,
                    };
                    read.push(ResolvedInput {
                        port: variable.port.clone(),
                        name: variable.key.clone(),
                        path: path.as_ref().map(|path| path.text.clone()),
                        value: found.clone().map(|value| ctx.packet_ref(value)),
                        miss: miss.clone(),
                    });
                    match found {
                        Some(value) => value,
                        None => {
                            first_miss = first_miss.or(miss);
                            continue;
                        }
                    }
                }
                (None, _) => match &variable.literal {
                    Some(value) => value.clone(),
                    None => continue,
                },
            };
            vars.insert(variable.key.clone(), value);
        }
        if !read.is_empty() {
            ctx.resolved(read);
        }
        match first_miss {
            Some(miss) => Err(PremanError::new(miss)),
            None => Ok(vars),
        }
    }
}
