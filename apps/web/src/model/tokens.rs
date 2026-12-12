//! Where the `{{token}}`s are in a piece of text, which one an offset is inside, and what the
//! workspace knows about the name found there. Port of `model/tokens.ts`.
//!
//! Offsets are UTF-16 code units, the unit `selectionStart` and CodeMirror report: both callers
//! arrive with such a number and no geometry, so "which token did the user mean" stays a function
//! of a string and an integer.
//!
//! The pattern is the wire's name-extracting one, `\{\{\s*([^{}]+?)\s*\}\}`, matched by hand: a
//! box that opens on a name needs the name, so `{{}}` is not a token here.

use protocol::{VariableLayer, VariableScope, VariableView};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenSpan {
    /// The name inside the braces, trimmed the way the engine trims it.
    pub name: String,
    /// Offset of the opening brace.
    pub from: usize,
    /// Offset just past the closing brace.
    pub to: usize,
}

const OPEN: &str = "{{";
const CLOSE: &str = "}}";
/// `vars/dynamic` decides what a dynamic name is by this prefix, and so does this.
const DYNAMIC_PREFIX: char = '$';

/// Whether `text` is worth looking at properly: a value with no `{` cannot hold a token.
pub fn could_have_tokens(text: &str) -> bool {
    text.contains('{')
}

fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// The match the pattern makes at byte `at`, which starts with `{{`: the whole token's byte length
/// and the name as the group captures it.
fn match_at(text: &str, at: usize) -> Option<(usize, &str)> {
    let inner_start = at + OPEN.len();
    let rest = &text[inner_start..];
    let run = rest.find(['{', '}']).unwrap_or(rest.len());
    let inner = &rest[..run];
    if inner.is_empty() || !rest[run..].starts_with(CLOSE) {
        return None;
    }
    // `\s*` before the group is greedy but must leave the group one character; the lazy group and
    // the trailing `\s*` then give back every trailing space.
    let leading = inner.len() - inner.trim_start().len();
    let name = if leading == inner.len() {
        let last = inner.chars().last().map_or(0, char::len_utf8);
        &inner[inner.len() - last..]
    } else {
        inner[leading..].trim_end()
    };
    Some((OPEN.len() + run + CLOSE.len(), name))
}

/// Every token in `text`, in order.
pub fn find_tokens(text: &str) -> Vec<TokenSpan> {
    if !could_have_tokens(text) {
        return Vec::new();
    }
    let mut found = Vec::new();
    let mut at = 0;
    let mut units = 0;
    while let Some(next) = text[at..].find(OPEN) {
        units += utf16_len(&text[at..at + next]);
        at += next;
        match match_at(text, at) {
            Some((length, name)) => {
                let width = utf16_len(&text[at..at + length]);
                if !name.trim().is_empty() {
                    found.push(TokenSpan {
                        name: name.to_owned(),
                        from: units,
                        to: units + width,
                    });
                }
                at += length;
                units += width;
            }
            None => {
                at += 1;
                units += 1;
            }
        }
    }
    found
}

/// The token `offset` falls inside, braces included at both ends: a caret just after `}}` is one
/// the user put there by clicking the token's last character.
pub fn token_at(text: &str, offset: usize) -> Option<TokenSpan> {
    find_tokens(text)
        .into_iter()
        .find(|token| offset >= token.from && offset <= token.to)
}

/// What a box opened on a name has to say, as a closed set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokenState {
    /// A `{{$name}}`: generated per occurrence at send time, so there is nothing to store.
    Dynamic,
    /// Won by a layer preman writes: the editable case.
    Writable {
        value: String,
        scope: VariableScope,
        /// The environment's or the collection's name, or `globals`.
        label: String,
        shadows: Vec<String>,
    },
    /// Won by a layer the engine marked unwritable.
    ReadOnly { value: String, file: String },
    /// Defined nowhere: the layers the box offers to add the key to, the one that would win first.
    Absent { targets: Vec<Target> },
}

/// A layer a new key can be added to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub scope: VariableScope,
    pub label: String,
}

