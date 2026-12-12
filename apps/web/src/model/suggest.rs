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

/// The most rows a native input's list renders, `MAX_RENDERED` in the island's `completion.ts`.
pub const MAX_SUGGESTIONS: usize = 50;
const CLOSE: &str = "}}";
const OPEN: &str = "{{";
/// `vars/dynamic` decides what a dynamic name is by this prefix, and so does this.
const DYNAMIC_PREFIX: char = '$';
pub const DYNAMIC_DETAIL: &str = "dynamic";

/// The open `{{` a native input's caret is in: what was typed after it and what an accept
/// replaces. Offsets are UTF-16, as `selectionStart` reports them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    /// After the braces and any spaces.
    pub from: usize,
    /// The caret, or up to the `}}` that already closes the token.
    pub to: usize,
    pub typed: String,
    /// `}}` already follows, so an accept writes the name alone.
    pub closed: bool,
    /// Asked for with Ctrl+Space: the generators follow the persisted names.
    pub explicit: bool,
}

/// One row of a native input's list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub label: String,
    pub detail: String,
}

fn byte_at(text: &str, utf16: usize) -> Option<usize> {
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        if units >= utf16 {
            return (units == utf16).then_some(byte);
        }
        units += ch.len_utf16();
    }
    (units == utf16).then_some(text.len())
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// The `{{` the caret is in, if any: the same rule as the island's `OPEN_TOKEN` and
/// `REST_OF_TOKEN`, so a field and an editor open and replace alike. A field holds one line and
/// no JSON, so no quote ends the search for the closing braces.
pub fn query_at(text: &str, caret_utf16: usize, explicit: bool) -> Option<Query> {
    let caret = byte_at(text, caret_utf16)?;
    let before = &text[..caret];
    let open = before.rfind(OPEN)? + OPEN.len();
    let inside = &before[open..];
    if inside.contains(['{', '}']) {
        return None;
    }
    let typed = inside.trim_start();
    let from = caret_utf16 - utf16_len(typed);
    let after = &text[caret..];
    let closing = after
        .find(['{', '}'])
        .filter(|&at| after[at..].starts_with(CLOSE))
        .map(|at| utf16_len(&after[..at]));
    Some(Query {
        from,
        to: caret_utf16 + closing.unwrap_or(0),
        typed: typed.to_owned(),
        closed: closing.is_some(),
        explicit,
    })
}

/// What the list shows for `query`, at most [`MAX_SUGGESTIONS`]: names that start with the typed
/// text before names that only contain it, both case-insensitive. A typed `$` offers only the
/// generators; Ctrl+Space shows them after the persisted names, as the island does.
pub fn rank(names: &VariableNames, query: &Query) -> Vec<Suggestion> {
    let typed = query.typed.to_lowercase();
    let dynamic_only = typed.starts_with(DYNAMIC_PREFIX);
    let persisted = names
        .entries
        .iter()
        .filter(|_| !dynamic_only)
        .map(|entry| (entry.name.as_str(), entry.scope.as_str()));
    let generators = names
        .dynamic
        .iter()
        .filter(|_| dynamic_only || query.explicit)
        .map(|name| (name.as_str(), DYNAMIC_DETAIL));
    let mut starts = Vec::new();
    let mut contains = Vec::new();
    for (name, detail) in persisted.chain(generators) {
        let lower = name.to_lowercase();
        if lower.starts_with(&typed) {
            starts.push((name, detail));
        } else if lower.contains(&typed) {
            contains.push((name, detail));
        }
        if starts.len() >= MAX_SUGGESTIONS {
            break;
        }
    }
    starts
        .into_iter()
        .chain(contains)
        .take(MAX_SUGGESTIONS)
        .map(|(name, detail)| Suggestion {
            label: name.to_owned(),
            detail: detail.to_owned(),
        })
        .collect()
}

