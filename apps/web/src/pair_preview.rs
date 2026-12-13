//! What a request's params become: each enabled value as the engine resolves it, beside its key as
//! written. The Params sub-tab's Preview.
//!
//! The substitution is the engine's, never this pane's (ADR 025). The pane only finds, in what came
//! back, the `{{name}}` literals the engine itself reported as unresolved.

use dioxus::prelude::*;
use futures_util::FutureExt;
use protocol::{EngineCall, TextPreview};

use crate::body_preview::{DYNAMIC_NOTE, NO_ENVIRONMENT_LABEL, RUNTIME_NOTE, UNRESOLVED_MESSAGE, unresolved_details};
use crate::controls::{Banner, BannerPresence, BannerTone, CopyButton, CopyRead};
use crate::key_value_grid::{GRID_TEMPLATE, HEADER_CELL, counted};
use crate::model::request::Pair;
use crate::session::SessionStore;
use crate::token_box::session_environment;
use crate::workspace::WorkspaceStore;

const DYNAMIC_PREFIX: &str = "{{$";
const NOT_SENT_LABEL: &str = "Not sent";
const RESOLVED_IN_LABEL: &str = "Resolved in";
const ROW_CLASS: &str = "group grid items-center border-b border-line hover:bg-hover";
const CELL_CLASS: &str = "flex h-row min-w-0 items-center px-2";
const VALUE_TEXT_CLASS: &str = "block min-w-0 truncate font-mono text-xs";
const UNRESOLVED_CLASS: &str = "text-warn underline decoration-warn decoration-wavy underline-offset-2";
const COPY_CELL_CLASS: &str =
    "flex h-row items-center justify-center opacity-0 group-hover:opacity-100 focus-within:opacity-100";

/// A run of a resolved value: as it reads, or a token the engine left as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub text: String,
    pub unresolved: bool,
}

/// `text` split at every `{{name}}` literal for the `names` given, and at no other: a token the
/// engine did not report is not this pane's to judge.
pub fn marks(text: &str, names: &[String]) -> Vec<Mark> {
    let literals: Vec<String> = names.iter().map(|name| format!("{{{{{name}}}}}")).collect();
    let mut runs = Vec::new();
    let mut plain = String::new();
    let mut rest = text;
    while !rest.is_empty() {
        let found = literals
            .iter()
            .filter_map(|literal| rest.find(literal.as_str()).map(|at| (at, literal)))
            .min_by_key(|(at, literal)| (*at, std::cmp::Reverse(literal.len())));
        let Some((at, literal)) = found else {
            plain.push_str(rest);
            break;
        };
        plain.push_str(&rest[..at]);
        if !plain.is_empty() {
            runs.push(Mark {
                text: std::mem::take(&mut plain),
                unresolved: false,
            });
        }
        runs.push(Mark {
            text: literal.clone(),
            unresolved: true,
        });
        rest = &rest[at + literal.len()..];
    }
    if !plain.is_empty() {
        runs.push(Mark {
            text: plain,
            unresolved: false,
        });
    }
    runs
}

/// Which footer notes apply: the dynamic one when a value asks for a generated value, the runtime
/// one when a name did not resolve.
pub fn notes(authored: &[String], answers: &[TextPreview]) -> Vec<&'static str> {
    let mut shown = Vec::new();
    if authored.iter().any(|value| value.contains(DYNAMIC_PREFIX)) {
        shown.push(DYNAMIC_NOTE);
    }
    if answers.iter().any(|answer| !answer.missing.is_empty()) {
        shown.push(RUNTIME_NOTE);
    }
    shown
}

/// Every row's unresolved names in one answer, each once, in the order they first appear: what the
/// banner lists.
pub fn merged(answers: &[TextPreview]) -> TextPreview {
    let mut all = TextPreview {
        text: String::new(),
        missing: Vec::new(),
        unsupported: Vec::new(),
    };
    for answer in answers {
        for name in &answer.missing {
            if !all.missing.contains(name) {
                all.missing.push(name.clone());
            }
        }
        for name in &answer.unsupported {
            if !all.unsupported.contains(name) {
                all.unsupported.push(name.clone());
            }
        }
    }
    all
}

