//! `panes/ImportPane.tsx`: a curl or grpcurl command in, a request file out. The engine plans the
//! import (what the file will hold, what it dropped), the reader names it and picks its group,
//! and Import writes it and opens it.

use dioxus::prelude::*;
use protocol::{EngineCall, ImportPlan};

use crate::bridge;
use crate::controls::{Banner, BannerTone, Button, Choice, IconButton, Labelled, Select, Variant};
use crate::editor::{CodeEditor, EditorEvent};
use crate::icons::{self, ICON_SIZE, glyph};
use crate::method::method_class;
use crate::model::body::CodeLanguage;
use crate::model::import::{
    CLOSE_LABEL, DESTINATION_LABEL, DROPPED_TITLE, IMPORT_LABEL, NAME_LABEL, NO_GROUPS_HINT, PANE_TITLE, PASTE_LABEL,
    PASTE_PLACEHOLDER, PLANNING_HINT, Preview, WARNINGS_TITLE, can_import, default_target, import_op, import_targets,
    pasted_command,
};
use crate::session::{Failure, SessionStore};
use crate::shell::{AppearanceStore, FIELD};
use crate::workspace::WorkspaceStore;

const OVERLAY: &str = "scrim-enter fixed inset-0 z-menu bg-black/50";
const CONTENT: &str = "modal-enter fixed left-1/2 top-1/2 z-menu flex max-h-[calc(100vh-6rem)] w-[42rem] max-w-[calc(100vw-2rem)] -translate-x-1/2 -translate-y-1/2 flex-col overflow-hidden rounded-dialog border border-line-strong bg-panel shadow-dialog outline-none";
const BOX: &str = "flex h-44 shrink-0 flex-col border-b border-line";
const DOCUMENT: &str = "flex h-56 shrink-0 flex-col overflow-hidden rounded-sm border border-line";
const NOTE_TITLE: &str = "flex items-center gap-1.5 text-xs font-medium text-warn";
const NOTE_LIST: &str = "mt-1 flex flex-col gap-0.5 pl-5 text-xs text-ink-dim";
const EDITOR_FILL: &str = "min-h-0 flex-1";

#[component]
pub fn ImportPane() -> Element {
    let session = use_context::<SessionStore>();
    let ask = (session.import)();
    let Some(ask) = ask else {
        return rsx! {};
    };
    // Mounted only while open, so a reopen is a fresh box that reads the clipboard again.
    rsx! {
        for parent_id in std::iter::once(ask.parent_id) {
            ImportFlow { key: "{parent_id:?}", parent_id }
        }
    }
}

