//! `panes/MigratePane.tsx`: Postman migration from the window. The shell lists what Postman
//! Desktop can see, asks for an empty directory, and migrates into it while reporting progress;
//! the window then opens what it wrote.

use dioxus::prelude::*;
use protocol::{CloudWorkspace, CloudWorkspaceList, MigrateOutcome, MigrateResult, MigrationProgress};

use crate::bridge;
use crate::controls::{Button, Progress, Variant};
use crate::icons::{self, ICON_SIZE, glyph};
use crate::model::migration::{count_lines, phase_message, progress_detail, rate_limit_notice};
use crate::session::SessionStore;

const OVERLAY: &str = "scrim-enter fixed inset-0 z-menu bg-black/50";
const CONTENT: &str = "modal-enter fixed left-1/2 top-1/4 z-menu w-[32rem] max-w-[calc(100vw-2rem)] -translate-x-1/2 -translate-y-1/2 rounded-dialog border border-line-strong bg-panel p-4 shadow-dialog outline-none";
const ROW: &str = "flex h-row cursor-default items-center gap-2 rounded-sm px-2 text-xs text-ink select-none has-[:focus-visible]:ring-1 has-[:focus-visible]:ring-accent";
const WORKSPACE_GROUP: &str = "migrate-workspace";

const TITLE: &str = "Migrate from Postman";
const LISTING: &str = "Asking Postman Desktop what it can see…";
const WORKING: &str = "Migrating. This can take a minute on a large workspace.";
const NOTHING_TO_MIGRATE: &str = "This Postman account has no cloud workspaces.";
const PREREQUISITE: &str = "Postman Desktop has to be running and signed in.";
const SKIPPED_TITLE: &str = "Not migrated";

/// The last progress report the shell sent, written by the one listener `App` holds for the
/// page's life: a listener per opening would never be taken back.
#[derive(Clone, Copy)]
pub struct MigrationFeed(pub Signal<Option<MigrationProgress>>);

/// Where the pane is in the one sequence it runs.
#[derive(Clone, Debug, PartialEq)]
enum Stage {
    Listing,
    Choosing(Vec<CloudWorkspace>),
    /// Carries the list, so a dismissed destination dialog goes back to the choice.
    Working(Vec<CloudWorkspace>),
    Done(MigrateOutcome),
    Failed {
        message: String,
        details: Vec<String>,
    },
}

#[component]
pub fn MigratePane() -> Element {
    let session = use_context::<SessionStore>();
    let mut open = session.migrate;
    if !open() {
        return rsx! {};
    }
    // Unmounted while shut, so every opening is a fresh flow that asks Postman again.
    rsx! {
        MigrateFlow { on_dismiss: move |()| open.set(false) }
    }
}

#[component]
fn MigrateFlow(on_dismiss: EventHandler<()>) -> Element {
    let mut stage = use_signal(|| Stage::Listing);
    let feed = use_context::<MigrationFeed>();
    use_future(move || async move {
        let listed = bridge::list_postman_workspaces().await;
        stage.set(match listed {
            Ok(CloudWorkspaceList::Listed { workspaces }) => Stage::Choosing(workspaces),
            Ok(CloudWorkspaceList::Failed { message, details }) => Stage::Failed { message, details },
            Err(error) => Stage::Failed {
                message: error.message,
                details: error.details,
            },
        });
    });
    let migrate = move |workspace_id: String| {
        let Stage::Choosing(workspaces) = stage.peek().clone() else {
            return;
        };
        let mut progress = feed.0;
        progress.set(None);
        stage.set(Stage::Working(workspaces.clone()));
        spawn(async move {
            let result = bridge::migrate_postman_workspace(&workspace_id).await;
            match result {
                Ok(MigrateResult::Migrated { outcome }) => {
                    let root = outcome.root.clone();
                    stage.set(Stage::Done(outcome));
                    if let Err(error) = bridge::open_workspace(&root).await {
                        web_sys::console::warn_1(&format!("migrated workspace not opened: {}", error.message).into());
                    }
                }
                // A dismissed destination dialog is not a failure: back to the choice, unsaid.
                Ok(MigrateResult::Cancelled) => stage.set(Stage::Choosing(workspaces)),
                Ok(MigrateResult::Failed { message, details }) => stage.set(Stage::Failed { message, details }),
                Err(error) => stage.set(Stage::Failed {
                    message: error.message,
                    details: error.details,
                }),
            }
        });
    };
    let working = matches!(*stage.read(), Stage::Working(_));
    let dismiss = move || {
        if !matches!(*stage.peek(), Stage::Working(_)) {
            on_dismiss.call(());
        }
    };
    let body = match stage() {
        Stage::Listing => rsx! { Waiting { message: LISTING } },
        Stage::Working(_) => rsx! { Waiting { message: WORKING, progress: (feed.0)() } },
        Stage::Failed { message, details } => rsx! { Failed { message, details, on_dismiss } },
        Stage::Done(outcome) => rsx! { Report { outcome, on_dismiss } },
        Stage::Choosing(workspaces) => rsx! { Choice { workspaces, on_migrate: migrate, on_dismiss } },
    };
    rsx! {
        div { class: OVERLAY, onclick: move |_| dismiss() }
        div {
            id: "migrate-pane",
            role: "dialog",
            "aria-modal": "true",
            "aria-label": TITLE,
            "aria-busy": working.then_some("true"),
            tabindex: "-1",
            class: CONTENT,
            onmounted: move |event| {
                spawn(async move {
                    let _ = event.set_focus(true).await;
                });
            },
            onkeydown: move |event: KeyboardEvent| {
                if event.key() == Key::Escape {
                    event.stop_propagation();
                    dismiss();
                }
            },
            h2 { class: "mb-3 text-sm font-medium text-ink", {TITLE} }
            {body}
        }
    }
}