#[component]
pub fn ParamsPreview(
    pairs: Vec<Pair>,
    noun: &'static str,
    /// The Edit | Preview switch, at the start of the header bar as in the grid.
    #[props(default)]
    lead: Option<Element>,
) -> Element {
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let environment = session_environment(session);
    let at = workspace.tabs.read().active.clone();
    // The same signals the body's preview follows: a catalog push carries a script's writeback, the
    // write counter the token box's own write.
    let revision = std::rc::Rc::as_ptr(&workspace.tree.read()) as usize;
    let writes = (session.variable_writes)();
    let mut answers = use_signal(|| None::<Vec<TextPreview>>);
    let mut failure = use_signal(|| None::<(String, Vec<String>)>);
    let mut asked = use_signal(|| 0_u32);

    let (sent, held): (Vec<Pair>, Vec<Pair>) = pairs.iter().cloned().partition(|pair| !pair.disabled);
    let authored: Vec<String> = sent.iter().map(|pair| pair.value.clone()).collect();
    let question = (authored.clone(), environment.clone(), at, revision, writes);
    use_effect(use_reactive!(|question| {
        let (texts, environment, at, _, _) = question;
        asked += 1;
        let mine = *asked.peek();
        if texts.is_empty() {
            answers.set(Some(Vec::new()));
            failure.set(None);
            return;
        }
        spawn(async move {
            let answer =
                crate::bridge::engine::<Vec<TextPreview>>(EngineCall::PreviewMany { texts, environment, at }).await;
            // An older answer must not be the one that lands.
            if *asked.peek() != mine {
                return;
            }
            match answer {
                Ok(answer) => {
                    answers.set(Some(answer));
                    failure.set(None);
                }
                Err(error) => failure.set(Some((error.message, error.details))),
            }
        });
    }));

    let label = environment.unwrap_or_else(|| NO_ENVIRONMENT_LABEL.to_owned());
    // Answers for another list are not this list's: until the new one lands, rows read as authored.
    let current = answers().filter(|answers| answers.len() == sent.len());
    let details = current
        .as_ref()
        .map(|answers| unresolved_details(&merged(answers), &label))
        .unwrap_or_default();
    let footer = current
        .as_ref()
        .map(|answers| notes(&authored, answers))
        .unwrap_or_default();
    let count = counted(pairs.len(), noun);
    rsx! {
        div { id: "params-preview", class: "flex min-h-0 flex-1 flex-col",
            div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-gutter",
                {lead}
                span { class: "text-2xs text-ink-dim", "{count}" }
                span { id: "params-preview-environment", class: "ml-auto text-2xs text-ink-faint",
                    "{RESOLVED_IN_LABEL} "
                    span { class: "text-ink-dim", "{label}" }
                }
            }
            BannerPresence {
                shown: failure(),
                render: move |(message, details): (String, Vec<String>)| rsx! { Banner { tone: BannerTone::Danger, message, details } },
            }
            BannerPresence {
                shown: (!details.is_empty()).then_some(details),
                render: move |details: Vec<String>| rsx! { Banner { tone: BannerTone::Warn, message: UNRESOLVED_MESSAGE.to_owned(), details } },
            }
            div { class: "min-h-0 flex-1 overflow-auto",
                div { class: "grid h-row items-center border-b border-line", style: GRID_TEMPLATE, role: "row",
                    span {}
                    span { class: HEADER_CELL, "Key" }
                    span { class: HEADER_CELL, "Value" }
                    span {}
                }
                for (index , pair) in sent.iter().enumerate() {
                    SentRow {
                        key: "{pair.at:?}",
                        name: pair.key.clone(),
                        authored: pair.value.clone(),
                        answer: current.as_ref().and_then(|answers| answers.get(index).cloned()),
                    }
                }
                if !held.is_empty() {
                    div {
                        class: "flex h-row items-center border-b border-line px-gutter text-2xs text-ink-faint",
                        role: "row",
                        "{NOT_SENT_LABEL}"
                    }
                }
                for pair in held.iter() {
                    div {
                        key: "{pair.at:?}",
                        class: ROW_CLASS,
                        style: GRID_TEMPLATE,
                        role: "row",
                        "data-key": "{pair.key}",
                        "data-sent": "false",
                        span {}
                        div { class: CELL_CLASS,
                            span { class: "truncate text-xs text-ink-faint line-through", "{pair.key}" }
                        }
                        div { class: CELL_CLASS, title: "{pair.value}",
                            span { class: "{VALUE_TEXT_CLASS} text-ink-faint", "{pair.value}" }
                        }
                        span {}
                    }
                }
            }
            if !footer.is_empty() {
                div { class: "shrink-0 border-t border-line px-gutter py-1.5",
                    for note in footer {
                        p { key: "{note}", class: "text-2xs text-ink-faint", "{note}" }
                    }
                }
            }
        }
    }
}

