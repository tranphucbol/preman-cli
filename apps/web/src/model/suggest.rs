//! What the completion lists offer (record 117): the engine's variable names with the scope that
//! wins, never their values. Pure, so the shape a list is built from is tested on the host.

use std::rc::Rc;

use protocol::VariableView;
use serde::Serialize;

/// One name a `{{token}}` may use, as the island's `VariablesMessage` reads it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NameEntry {
    pub name: String,
    /// The scope whose value the token resolves to.
    pub scope: String,
    /// That layer's label: the environment's or collection's name, or the globals label.
    pub layer: String,
}

/// The names a list offers, shared by every editor that asked: cloning is two pointer copies.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VariableNames {
    pub entries: Rc<[NameEntry]>,
    /// Every generator, `$` included.
    pub dynamic: Rc<[String]>,
}

/// One entry per binding, in the engine's order, labelled by the layer that wins: the engine
/// already resolved shadowing, so a name two layers carry is listed once.
pub fn variable_names(view: &VariableView, dynamic: Rc<[String]>) -> VariableNames {
    let entries = view
        .bindings
        .iter()
        .map(|binding| NameEntry {
            name: binding.key.clone(),
            scope: binding.scope.clone(),
            layer: view
                .layers
                .iter()
                .rev()
                .find(|layer| layer.scope == binding.scope)
                .map(|layer| layer.label.clone())
                .unwrap_or_default(),
        })
        .collect();
    VariableNames { entries, dynamic }
}

#[cfg(test)]
mod tests {
    use protocol::{VariableBinding, VariableLayer};

    use super::*;

    fn layer(scope: &str, label: &str, keys: &[&str]) -> VariableLayer {
        VariableLayer {
            scope: scope.to_owned(),
            label: label.to_owned(),
            file: String::new(),
            writable: scope != "globals",
            values: keys
                .iter()
                .map(|key| ((*key).to_owned(), serde_json::Value::String("secret".to_owned())))
                .collect(),
        }
    }

    fn binding(key: &str, scope: &str, shadowed: &[&str]) -> VariableBinding {
        VariableBinding {
            key: key.to_owned(),
            value: "secret".to_owned(),
            scope: scope.to_owned(),
            shadowed: shadowed.iter().map(|scope| (*scope).to_owned()).collect(),
        }
    }

    #[test]
    fn given_a_name_in_two_layers_when_listed_then_it_appears_once_with_the_binding_scope() {
        let view = VariableView {
            environment: Some("LOCAL".to_owned()),
            layers: vec![
                layer("globals", "globals", &["greeting", "global_only"]),
                layer("environment", "LOCAL", &["greeting", "mode"]),
            ],
            bindings: vec![
                binding("global_only", "globals", &[]),
                binding("greeting", "environment", &["globals"]),
                binding("mode", "environment", &[]),
            ],
        };
        let names = variable_names(&view, Rc::from(vec!["$guid".to_owned()]));
        let greeting: Vec<&NameEntry> = names.entries.iter().filter(|entry| entry.name == "greeting").collect();
        assert_eq!(
            greeting,
            vec![&NameEntry {
                name: "greeting".to_owned(),
                scope: "environment".to_owned(),
                layer: "LOCAL".to_owned(),
            }]
        );
        assert_eq!(names.entries.len(), 3);
        assert_eq!(&*names.dynamic, ["$guid".to_owned()]);
    }

    #[test]
    fn given_no_environment_when_listed_then_only_globals_and_collection_names_appear() {
        let view = VariableView {
            environment: None,
            layers: vec![
                layer("globals", "globals", &["greeting"]),
                layer("collection", "Echo", &["base"]),
            ],
            bindings: vec![binding("base", "collection", &[]), binding("greeting", "globals", &[])],
        };
        let names = variable_names(&view, Rc::from(Vec::new()));
        let scopes: Vec<(&str, &str)> = names
            .entries
            .iter()
            .map(|entry| (entry.name.as_str(), entry.scope.as_str()))
            .collect();
        assert_eq!(scopes, [("base", "collection"), ("greeting", "globals")]);
    }

    #[test]
    fn given_names_when_serialised_then_no_value_is_in_them() {
        let view = VariableView {
            environment: None,
            layers: vec![layer("globals", "globals", &["greeting"])],
            bindings: vec![binding("greeting", "globals", &[])],
        };
        let names = variable_names(&view, Rc::from(Vec::new()));
        let text = serde_json::to_string(&*names.entries).unwrap();
        assert!(!text.contains("secret"), "{text}");
    }
}
