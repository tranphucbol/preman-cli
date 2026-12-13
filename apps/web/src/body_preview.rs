//! What the authored text becomes: every `{{token}}` the workspace can resolve, substituted. Port
//! of `BodyPreview.tsx`.
//!
//! The substitution is the engine's, never this pane's (ADR 025): expansion is recursive,
//! cycle-guarded and evaluates a dynamic variable per occurrence, so a second implementation here
//! would eventually show a value a run would not send.

use dioxus::prelude::*;
use protocol::{EngineCall, TextPreview};

use crate::controls::{Banner, BannerPresence, BannerTone};
use crate::editor::{CodeEditor, Unresolved};
use crate::model::body::CodeLanguage;
use crate::session::SessionStore;
use crate::shell::AppearanceStore;
use crate::token_box::session_environment;
use crate::workspace::WorkspaceStore;

pub const UNRESOLVED_MESSAGE: &str = "Some tokens did not resolve. They are left exactly as they are written.";
pub const NO_ENVIRONMENT_LABEL: &str = "no environment";
const RESOLVING_HINT: &str = "Resolving…";
pub const DYNAMIC_NOTE: &str = "Dynamic values are one sample. Every send generates new ones.";
pub const RUNTIME_NOTE: &str =
    "data, local and collection values exist only during a run, so they preview as unresolved.";

/// The token as `interpolate` names it in its own error details.
fn joined(names: &[String]) -> String {
    names
        .iter()
        .map(|name| format!("{{{{{name}}}}}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// One line per kind of failure to resolve, because the two have different answers.
pub fn unresolved_details(preview: &TextPreview, environment: &str) -> Vec<String> {
    let mut lines = Vec::new();
    if !preview.missing.is_empty() {
        lines.push(format!("Not defined in {environment}: {}", joined(&preview.missing)));
    }
    if !preview.unsupported.is_empty() {
        lines.push(format!("Not implemented by preman: {}", joined(&preview.unsupported)));
    }
    lines
}

#[component]
pub fn BodyPreview(
    text: String,
    /// The unresolved half of the same answer, for the editor's linter: an editor whose Preview
    /// was never opened lints nothing, since a warning that costs a round trip must not be
    /// triggered by a keystroke.
    #[props(default)]
    on_resolved: Option<EventHandler<Unresolved>>,
) -> Element {
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let store = use_context::<AppearanceStore>();
    let variant = use_memo(move || (store.preferences)().theme().variant);
    let environment = session_environment(session);
    let at = workspace.tabs.read().active.clone();
    // A catalog push is how a script's writeback reaches this pane; the write counter is how the
    // token box's own write reaches it before the watcher has caught up.
    let revision = std::rc::Rc::as_ptr(&workspace.tree.read()) as usize;
    let writes = (session.variable_writes)();
    let mut preview = use_signal(|| None::<TextPreview>);
    let mut failure = use_signal(|| None::<(String, Vec<String>)>);
    let mut asked = use_signal(|| 0_u32);

    let question = (text, environment.clone(), at, revision, writes);
    use_effect(use_reactive!(|question| {
        let (text, environment, at, _, _) = question;
        asked += 1;
        let mine = *asked.peek();
        spawn(async move {
            let label = environment.clone().unwrap_or_else(|| NO_ENVIRONMENT_LABEL.to_owned());
            let answer = crate::bridge::engine::<TextPreview>(EngineCall::Preview { text, environment, at }).await;
            // An older answer must not be the one that lands.
            if *asked.peek() != mine {
                return;
            }
            match answer {
                Ok(answer) => {
                    if let Some(report) = on_resolved {
                        report.call(Unresolved {
                            names: answer.missing.clone(),
                            environment: label,
                        });
                    }
                    preview.set(Some(answer));
                    failure.set(None);
                }
                Err(error) => failure.set(Some((error.message, error.details))),
            }
        });
    }));

    let label = environment.unwrap_or_else(|| NO_ENVIRONMENT_LABEL.to_owned());
    let details = preview
        .read()
        .as_ref()
        .map(|preview| unresolved_details(preview, &label))
        .unwrap_or_default();
    let doc = use_memo(move || {
        preview
            .read()
            .as_ref()
            .map(|preview| preview.text.clone())
            .unwrap_or_default()
    });
    rsx! {
        div { id: "body-preview", class: "flex min-h-0 flex-1 flex-col",
            BannerPresence {
                shown: failure(),
                render: move |(message, details): (String, Vec<String>)| rsx! { Banner { tone: BannerTone::Danger, message, details } },
            }
            BannerPresence {
                shown: (!details.is_empty()).then_some(details),
                render: move |details: Vec<String>| rsx! { Banner { tone: BannerTone::Warn, message: UNRESOLVED_MESSAGE.to_owned(), details } },
            }
            CodeEditor {
                doc,
                variant,
                language: CodeLanguage::Json,
                read_only: true,
                placeholder: RESOLVING_HINT.to_owned(),
                on_event: |_| {},
            }
            div { class: "shrink-0 border-t border-line px-gutter py-1.5",
                p { class: "text-2xs text-ink-faint", "{DYNAMIC_NOTE}" }
                p { class: "text-2xs text-ink-faint", "{RUNTIME_NOTE}" }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_missing_and_unsupported_names_when_detailed_then_each_kind_has_its_line() {
        let preview = TextPreview {
            text: String::new(),
            missing: vec!["host".into(), "id".into()],
            unsupported: vec!["$randomBankAccountIban".into()],
        };
        assert_eq!(
            unresolved_details(&preview, "LOCAL"),
            vec![
                "Not defined in LOCAL: {{host}}, {{id}}".to_owned(),
                "Not implemented by preman: {{$randomBankAccountIban}}".to_owned(),
            ]
        );
        assert!(
            unresolved_details(
                &TextPreview {
                    missing: Vec::new(),
                    ..preview
                },
                "x"
            )
            .len()
                == 1
        );
    }
}