#[component]
fn ImportFlow(parent_id: Option<String>) -> Element {
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let appearance = use_context::<AppearanceStore>();
    let variant = use_memo(move || (appearance.preferences)().theme().variant);
    let mut import = session.import;

    let mut text = use_signal(String::new);
    let mut preview = use_signal(|| Preview::Empty);
    let mut name = use_signal(String::new);
    let mut failure = use_signal(|| None::<Failure>);
    let mut importing = use_signal(|| false);
    let mut focus = use_signal(|| 0_u32);
    let targets = import_targets(&workspace.tree.read().nodes);
    let initial_target = {
        let selected = workspace.selected.peek().clone();
        default_target(&targets, parent_id.as_deref(), selected.as_deref())
    };
    let mut target = use_signal(|| initial_target);
    // Which paste the preview belongs to: two pastes in quick succession can answer out of order.
    let mut asked = use_signal(String::new);

    let mut plan = move |pasted: String| {
        // The press on Import blurs the box, which commits again: the same text is not re-planned.
        if *asked.peek() == pasted {
            return;
        }
        asked.set(pasted.clone());
        if pasted.trim().is_empty() {
            preview.set(Preview::Empty);
            return;
        }
        preview.set(Preview::Planning);
        let parent = Some(target.peek().clone()).filter(|target| !target.is_empty());
        spawn(async move {
            let answer = bridge::engine::<ImportPlan>(EngineCall::PlanImport {
                text: pasted.clone(),
                format: None,
                parent_id: parent,
            })
            .await;
            if *asked.peek() != pasted {
                return;
            }
            match answer {
                Ok(plan) => {
                    name.set(plan.name.clone());
                    preview.set(Preview::Planned(Box::new(plan)));
                }
                Err(error) => preview.set(Preview::Rejected {
                    message: error.message,
                    details: error.details,
                }),
            }
        });
    };

    // Read the clipboard once, on open, and keep it only if it is a command.
    use_hook(move || {
        spawn(async move {
            if let Ok(clipboard) = bridge::read_clipboard().await {
                let command = pasted_command(&clipboard);
                if !command.is_empty() {
                    text.set(command.clone());
                    plan(command);
                }
            }
            // The box takes the focus, not the first button: the dialog is there to receive Cmd+V.
            focus += 1;
        });
    });

    let paste = move |_| {
        spawn(async move {
            if let Ok(clipboard) = bridge::read_clipboard().await {
                let clipboard = clipboard.trim().to_owned();
                text.set(clipboard.clone());
                plan(clipboard);
            }
        });
    };

    let run_import = move |_| {
        let Preview::Planned(planned) = preview.peek().clone() else {
            return;
        };
        let op = import_op(&planned, &target.peek(), &name.peek());
        importing.set(true);
        failure.set(None);
        spawn(async move {
            let refused = session.mutate_checked(workspace, op, true).await;
            importing.set(false);
            match refused {
                Some(message) => failure.set(Some(Failure {
                    message,
                    details: Vec::new(),
                    source: None,
                    request: None,
                })),
                None => import.set(None),
            }
        });
    };

    let busy = importing();
    let mut dismiss = move || {
        if !*importing.peek() {
            import.set(None);
        }
    };
    let current = preview();
    let allowed = can_import(&current, &target(), busy);
    rsx! {
        div { class: OVERLAY, onclick: move |_| dismiss() }
        div {
            id: "import-pane",
            role: "dialog",
            "aria-modal": "true",
            "aria-label": PANE_TITLE,
            class: CONTENT,
            onkeydown: move |event: KeyboardEvent| {
                if event.key() == Key::Escape && !event.data().is_composing() {
                    event.stop_propagation();
                    dismiss();
                }
            },
            div { class: "flex h-tab shrink-0 items-center gap-1 border-b border-line px-gutter",
                h2 { class: "text-sm font-medium text-ink", {PANE_TITLE} }
                div { class: "flex-1" }
                IconButton { id: "import-paste", label: PASTE_LABEL, disabled: busy, onclick: paste,
                    {glyph(icons::PASTE, ICON_SIZE, "")}
                }
                IconButton { id: "import-close", label: CLOSE_LABEL, disabled: busy, onclick: move |_| dismiss(),
                    {glyph(icons::CLOSE, ICON_SIZE, "")}
                }
            }
            if let Some(current) = failure() {
                div { id: "import-failure", class: "contents",
                    Banner { tone: BannerTone::Danger, message: current.message, details: current.details }
                }
            }
            div { id: "import-text", class: BOX,
                CodeEditor {
                    doc: text,
                    variant,
                    language: CodeLanguage::Text,
                    gutter: false,
                    placeholder: PASTE_PLACEHOLDER,
                    focus_requests: focus,
                    on_event: move |event| {
                        if let EditorEvent::Commit { doc } = event {
                            text.set(doc.clone());
                            plan(doc);
                        }
                    },
                    class: EDITOR_FILL,
                }
            }
            if targets.is_empty() {
                p { id: "import-no-groups", class: "p-gutter text-xs text-ink-faint", {NO_GROUPS_HINT} }
            } else {
                div { class: "min-h-0 flex-1 overflow-auto",
                    match current.clone() {
                        Preview::Rejected { message, details } => rsx! {
                            div { id: "import-rejected", class: "p-gutter",
                                p { class: "flex items-start gap-1.5 text-xs leading-relaxed text-danger", aria_live: "polite",
                                    {glyph(icons::WARNING_FILL, ICON_SIZE, "mt-0.5 shrink-0")}
                                    "{message}"
                                }
                                if !details.is_empty() {
                                    ul { class: NOTE_LIST,
                                        for detail in details {
                                            li { key: "{detail}", "{detail}" }
                                        }
                                    }
                                }
                            }
                        },
                        Preview::Planned(planned) => rsx! {
                            Planned {
                                plan: *planned,
                                name: name(),
                                on_name: move |next| name.set(next),
                                target: target(),
                                targets: targets.iter().map(|option| Choice::new(option.id.clone(), option.label.clone())).collect::<Vec<_>>(),
                                on_target: move |next| target.set(next),
                            }
                        },
                        Preview::Empty | Preview::Planning => rsx! {},
                    }
                }
            }
            div { class: "flex h-bar shrink-0 items-center gap-3 border-t border-line px-gutter",
                p { id: "import-summary", class: "flex min-w-0 flex-1 items-baseline gap-2 text-xs", aria_live: "polite",
                    match &current {
                        Preview::Planning => rsx! { span { class: "text-ink-faint", {PLANNING_HINT} } },
                        Preview::Planned(planned) => {
                            let label = planned.label();
                            let verb = (planned.kind != protocol::RequestKind::GrpcRequest).then_some(label.as_str());
                            rsx! {
                                span { class: "shrink-0 font-mono font-medium {method_class(verb)}", "{label}" }
                                span { class: "truncate font-mono text-ink-dim", "{planned.target()}" }
                            }
                        }
                        _ => rsx! {},
                    }
                }
                Button { id: "import-submit", variant: Variant::Primary, disabled: !allowed, onclick: run_import, {IMPORT_LABEL} }
            }
        }
    }
}