#[component]
fn Waiting(message: &'static str, #[props(default)] progress: Option<MigrationProgress>) -> Element {
    let said = progress
        .as_ref()
        .map_or(message, |progress| phase_message(&progress.phase, message));
    let (done, total) = progress
        .as_ref()
        .map_or((0, None), |progress| (progress.done, progress.total));
    rsx! {
        div {
            p { id: "migrate-message", class: "text-xs leading-relaxed text-ink-dim", aria_live: "polite", "{said}" }
            Progress { done, total, label: said.to_owned(), class: "mt-3" }
            if let Some(progress) = &progress {
                p { id: "migrate-detail", class: "mt-1.5 text-2xs text-ink-faint tabular-nums", aria_hidden: "true",
                    {progress_detail(progress)}
                }
            }
            if let Some(notice) = progress.as_ref().and_then(rate_limit_notice) {
                p { id: "migrate-rate-limited", class: "mt-2 flex items-start gap-2 text-2xs leading-relaxed text-warn", role: "status",
                    {glyph(icons::WARNING, ICON_SIZE, "mt-0.5 shrink-0")}
                    span { "{notice}" }
                }
            }
        }
    }
}

#[component]
fn Choice(workspaces: Vec<CloudWorkspace>, on_migrate: EventHandler<String>, on_dismiss: EventHandler<()>) -> Element {
    let mut chosen = use_signal(|| {
        workspaces
            .first()
            .map(|workspace| workspace.id.clone())
            .unwrap_or_default()
    });
    if workspaces.is_empty() {
        return rsx! {
            p { class: "text-xs leading-relaxed text-ink-dim", {NOTHING_TO_MIGRATE} }
            div { class: "mt-4 flex justify-end",
                Button { variant: Variant::Neutral, onclick: move |_| on_dismiss.call(()), "Close" }
            }
        };
    }
    rsx! {
        p { class: "mb-3 text-xs leading-relaxed text-ink-dim", {PREREQUISITE} }
        div { role: "radiogroup", aria_label: "Workspace", class: "flex max-h-64 flex-col gap-px overflow-y-auto",
            for workspace in workspaces {
                {
                    let checked = chosen() == workspace.id;
                    let id = workspace.id.clone();
                    rsx! {
                        label {
                            key: "{workspace.id}",
                            class: if checked { "{ROW} bg-selected" } else { "{ROW} hover:bg-hover" },
                            "data-workspace-id": "{workspace.id}",
                            input {
                                r#type: "radio",
                                name: WORKSPACE_GROUP,
                                value: "{workspace.id}",
                                checked,
                                class: "sr-only",
                                onchange: move |_| chosen.set(id.clone()),
                            }
                            span { class: "truncate", "{workspace.name}" }
                            if let Some(kind) = &workspace.kind {
                                span { class: "text-2xs text-ink-faint", "{kind}" }
                            }
                            if checked {
                                {glyph(icons::CHECK, ICON_SIZE, "ml-auto text-accent")}
                            }
                        }
                    }
                }
            }
        }
        div { class: "mt-4 flex justify-end gap-2",
            Button { variant: Variant::Neutral, onclick: move |_| on_dismiss.call(()), "Cancel" }
            Button {
                id: "migrate-choose",
                variant: Variant::Primary,
                onclick: move |_| on_migrate.call(chosen.peek().clone()),
                "Choose destination…"
            }
        }
    }
}

#[component]
fn Failed(message: String, details: Vec<String>, on_dismiss: EventHandler<()>) -> Element {
    rsx! {
        p { id: "migrate-failure", class: "flex items-start gap-2 text-xs leading-relaxed text-danger", aria_live: "polite",
            {glyph(icons::WARNING_FILL, ICON_SIZE, "mt-0.5 shrink-0")}
            span { "{message}" }
        }
        if !details.is_empty() {
            ul { class: "mt-2 flex flex-col gap-0.5 text-2xs text-ink-dim",
                for detail in details {
                    li { key: "{detail}", class: "whitespace-pre-wrap", "{detail}" }
                }
            }
        }
        div { class: "mt-4 flex justify-end",
            Button { variant: Variant::Neutral, onclick: move |_| on_dismiss.call(()), "Close" }
        }
    }
}

#[component]
fn Report(outcome: MigrateOutcome, on_dismiss: EventHandler<()>) -> Element {
    rsx! {
        p { id: "migrate-report", class: "text-xs leading-relaxed text-ink",
            "Migrated "
            span { class: "font-medium", "{outcome.workspace_name}" }
            " into "
            span { class: "font-mono text-ink-dim", "{outcome.root}" }
        }
        ul { id: "migrate-counts", class: "mt-2 flex flex-col gap-0.5 text-2xs text-ink-dim",
            for line in count_lines(&outcome.counts) {
                li { key: "{line}", "{line}" }
            }
        }
        if !outcome.skipped.is_empty() {
            div { id: "migrate-skipped", class: "mt-3",
                p { class: "flex items-center gap-2 text-2xs font-medium tracking-wide text-warn uppercase",
                    {glyph(icons::WARNING, ICON_SIZE, "")}
                    {SKIPPED_TITLE}
                }
                ul { class: "mt-1 flex flex-col gap-0.5 text-2xs text-ink-dim",
                    for item in outcome.skipped.iter() {
                        li { key: "{item.path}:{item.kind}",
                            span { class: "font-mono", "{item.path}" }
                            ": {item.kind}"
                        }
                    }
                }
            }
        }
        div { class: "mt-4 flex justify-end",
            Button { id: "migrate-done", variant: Variant::Primary, onclick: move |_| on_dismiss.call(()), "Done" }
        }
    }
}
