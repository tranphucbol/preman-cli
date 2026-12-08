//! A block's inserted variables, as Postman writes them on a request and on Evaluate: a config
//! list of `{id, key, kind, value}`, each fed by the port `<prefix><id>` or holding its own value.
//! A `reference` variable reads a path of its packet (empty: the whole packet); a
//! `global-reference` reads one of the flow's configurations; any other kind is a literal used
//! when nothing is connected, a `number` one read as a number.

use indexmap::IndexMap;
use preman_errors::PremanError;
use serde_json::Value;

use super::get_configuration::{configuration_id, configuration_value};
use super::{config_entries, entry_str, list_ports};
use crate::engine::{Configuration, Inputs, NodeCtx, PortDef, WorkspaceView};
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
/// The kind Postman writes on a variable that reads a configuration, `@global/<id>`.
const CONFIGURATION_KIND: &str = "global-reference";
const NUMBER_KIND: &str = "number";
const BOOLEAN_KIND: &str = "boolean";
const NULL_KIND: &str = "null";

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
    literal: Option<Literal>,
}

enum Literal {
    Value(Value),
    Configuration(Configuration),
}

/// An entry's own value, by its kind: Postman keeps a number as text.
fn literal(
    entry: &Value,
    ws: &WorkspaceView<'_>,
    key: &str,
) -> Result<Option<Literal>, PremanError> {
    let value = entry.get(VALUE);
    Ok(match entry_str(entry, MODE) {
        Some(CONFIGURATION_KIND) => {
            let reference = value.and_then(Value::as_str).unwrap_or_default();
            let id = configuration_id(reference);
            let configuration = ws.configuration(id).ok_or_else(|| {
                PremanError::new(format!(
                    "variable \"{key}\" reads configuration {id}, which this flow does not define"
                ))
            })?;
            Some(Literal::Configuration(configuration))
        }
        Some(NUMBER_KIND) => value.map(|value| match value {
            Value::String(text) => Literal::Value(
                text.trim()
                    .parse::<i64>()
                    .map(Value::from)
                    .or_else(|_| text.trim().parse::<f64>().map(Value::from))
                    .unwrap_or_else(|_| value.clone()),
            ),
            other => Literal::Value(other.clone()),
        }),
        Some(BOOLEAN_KIND) => value.map(|value| match value {
            Value::String(text) => Literal::Value(Value::Bool(text.trim() == "true")),
            other => Literal::Value(other.clone()),
        }),
        Some(NULL_KIND) => Some(Literal::Value(Value::Null)),
        // Postman lists every variable a request uses, each `{kind: null, value: null}` until
        // something sets it: such an entry holds nothing, so the environment's value stands.
        None if value.is_none_or(Value::is_null) => None,
        _ => value.cloned().map(Literal::Value),
    })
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
        ws: &WorkspaceView<'_>,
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
                literal(entry, ws, &key)?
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
        Ok(self.resolve_entries(ctx, inputs)?.into_iter().collect())
    }

    /// A variable the config list does not have, read whole from `port` when a wire feeds it and
    /// otherwise left to the environment.
    pub(crate) fn imply(&mut self, port: String, key: &str) {
        self.list.push(Variable {
            port,
            key: key.to_owned(),
            path: None,
            literal: None,
        });
    }

    /// The keys, in the config list's order.
    pub(crate) fn keys(&self) -> impl Iterator<Item = &str> {
        self.list.iter().map(|variable| variable.key.as_str())
    }

    /// [`Variables::resolve`], each entry kept in order even when two share a key: a List's.
    pub(crate) fn resolve_entries(
        &self,
        ctx: &NodeCtx,
        inputs: &Inputs,
    ) -> Result<Vec<(String, Value)>, PremanError> {
        let mut vars = Vec::new();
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
                    Some(Literal::Value(value)) => value.clone(),
                    Some(Literal::Configuration(configuration)) => {
                        configuration_value(ctx, configuration)?
                    }
                    None => continue,
                },
            };
            vars.push((variable.key.clone(), value));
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