/// One writable layer as the box's layer picker lists it, with what it holds for the name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    pub target: Target,
    pub value: Option<String>,
}

fn writable_scope(scope: &str) -> Option<VariableScope> {
    match scope {
        "environment" => Some(VariableScope::Environment),
        "collection" => Some(VariableScope::Collection),
        "globals" => Some(VariableScope::Globals),
        _ => None,
    }
}

/// A layer's value as text: the files hold strings, and anything else is shown as written.
pub fn layer_value(layer: &VariableLayer, key: &str) -> Option<String> {
    layer.values.get(key).map(|value| match value {
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    })
}

/// Every layer preman writes, with what each holds for `name`. Postman's Add to lists the
/// environment, then the collection, then globals: the order in which a value put there would
/// win, which is the reverse of the view's.
pub fn slots(view: &VariableView, name: &str) -> Vec<Slot> {
    view.layers
        .iter()
        .rev()
        .filter(|layer| layer.writable)
        .filter_map(|layer| {
            writable_scope(&layer.scope).map(|scope| Slot {
                target: Target {
                    scope,
                    label: layer.label.clone(),
                },
                value: layer_value(layer, name),
            })
        })
        .collect()
}

/// Which [`TokenState`] a name is in. Reads the binding's own `scope` and `shadowed`, so which
/// layer wins stays the engine's answer.
pub fn token_state(view: &VariableView, name: &str) -> TokenState {
    if name.starts_with(DYNAMIC_PREFIX) {
        return TokenState::Dynamic;
    }
    let Some(binding) = view.bindings.iter().find(|binding| binding.key == name) else {
        let targets = slots(view, name).into_iter().map(|slot| slot.target).collect();
        return TokenState::Absent { targets };
    };
    let layer = view.layers.iter().find(|layer| layer.scope == binding.scope);
    if let Some(layer) = layer
        && layer.writable
        && let Some(scope) = writable_scope(&layer.scope)
    {
        return TokenState::Writable {
            value: binding.value.clone(),
            scope,
            label: layer.label.clone(),
            shadows: binding.shadowed.clone(),
        };
    }
    TokenState::ReadOnly {
        value: binding.value.clone(),
        file: layer.map(|layer| layer.file.clone()).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use protocol::VariableBinding;

    use super::*;

    fn names(text: &str) -> Vec<(String, usize, usize)> {
        find_tokens(text)
            .into_iter()
            .map(|token| (token.name, token.from, token.to))
            .collect()
    }

    #[test]
    fn given_text_when_scanned_then_tokens_match_the_wire_pattern() {
        assert_eq!(
            names("{{url}}/a/{{ id }}"),
            vec![("url".into(), 0, 7), ("id".into(), 10, 18)]
        );
        assert!(names("{{}} {{ }} plain").is_empty());
        assert_eq!(names("{{{a}}"), vec![("a".into(), 1, 6)]);
        assert!(names("{{a}b}}").is_empty());
        assert!(names("{{open").is_empty());
        assert_eq!(names("é{{x}}"), vec![("x".into(), 1, 6)]);
        assert_eq!(names("😀{{x}}"), vec![("x".into(), 2, 7)]);
        assert_eq!(names("{{$guid}}"), vec![("$guid".into(), 0, 9)]);
    }

    #[test]
    fn given_an_offset_when_hit_tested_then_both_braces_count() {
        let text = "a {{host}} b";
        assert_eq!(token_at(text, 2).map(|token| token.name), Some("host".into()));
        assert_eq!(token_at(text, 10).map(|token| token.name), Some("host".into()));
        assert_eq!(token_at(text, 1), None);
        assert_eq!(token_at(text, 11), None);
    }

    fn layer(scope: &str, label: &str, writable: bool) -> VariableLayer {
        VariableLayer {
            scope: scope.into(),
            label: label.into(),
            file: format!("{label}.yaml"),
            writable,
            values: serde_json::Map::new(),
        }
    }

    fn binding(key: &str, scope: &str, shadowed: &[&str]) -> VariableBinding {
        VariableBinding {
            key: key.into(),
            value: "v".into(),
            scope: scope.into(),
            shadowed: shadowed.iter().map(|scope| (*scope).to_owned()).collect(),
        }
    }

    fn target(scope: VariableScope, label: &str) -> Target {
        Target {
            scope,
            label: label.into(),
        }
    }

    #[test]
    fn given_a_view_when_a_name_is_looked_up_then_each_state_is_told_apart() {
        let view = VariableView {
            environment: Some("LOCAL".into()),
            layers: vec![layer("globals", "globals", false), layer("environment", "LOCAL", true)],
            bindings: vec![
                binding("host", "environment", &["globals"]),
                binding("g", "globals", &[]),
            ],
        };
        assert_eq!(token_state(&view, "$guid"), TokenState::Dynamic);
        assert_eq!(
            token_state(&view, "host"),
            TokenState::Writable {
                value: "v".into(),
                scope: VariableScope::Environment,
                label: "LOCAL".into(),
                shadows: vec!["globals".into()],
            }
        );
        assert_eq!(
            token_state(&view, "g"),
            TokenState::ReadOnly {
                value: "v".into(),
                file: "globals.yaml".into()
            }
        );
        assert_eq!(
            token_state(&view, "nope"),
            TokenState::Absent {
                targets: vec![target(VariableScope::Environment, "LOCAL")]
            }
        );
    }

    #[test]
    fn given_a_name_defined_nowhere_when_looked_up_then_every_writable_layer_is_offered_winner_first() {
        let view = VariableView {
            environment: Some("LOCAL".into()),
            layers: vec![
                layer("globals", "globals", true),
                layer("collection", "Graph", true),
                layer("environment", "LOCAL", true),
            ],
            bindings: vec![binding("g", "globals", &[])],
        };
        assert_eq!(
            token_state(&view, "nope"),
            TokenState::Absent {
                targets: vec![
                    target(VariableScope::Environment, "LOCAL"),
                    target(VariableScope::Collection, "Graph"),
                    target(VariableScope::Globals, "globals"),
                ]
            }
        );
        assert_eq!(
            token_state(&view, "g"),
            TokenState::Writable {
                value: "v".into(),
                scope: VariableScope::Globals,
                label: "globals".into(),
                shadows: Vec::new(),
            }
        );
        let bare = VariableView {
            environment: None,
            layers: vec![layer("globals", "globals", true)],
            bindings: Vec::new(),
        };
        assert_eq!(
            token_state(&bare, "nope"),
            TokenState::Absent {
                targets: vec![target(VariableScope::Globals, "globals")]
            }
        );
    }

    #[test]
    fn given_a_name_in_two_layers_when_slotted_then_each_writable_layer_says_what_it_holds() {
        let mut globals = layer("globals", "globals", true);
        globals.values.insert("host".into(), "g.example".into());
        let mut environment = layer("environment", "LOCAL", true);
        environment.values.insert("host".into(), "e.example".into());
        environment.values.insert("port".into(), serde_json::json!(8080));
        let view = VariableView {
            environment: Some("LOCAL".into()),
            layers: vec![
                globals,
                layer("collection", "Graph", true),
                environment,
                layer("data", "rows", false),
            ],
            bindings: Vec::new(),
        };
        let held =
            |name: &str| -> Vec<Option<String>> { slots(&view, name).into_iter().map(|slot| slot.value).collect() };
        assert_eq!(
            slots(&view, "host")
                .into_iter()
                .map(|slot| slot.target)
                .collect::<Vec<_>>(),
            vec![
                target(VariableScope::Environment, "LOCAL"),
                target(VariableScope::Collection, "Graph"),
                target(VariableScope::Globals, "globals"),
            ]
        );
        assert_eq!(
            held("host"),
            vec![Some("e.example".into()), None, Some("g.example".into())]
        );
        assert_eq!(held("port"), vec![Some("8080".into()), None, None]);
    }
}
