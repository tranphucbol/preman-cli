//! The command aside: the active request as the curl or grpcurl line that does the same thing.
//! Port of `panes/CommandPane.tsx`.
//!
//! The engine plans the command (`plan-command`, core's `copySelection`) from the tab's draft and
//! the chosen environment, so what is copied is what Send would send, unsaved edits included. A
//! command has no `{{token}}` left in it, which is why the environment is part of the question.

use dioxus::prelude::*;
use futures_util::FutureExt;
use protocol::{CommandPlan, EngineCall, RequestDraft};

use crate::controls::{CopyButton, CopyRead, IconButton};
use crate::editor::CodeEditor;
use crate::icons::{self, ICON_SIZE, glyph};
use crate::model::body::CodeLanguage;
use crate::model::command::{
    CLOSE_LABEL, COPY_LABEL, NOT_EXPRESSED_TITLE, PLANNING_TITLE, Preview, REVEALED_TITLE, WARNINGS_TITLE,
    dialect_title, draft_of, has_notes, revealed_label, revealed_order,
};
use crate::session::SessionStore;
use crate::shell::AppearanceStore;
use crate::workspace::WorkspaceStore;

/// How long a keystroke has to be the last one before the engine is asked again: live enough to
/// read as live, long enough that holding a key down is one round trip rather than thirty.
const REPLAN_MS: u32 = 150;
const SECTION_HEADING: &str = "flex items-center gap-2 text-2xs font-medium tracking-wide text-warn uppercase";
const SECTION_LIST: &str = "mt-1 flex flex-col gap-0.5 text-2xs text-ink-dim";
/// The command takes the column and the notes what is left, bounded: notes sized to their content
/// could squeeze the command, the one thing the panel exists for, down to two lines.
const COMMAND_CLASS: &str = "flex min-h-0 flex-1 flex-col select-text";
const NOTES_CLASS: &str = "max-h-64 shrink-0 overflow-auto border-t border-line";
/// `template.ts`'s `TOKEN_COLOR`: a revealed name is painted as the token it was.
const TOKEN_STYLE: &str = "color: var(--syntax-template)";

#[component]
pub fn CommandPane(node_id: String, on_dismiss: EventHandler<()>) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let store = use_context::<AppearanceStore>();
    let variant = use_memo(move || (store.preferences)().theme().variant);
    let mut preview = use_signal(|| Preview::Planning);
    let mut asked = use_signal(|| 0_u32);
    let draft: Option<RequestDraft> = workspace.tabs.read().get(&node_id).and_then(draft_of);
    let environment = (session.environment)();

    let question = (node_id.clone(), environment, draft);
    use_effect(use_reactive!(|question| {
        let (node_id, environment, draft) = question;
        asked += 1;
        let mine = *asked.peek();
        spawn(async move {
            crate::dom::sleep(REPLAN_MS).await;
            if *asked.peek() != mine {
                return;
            }
            let call = EngineCall::PlanCommand {
                node_id,
                environment,
                draft,
            };
            let answer = crate::bridge::engine::<CommandPlan>(call).await;
            if *asked.peek() != mine {
                return;
            }
            preview.set(match answer {
                Ok(plan) => Preview::Planned(plan),
                Err(error) => Preview::Rejected {
                    message: error.message,
                    details: error.details,
                },
            });
        });
    }));

    let shown = preview();
    let title = match &shown {
        Preview::Planned(plan) => dialect_title(plan.format),
        _ => PLANNING_TITLE,
    };
    let command = match &shown {
        Preview::Planned(plan) => Some(plan.command.clone()),
        _ => None,
    };
    let read: CopyRead = Callback::new(move |()| {
        let command = command.clone();
        async move { command }.boxed_local()
    });
    let refusal = (!matches!(shown, Preview::Planned(_))).then(|| COPY_LABEL.to_owned());

    rsx! {
        div { id: "command-pane", class: "flex h-full min-h-0 flex-col border-l border-line bg-panel",
            div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-2",
                span { id: "command-title", class: "text-2xs tracking-wide text-ink-dim uppercase", "{title}" }
                div { class: "flex-1" }
                CopyButton { label: COPY_LABEL, read, refusal }
                IconButton { id: "command-close", label: CLOSE_LABEL, onclick: move |_| on_dismiss.call(()), {glyph(icons::CLOSE, ICON_SIZE, "")} }
            }
            match shown {
                Preview::Rejected { message, details } => rsx! {
                    div { id: "command-rejected", class: "min-h-0 flex-1 overflow-auto p-gutter",
                        p { class: "flex items-start gap-2 text-xs leading-relaxed text-danger", "aria-live": "polite",
                            {glyph(icons::WARNING_FILL, ICON_SIZE, "mt-0.5 shrink-0")}
                            "{message}"
                        }
                        if !details.is_empty() {
                            ul { class: "mt-2 flex flex-col gap-0.5 text-2xs text-ink-dim",
                                for detail in details {
                                    li { key: "{detail}", "{detail}" }
                                }
                            }
                        }
                    }
                },
                Preview::Planning => rsx! {
                    CodeEditor {
                        doc: String::new(),
                        variant,
                        language: CodeLanguage::Shell,
                        read_only: true,
                        gutter: false,
                        on_event: move |_| {},
                        class: COMMAND_CLASS,
                    }
                },
                Preview::Planned(plan) => rsx! {
                    div { id: "command-text", class: "contents", "data-command": "{plan.command}",
                        CodeEditor {
                            doc: plan.command.clone(),
                            variant,
                            language: CodeLanguage::Shell,
                            read_only: true,
                            gutter: false,
                            on_event: move |_| {},
                            class: COMMAND_CLASS,
                        }
                    }
                    if has_notes(&plan) {
                        div { class: NOTES_CLASS,
                            Notes { plan: plan.clone() }
                        }
                    }
                },
            }
        }
    }
}

fn heading(title: &str) -> Element {
    rsx! {
        h3 { class: SECTION_HEADING,
            {glyph(icons::WARNING_FILL, ICON_SIZE, "")}
            "{title}"
        }
    }
}

/// What the command leaves out, what it carries in cleartext, and anything else core warned of.
#[component]
fn Notes(plan: CommandPlan) -> Element {
    rsx! {
        div { id: "command-notes", class: "flex flex-col gap-3 p-gutter",
            if !plan.unexpressed.is_empty() {
                section {
                    {heading(NOT_EXPRESSED_TITLE)}
                    ul { class: SECTION_LIST,
                        for entry in plan.unexpressed.iter() {
                            li { key: "{entry.field}",
                                span { class: "font-mono", "{entry.field}" }
                                " — {entry.reason}"
                            }
                        }
                    }
                }
            }
            if !plan.revealed.is_empty() {
                section {
                    {heading(REVEALED_TITLE)}
                    ul { class: SECTION_LIST,
                        for entry in revealed_order(&plan.revealed) {
                            li { key: "{entry.scope}:{entry.name}", class: "flex items-center gap-2",
                                span { class: "font-mono", style: TOKEN_STYLE, "{entry.name}" }
                                span { class: "text-ink-faint", "{revealed_label(entry)}" }
                            }
                        }
                    }
                }
            }
            if !plan.warnings.is_empty() {
                section {
                    {heading(WARNINGS_TITLE)}
                    ul { class: SECTION_LIST,
                        for warning in plan.warnings.iter() {
                            li { key: "{warning}", "{warning}" }
                        }
                    }
                }
            }
        }
    }
}
