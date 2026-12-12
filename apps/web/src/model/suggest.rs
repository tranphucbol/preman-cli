//! What the completion lists offer (record 121): the engine's variable names with the scope that
//! wins, never their values. Pure, so the shape a list is built from is tested on the host.

use std::rc::Rc;

use protocol::VariableView;
use serde::Serialize;

use super::headers::{HEADER_NAMES, header_values};

/// One name a `{{token}}` may use, as the island's `VariablesMessage` reads it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NameEntry {
    pub name: String,
    /// The scope whose value the token resolves to.
    pub scope: String,
    /// That layer's label: the environment's or collection's name, or the globals label.
    pub layer: String,
    /// The scopes that also hold the name under the winner: `pm.globals.get('…')` reads a global
    /// an environment shadows, so a script's list by layer still offers it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shadowed: Vec<String>,
}

/// The names a list offers, shared by every editor that asked: cloning is two pointer copies.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VariableNames {
    pub entries: Rc<[NameEntry]>,
    /// Every generator, `$` included.
    pub dynamic: Rc<[String]>,
}

/// Which protocol a script's request speaks: its pm members differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ScriptProtocol {
    Http,
    Grpc,
}

/// Which side of the call a script runs on: `pm.response` exists only after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ScriptPhase {
    Before,
    After,
}

/// Where a script runs, as the island's `ScriptContext` reads it; an absent part offers every
/// member rather than guessing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ScriptContext {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protocol: Option<ScriptProtocol>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phase: Option<ScriptPhase>,
}

impl ScriptContext {
    pub fn new(grpc: bool, phase: Option<ScriptPhase>) -> Self {
        Self {
            protocol: Some(if grpc {
                ScriptProtocol::Grpc
            } else {
                ScriptProtocol::Http
            }),
            phase,
        }
    }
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
    /// The whole text is the query, as in a header's key cell: an accept replaces all of it.
    pub whole: bool,
}

/// What a native input's list offers. Variables wherever a token is legal; a header's key cell
/// offers names, and a known header's value cell offers its short list until `{{` is typed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Offer {
    #[default]
    Variables,
    /// The names already in the grid are left out: a header is rarely sent twice.
    HeaderNames {
        present: Rc<[String]>,
    },
    HeaderValues {
        values: &'static [&'static str],
    },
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
        whole: false,
    })
}

fn whole_query(text: &str, explicit: bool) -> Query {
    Query {
        from: 0,
        to: utf16_len(text),
        typed: text.trim_start().to_owned(),
        closed: false,
        explicit,
        whole: true,
    }
}

/// Why a native input asks its list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// A key changed the text or moved the caret.
    Typed,
    /// Ctrl+Space.
    Explicit,
    /// The input took focus, before any key.
    Focus,
}

/// The query `offer` asks at the caret. A `{{` always means variables. Otherwise a key cell asks
/// once something is typed, and a value cell also on focus, so its short list shows before a key
/// is pressed. A focus never opens a token's list: a click into a token is for its box.
pub fn query_for(offer: &Offer, text: &str, caret_utf16: usize, ask: Ask) -> Option<Query> {
    let explicit = ask == Ask::Explicit;
    let token = query_at(text, caret_utf16, explicit);
    let typed = !text.trim().is_empty();
    match (offer, ask) {
        (Offer::HeaderValues { .. }, Ask::Focus) => token.is_none().then(|| whole_query(text, false)),
        (_, Ask::Focus) => None,
        (Offer::Variables, _) => token,
        (Offer::HeaderNames { .. }, _) => (explicit || typed).then(|| whole_query(text, explicit)),
        (Offer::HeaderValues { .. }, _) => token.or_else(|| (explicit || typed).then(|| whole_query(text, explicit))),
    }
}