#[component]
fn Planned(
    plan: ImportPlan,
    name: String,
    on_name: EventHandler<String>,
    target: String,
    targets: Vec<Choice>,
    on_target: EventHandler<String>,
) -> Element {
    let appearance = use_context::<AppearanceStore>();
    let variant = use_memo(move || (appearance.preferences)().theme().variant);
    rsx! {
        div { id: "import-plan", class: "flex flex-col gap-4 p-gutter",
            div { class: "grid grid-cols-2 gap-3",
                Labelled { label: NAME_LABEL, id: "import-name",
                    // Keyed on the plan's name: a new plan starts the field over.
                    for initial in std::iter::once(plan.name.clone()) {
                        input {
                            key: "{initial}",
                            id: "import-name",
                            class: FIELD,
                            r#type: "text",
                            spellcheck: "false",
                            autocomplete: "off",
                            initial_value: "{name}",
                            onblur: move |event| {
                                if let Some(value) = crate::dom::event_value(&event) {
                                    on_name.call(value);
                                }
                            },
                            oninput: move |event| on_name.call(event.value()),
                        }
                    }
                }
                Labelled { label: DESTINATION_LABEL, id: "import-destination",
                    Select {
                        id: "import-destination",
                        label: DESTINATION_LABEL,
                        value: target,
                        choices: targets,
                        full: true,
                        on_change: move |next| on_target.call(next),
                    }
                }
            }
            if !plan.dropped.is_empty() {
                div { id: "import-dropped",
                    p { class: NOTE_TITLE, {glyph(icons::WARNING, ICON_SIZE, "")} {DROPPED_TITLE} }
                    ul { class: NOTE_LIST,
                        for item in plan.dropped.iter() {
                            li { key: "{item.flag}",
                                span { class: "font-mono", "{item.flag}" }
                                " — {item.reason}"
                            }
                        }
                    }
                }
            }
            if !plan.warnings.is_empty() {
                div { id: "import-warnings",
                    p { class: NOTE_TITLE, {glyph(icons::WARNING, ICON_SIZE, "")} {WARNINGS_TITLE} }
                    ul { class: NOTE_LIST,
                        for warning in plan.warnings.iter() {
                            li { key: "{warning}", "{warning}" }
                        }
                    }
                }
            }
            div { id: "import-contents", class: DOCUMENT, "data-contents": "{plan.contents}",
                CodeEditor {
                    doc: plan.contents.clone(),
                    variant,
                    language: CodeLanguage::Yaml,
                    read_only: true,
                    gutter: false,
                    on_event: move |_| {},
                    class: EDITOR_FILL,
                }
            }
        }
    }
}