/// One enabled pair: its value as the engine resolved it, or as authored while the answer is out.
#[component]
fn SentRow(name: String, authored: String, answer: Option<TextPreview>) -> Element {
    let resolved = answer.as_ref().map(|answer| answer.text.clone());
    let copied = resolved.clone().unwrap_or_else(|| authored.clone());
    let read: CopyRead = use_callback(move |()| {
        let text = copied.clone();
        async move { Some(text) }.boxed_local()
    });
    let runs = answer.as_ref().map(|answer| {
        let mut names = answer.missing.clone();
        names.extend(answer.unsupported.iter().cloned());
        marks(&answer.text, &names)
    });
    let shown = resolved.clone().unwrap_or_else(|| authored.clone());
    rsx! {
        div {
            class: ROW_CLASS,
            style: GRID_TEMPLATE,
            role: "row",
            "data-key": "{name}",
            "data-sent": "true",
            "data-resolved": resolved.clone(),
            span {}
            div { class: CELL_CLASS,
                span { class: "truncate text-xs text-ink", "{name}" }
            }
            div { class: CELL_CLASS, title: "{shown}",
                match runs {
                    Some(runs) => rsx! {
                        span { class: "{VALUE_TEXT_CLASS} text-ink",
                            for (index , run) in runs.into_iter().enumerate() {
                                if run.unresolved {
                                    span { key: "{index}", class: UNRESOLVED_CLASS, "data-unresolved": "true", "{run.text}" }
                                } else {
                                    span { key: "{index}", "{run.text}" }
                                }
                            }
                        }
                    },
                    None => rsx! {
                        span { class: "{VALUE_TEXT_CLASS} text-ink-faint", "{authored}" }
                    },
                }
            }
            div { class: COPY_CELL_CLASS,
                CopyButton { label: format!("Copy {name}"), read }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> Mark {
        Mark {
            text: text.to_owned(),
            unresolved: false,
        }
    }

    fn token(text: &str) -> Mark {
        Mark {
            text: text.to_owned(),
            unresolved: true,
        }
    }

    fn preview(missing: &[&str], unsupported: &[&str]) -> TextPreview {
        TextPreview {
            text: String::new(),
            missing: missing.iter().map(|name| (*name).to_owned()).collect(),
            unsupported: unsupported.iter().map(|name| (*name).to_owned()).collect(),
        }
    }

    #[test]
    fn given_a_reported_name_when_marked_then_only_its_literal_is_unresolved() {
        assert_eq!(
            marks("hello {{nope}} {{kept}}", &["nope".to_owned()]),
            vec![plain("hello "), token("{{nope}}"), plain(" {{kept}}")]
        );
    }

    #[test]
    fn given_a_name_twice_when_marked_then_both_occurrences_are_marked() {
        assert_eq!(
            marks("{{a}}-{{b}}-{{a}}", &["a".to_owned(), "b".to_owned()]),
            vec![token("{{a}}"), plain("-"), token("{{b}}"), plain("-"), token("{{a}}")]
        );
    }

    #[test]
    fn given_no_names_when_marked_then_the_text_is_one_plain_run() {
        assert_eq!(marks("a {{b}} c", &[]), vec![plain("a {{b}} c")]);
        assert_eq!(marks("", &["x".to_owned()]), Vec::<Mark>::new());
    }

    #[test]
    fn given_a_dynamic_token_when_noted_then_the_dynamic_note_shows() {
        let authored = ["{{$guid}}".to_owned(), "plain".to_owned()];
        assert_eq!(notes(&authored, &[preview(&[], &[])]), vec![DYNAMIC_NOTE]);
    }

    #[test]
    fn given_nothing_missing_when_noted_then_the_runtime_note_is_absent() {
        let authored = ["{{host}}".to_owned()];
        assert!(notes(&authored, &[preview(&[], &[])]).is_empty());
        assert_eq!(notes(&authored, &[preview(&["host"], &[])]), vec![RUNTIME_NOTE]);
    }

    #[test]
    fn given_rows_sharing_a_name_when_merged_then_each_name_is_listed_once_in_order() {
        let all = merged(&[preview(&["b", "a"], &[]), preview(&["a", "c"], &["$x"])]);
        assert_eq!(all.missing, ["b", "a", "c"]);
        assert_eq!(all.unsupported, ["$x"]);
    }
}