/// What a header grid's key cell at `at` offers: the names the other rows do not already send.
/// `None` is the row being added, beside every row.
pub fn header_names_besides(keys: &[&str], at: Option<usize>) -> Offer {
    Offer::HeaderNames {
        present: keys
            .iter()
            .enumerate()
            .filter(|(other, key)| Some(*other) != at && !key.trim().is_empty())
            .map(|(_, key)| (*key).to_owned())
            .collect(),
    }
}

/// What a value cell offers: in a header grid its header's short list, and variables after `{{`;
/// any other value cell, and a header without a list, only variables.
pub fn value_offer(headers: bool, key: &str) -> Offer {
    let values = if headers { header_values(key) } else { &[] };
    if values.is_empty() {
        Offer::Variables
    } else {
        Offer::HeaderValues { values }
    }
}

/// `words` that start with the typed text, case-insensitive, an exact match first. A list whose
/// only row is what is already typed is no list: it closes, so Enter reaches the field.
fn rank_words<'a>(words: impl Iterator<Item = &'a str>, query: &Query) -> Vec<Suggestion> {
    let typed = query.typed.to_lowercase();
    let mut exact = Vec::new();
    let mut starts = Vec::new();
    for word in words {
        let lower = word.to_lowercase();
        if lower == typed {
            exact.push(word);
        } else if lower.starts_with(&typed) {
            starts.push(word);
        }
    }
    if starts.is_empty() && exact.len() == 1 {
        return Vec::new();
    }
    exact
        .into_iter()
        .chain(starts)
        .take(MAX_SUGGESTIONS)
        .map(|word| Suggestion {
            label: word.to_owned(),
            detail: String::new(),
        })
        .collect()
}

