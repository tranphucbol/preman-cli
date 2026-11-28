//! Where the `{{token}}`s are in a piece of text, which one an offset is inside, and what the
//! workspace knows about the name found there. Port of `model/tokens.ts`.
//!
//! Offsets are UTF-16 code units, the unit `selectionStart` and CodeMirror report: both callers
//! arrive with such a number and no geometry, so "which token did the user mean" stays a function
//! of a string and an integer.
//!
//! The pattern is the wire's name-extracting one, `\{\{\s*([^{}]+?)\s*\}\}`, matched by hand: a
//! box that opens on a name needs the name, so `{{}}` is not a token here.

use protocol::{VariableScope, VariableView};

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
    /// No environment is chosen and the tab has no collection: no writable layer to put it in.
    NoEnvironment,
    /// Won by the chosen environment or the tab's collection: the editable case.
    Writable {
        value: String,
        scope: VariableScope,
        /// The environment's or the collection's name.
        label: String,
        shadows: Vec<String>,
    },
    /// Defined in globals and nowhere else.
    ReadOnly { value: String, file: String },
    /// Defined nowhere; the layer named is the one the box offers to append the key to.
    Absent { scope: VariableScope, label: String },
}

fn writable_scope(scope: &str) -> Option<VariableScope> {
    match scope {
        "environment" => Some(VariableScope::Environment),
        "collection" => Some(VariableScope::Collection),
        _ => None,
    }
}

/// Which [`TokenState`] a name is in. Reads the binding's own `scope` and `shadowed`, so which
/// layer wins stays the engine's answer.
pub fn token_state(view: &VariableView, name: &str) -> TokenState {
    if name.starts_with(DYNAMIC_PREFIX) {
        return TokenState::Dynamic;
    }
    let Some(binding) = view.bindings.iter().find(|binding| binding.key == name) else {
        let into = view
            .layers
            .iter()
            .find(|layer| layer.writable && layer.scope == "environment")
            .or_else(|| view.layers.iter().find(|layer| layer.writable));
        return match into.and_then(|layer| writable_scope(&layer.scope).map(|scope| (scope, layer))) {
            Some((scope, layer)) => TokenState::Absent {
                scope,
                label: layer.label.clone(),
            },
            None => TokenState::NoEnvironment,
        };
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
    use protocol::{VariableBinding, VariableLayer};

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

    #[test]
    fn given_a_view_when_a_name_is_looked_up_then_each_state_is_told_apart() {
        let view = VariableView {
            environment: Some("LOCAL".into()),
            layers: vec![layer("globals", "Globals", false), layer("environment", "LOCAL", true)],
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
                file: "Globals.yaml".into()
            }
        );
        assert_eq!(
            token_state(&view, "nope"),
            TokenState::Absent {
                scope: VariableScope::Environment,
                label: "LOCAL".into()
            }
        );
        let bare = VariableView {
            environment: None,
            layers: vec![layer("globals", "Globals", false)],
            bindings: Vec::new(),
        };
        assert_eq!(token_state(&bare, "nope"), TokenState::NoEnvironment);
    }
}