/// The text and the caret after accepting `name`: the typed part is replaced, the closing braces
/// written unless they are already there, and the caret put after them.
pub fn accept(text: &str, query: &Query, name: &str) -> (String, usize) {
    let (Some(from), Some(to)) = (byte_at(text, query.from), byte_at(text, query.to)) else {
        return (text.to_owned(), query.to);
    };
    let mut next = String::with_capacity(text.len() + name.len() + CLOSE.len());
    next.push_str(&text[..from]);
    next.push_str(name);
    next.push_str(CLOSE);
    let caret = utf16_len(&next);
    let rest = if query.closed {
        &text[to + CLOSE.len()..]
    } else {
        &text[to..]
    };
    next.push_str(rest);
    (next, caret)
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

    fn names(persisted: &[(&str, &str)], dynamic: &[&str]) -> VariableNames {
        VariableNames {
            entries: persisted
                .iter()
                .map(|(name, scope)| NameEntry {
                    name: (*name).to_owned(),
                    scope: (*scope).to_owned(),
                    layer: String::new(),
                })
                .collect(),
            dynamic: dynamic.iter().map(|name| (*name).to_owned()).collect(),
        }
    }

    fn labels(suggestions: &[Suggestion]) -> Vec<&str> {
        suggestions.iter().map(|suggestion| suggestion.label.as_str()).collect()
    }

    /// The query at the `|` in `marked`, which is taken out of the text.
    fn query(marked: &str, explicit: bool) -> (String, Option<Query>) {
        let caret = marked.find('|').unwrap();
        let text = marked.replacen('|', "", 1);
        let caret = utf16_len(&text[..caret]);
        let query = query_at(&text, caret, explicit);
        (text, query)
    }

    #[test]
    fn given_a_caret_after_double_braces_when_queried_then_the_query_starts_at_the_braces() {
        let (_, found) = query("{{grpc_url}}/{{  gr|", false);
        assert_eq!(
            found,
            Some(Query {
                from: 17,
                to: 19,
                typed: "gr".to_owned(),
                closed: false,
                explicit: false,
            })
        );
    }

    #[test]
    fn given_a_caret_after_closed_braces_when_queried_then_there_is_no_query() {
        assert_eq!(query("{{grpc_url}}|/echo", false).1, None);
        assert_eq!(query("plain| text", true).1, None);
    }

    #[test]
    fn given_text_with_an_emoji_when_queried_then_utf16_offsets_are_honoured() {
        let (text, found) = query("🦀 {{gre|", false);
        let found = found.unwrap();
        assert_eq!((found.from, found.to, found.typed.as_str()), (5, 8, "gre"));
        let (next, caret) = accept(&text, &found, "greeting");
        assert_eq!(next, "🦀 {{greeting}}");
        assert_eq!(caret, utf16_len(&next));
    }

    #[test]
    fn given_a_name_accepted_before_closing_braces_when_applied_then_they_are_not_doubled() {
        let (text, found) = query("{{mo|  }}/echo", false);
        let found = found.unwrap();
        assert!(found.closed);
        let (next, caret) = accept(&text, &found, "mode");
        assert_eq!(next, "{{mode}}/echo");
        assert_eq!(caret, "{{mode}}".len());
    }

    #[test]
    fn given_no_closing_braces_when_applied_then_they_are_written() {
        let (text, found) = query("Bearer {{to|", false);
        let (next, caret) = accept(&text, &found.unwrap(), "token");
        assert_eq!((next.as_str(), caret), ("Bearer {{token}}", 16));
    }

    #[test]
    fn given_a_prefix_when_ranked_then_names_that_start_with_it_come_first() {
        let names = names(
            &[
                ("http_url", "environment"),
                ("trans_id", "globals"),
                ("url_path", "collection"),
            ],
            &[],
        );
        let (_, found) = query("{{URL|", false);
        assert_eq!(labels(&rank(&names, &found.unwrap())), ["url_path", "http_url"]);
    }

    #[test]
    fn given_a_dollar_when_ranked_then_only_generators_are_offered() {
        let names = names(&[("greeting", "environment")], &["$guid", "$timestamp"]);
        let (_, typed) = query("{{$g|", false);
        assert_eq!(labels(&rank(&names, &typed.unwrap())), ["$guid"]);
        let (_, plain) = query("{{|", false);
        assert_eq!(labels(&rank(&names, &plain.unwrap())), ["greeting"]);
        let (_, explicit) = query("{{|", true);
        let all = rank(&names, &explicit.unwrap());
        assert_eq!(labels(&all), ["greeting", "$guid", "$timestamp"]);
        assert_eq!(all[1].detail, DYNAMIC_DETAIL);
    }

    #[test]
    fn given_more_than_the_cap_when_ranked_then_only_the_cap_is_returned() {
        let many: Vec<(String, &str)> = (0..MAX_SUGGESTIONS * 2)
            .map(|at| (format!("name_{at}"), "environment"))
            .collect();
        let borrowed: Vec<(&str, &str)> = many.iter().map(|(name, scope)| (name.as_str(), *scope)).collect();
        let (_, found) = query("{{|", false);
        assert_eq!(rank(&names(&borrowed, &[]), &found.unwrap()).len(), MAX_SUGGESTIONS);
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