/// The rows `offer` shows for `query`: variable names inside a token, the offer's words for the
/// whole text.
pub fn suggestions(offer: &Offer, names: Option<&VariableNames>, query: &Query) -> Vec<Suggestion> {
    if !query.whole {
        return names.map(|names| rank(names, query)).unwrap_or_default();
    }
    match offer {
        Offer::Variables => Vec::new(),
        Offer::HeaderNames { present } => rank_words(
            HEADER_NAMES
                .iter()
                .copied()
                .filter(|name| !present.iter().any(|key| key.trim().eq_ignore_ascii_case(name))),
            query,
        ),
        Offer::HeaderValues { values } => rank_words(values.iter().copied(), query),
    }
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
/// written unless they are already there, and the caret put after them. A whole query is replaced
/// by the name.
pub fn accept(text: &str, query: &Query, name: &str) -> (String, usize) {
    if query.whole {
        return (name.to_owned(), utf16_len(name));
    }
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
            shadowed: binding.shadowed.clone(),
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
                shadowed: vec!["globals".to_owned()],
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
                    shadowed: Vec::new(),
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
                whole: false,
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

    fn header_names(present: &[&str]) -> Offer {
        header_names_besides(present, None)
    }

    /// The rows `offer` shows at the `|` in `marked`.
    fn offered(offer: &Offer, marked: &str, ask: Ask) -> Vec<Suggestion> {
        let caret = marked.find('|').unwrap();
        let text = marked.replacen('|', "", 1);
        let names = names(&[("token", "environment")], &[]);
        query_for(offer, &text, utf16_len(&text[..caret]), ask)
            .map(|query| suggestions(offer, Some(&names), &query))
            .unwrap_or_default()
    }

    #[test]
    fn given_a_header_already_in_the_grid_when_names_are_ranked_then_it_is_left_out() {
        let rows = offered(&header_names(&["content-type"]), "Cont|", Ask::Typed);
        assert!(!labels(&rows).contains(&"Content-Type"), "{rows:?}");
        assert!(labels(&rows).contains(&"Content-Length"));
    }

    #[test]
    fn given_a_key_cell_when_its_names_are_listed_then_its_own_key_and_blank_rows_are_not_present() {
        let keys = ["Accept", " ", "Content-Type"];
        assert_eq!(
            header_names_besides(&keys, Some(0)),
            Offer::HeaderNames {
                present: Rc::from(["Content-Type".to_owned()])
            }
        );
        let Offer::HeaderNames { present } = header_names_besides(&keys, None) else {
            panic!("a key cell offers names");
        };
        assert_eq!(&*present, ["Accept", "Content-Type"]);
    }

    #[test]
    fn given_a_value_cell_when_its_offer_is_read_then_only_a_known_header_in_a_header_grid_has_a_list() {
        assert!(matches!(value_offer(true, "content-type"), Offer::HeaderValues { .. }));
        assert_eq!(value_offer(true, "x-trace"), Offer::Variables);
        assert_eq!(value_offer(false, "content-type"), Offer::Variables);
    }

    #[test]
    fn given_a_variables_field_when_asked_then_only_braces_open_a_list() {
        assert_eq!(
            labels(&offered(&Offer::Variables, "Bearer {{to|", Ask::Typed)),
            ["token"]
        );
        assert!(offered(&Offer::Variables, "plain|", Ask::Explicit).is_empty());
    }

    #[test]
    fn given_an_empty_key_cell_when_focused_then_no_names_are_offered() {
        assert!(offered(&header_names(&[]), "|", Ask::Focus).is_empty());
    }

    #[test]
    fn given_an_empty_value_cell_when_focused_then_its_whole_list_is_offered() {
        let offer = Offer::HeaderValues {
            values: &["application/json", "text/plain"],
        };
        assert_eq!(
            labels(&offered(&offer, "|", Ask::Focus)),
            ["application/json", "text/plain"]
        );
        assert!(offered(&offer, "|", Ask::Typed).is_empty());
        assert_eq!(labels(&offered(&offer, "TEXT|", Ask::Typed)), ["text/plain"]);
    }

    #[test]
    fn given_a_caret_in_a_token_when_a_cell_is_focused_then_no_list_opens() {
        let offer = Offer::HeaderValues {
            values: &["Bearer ", "Basic "],
        };
        assert!(offered(&offer, "Bearer {{to|ken}}", Ask::Focus).is_empty());
        assert!(offered(&Offer::Variables, "{{to|ken}}", Ask::Focus).is_empty());
    }

    #[test]
    fn given_braces_in_a_value_cell_when_typed_then_variables_are_offered() {
        let offer = Offer::HeaderValues {
            values: &["Bearer ", "Basic "],
        };
        assert_eq!(labels(&offered(&offer, "Bearer {{to|", Ask::Typed)), ["token"]);
    }

    #[test]
    fn given_a_whole_query_when_accepted_then_the_text_is_replaced() {
        let query = query_for(&header_names(&[]), "  cont", 6, Ask::Typed).unwrap();
        assert_eq!(
            accept("  cont", &query, "Content-Type"),
            ("Content-Type".to_owned(), 12)
        );
    }

    #[test]
    fn given_a_name_typed_in_full_when_ranked_then_the_list_closes() {
        assert!(offered(&header_names(&[]), "user-agent|", Ask::Typed).is_empty());
        // A full name another one extends still lists both, the exact one first.
        assert_eq!(
            labels(&offered(&header_names(&[]), "accept|", Ask::Typed))[..2],
            ["Accept", "Accept-Charset"]
        );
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

    #[test]
    fn given_a_shadowed_name_when_serialised_then_the_layers_under_the_winner_travel_with_it() {
        let view = VariableView {
            environment: Some("LOCAL".to_owned()),
            layers: vec![
                layer("globals", "globals", &["greeting", "global_only"]),
                layer("environment", "LOCAL", &["greeting"]),
            ],
            bindings: vec![
                binding("global_only", "globals", &[]),
                binding("greeting", "environment", &["globals"]),
            ],
        };
        let names = variable_names(&view, Rc::from(Vec::new()));
        assert_eq!(
            serde_json::to_string(&*names.entries).unwrap(),
            r#"[{"name":"global_only","scope":"globals","layer":"globals"},{"name":"greeting","scope":"environment","layer":"LOCAL","shadowed":["globals"]}]"#
        );
    }
}
