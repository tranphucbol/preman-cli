//! Settings → History (record 095): whether the app records what it sends, how much it keeps, and
//! what each workspace's history weighs. Every change is saved and applied at once.

use std::rc::Rc;

use dioxus::prelude::*;
use protocol::history::{HistorySettings, HistoryStatus};

use crate::bridge;
use crate::controls::{Button, Variant};
use crate::diagnostics_pane::{Row, Section};
use crate::history_pane::HistoryFeed;
use crate::icons::{self, ICON_SIZE, glyph};
use crate::model::body::format_bytes;
use crate::model::history::{BYTES_PER_MB, megabytes, parse_entries, parse_megabytes};
use crate::session::{Ask, SessionStore};

const CHECK_LABEL: &str = "flex items-center gap-1.5 text-2xs text-ink-dim";
const CHECK: &str = "size-3 accent-accent";
const NUMBER_FIELD: &str =
    "h-control-lg w-28 rounded-sm border border-line-strong bg-control px-2 font-mono text-2xs text-ink";
const UNIT: &str = "min-w-0 text-2xs text-ink-faint";
const GRID: &str = "grid grid-cols-[minmax(0,1fr)_auto_auto_auto_auto] items-center gap-x-4";
const CELL: &str = "border-b border-line py-1 text-2xs";
const HISTORY_HINT: &str = "Every request sent from this app, by you or by an agent through MCP, with its response. Kept on this computer only.";
const OFF_NOTE: &str = "Turning it off stops recording; what is already kept stays until you clear it.";
const SECRETS_WARNING: &str = "Requests are kept exactly as sent, so passwords, tokens and secret variables are in the file. Only your user account can read it.";
const KEEP_HINT: &str = "Oldest entries go first when a workspace passes either limit.";
const WORKSPACES_HINT: &str = "What each workspace's history holds.";
const NO_WORKSPACES_HINT: &str = "Nothing is kept yet.";
const CLEAR_ALL_BODY: &str = "Every entry of every workspace is deleted. This cannot be undone.";
/// The smallest limits the fields take: a zero would keep nothing while recording stays on.
const MIN_ENTRIES: u32 = 1;
const MIN_MEGABYTES: u64 = 1;

#[component]
pub fn HistorySettingsSection() -> Element {
    let session = use_context::<SessionStore>();
    let feed = use_context::<HistoryFeed>();
    let mut status = use_signal(|| None::<HistoryStatus>);
    use_effect(move || {
        let _changes = (feed.changes)();
        spawn(async move {
            match bridge::history_status().await {
                Ok(known) => status.set(Some(known)),
                Err(error) => session.fail(error),
            }
        });
    });
    let save = move |edit: &dyn Fn(&mut HistorySettings)| {
        let Some(mut next) = status.peek().as_ref().map(|known| known.settings.clone()) else {
            return;
        };
        edit(&mut next);
        spawn(async move {
            match bridge::save_history_settings(&next).await {
                Ok(known) => status.set(Some(known)),
                Err(error) => session.fail(error),
            }
        });
    };
    let clear = move |root: Option<String>, title: String, body: String| {
        session.ask(Ask::Confirm {
            title,
            body,
            submit: "Clear".to_owned(),
            on_confirm: Rc::new(move || {
                let root = root.clone();
                spawn(async move {
                    match bridge::history_clear(root.as_deref()).await {
                        Ok(known) => status.set(Some(known)),
                        Err(error) => session.fail(error),
                    }
                });
            }),
        });
    };

    let Some(current) = status() else {
        return rsx! {
            Section { title: "History", hint: HISTORY_HINT }
        };
    };
    let settings = current.settings.clone();
    let file = current.file.clone();
    let reveal = {
        let file = file.clone();
        move |_| {
            let file = file.clone();
            spawn(async move {
                if let Err(error) = bridge::reveal_in_file_manager(&file).await {
                    session.fail(error);
                }
            });
        }
    };

    rsx! {
        Section { title: "History", hint: HISTORY_HINT,
            div { class: "flex flex-col gap-1.5",
                label { class: CHECK_LABEL,
                    input {
                        id: "history-enabled",
                        r#type: "checkbox",
                        class: CHECK,
                        checked: settings.enabled,
                        onchange: move |event| {
                            let enabled = event.checked();
                            save(&|next| next.enabled = enabled);
                        },
                    }
                    "Record history"
                }
                p { class: "text-2xs text-ink-faint", {OFF_NOTE} }
                p { id: "history-secrets", class: "flex items-start gap-1.5 text-2xs text-warn",
                    {glyph(icons::WARNING, ICON_SIZE, "shrink-0")}
                    span { {SECRETS_WARNING} }
                }
                if let Some(error) = current.error.as_ref() {
                    p { id: "history-error", class: "text-2xs text-danger select-text", "{error}" }
                }
            }
        }
        Section { title: "Keep", hint: KEEP_HINT,
            dl { class: "flex flex-col gap-1.5",
                Row { term: "Entries",
                    for initial in std::iter::once(settings.max_entries) {
                        input {
                            key: "{initial}",
                            id: "history-max-entries",
                            class: NUMBER_FIELD,
                            r#type: "number",
                            min: MIN_ENTRIES,
                            initial_value: "{initial}",
                            onblur: move |event| {
                                let typed = crate::dom::event_value(&event).unwrap_or_default();
                                let wanted = parse_entries(&typed).filter(|count| *count >= MIN_ENTRIES);
                                if let Some(count) = wanted.filter(|count| *count != initial) {
                                    save(&|next| next.max_entries = count);
                                }
                            },
                        }
                    }
                    span { class: UNIT, "per workspace" }
                }
                Row { term: "Response bodies",
                    MegabyteField {
                        id: "history-max-body",
                        bytes: settings.max_body_bytes,
                        on_commit: move |bytes| save(&|next| next.max_body_bytes = bytes),
                    }
                    span { class: UNIT, "MB each; longer ones are cut and marked" }
                }
                Row { term: "Total",
                    MegabyteField {
                        id: "history-max-workspace",
                        bytes: settings.max_workspace_bytes,
                        on_commit: move |bytes| save(&|next| next.max_workspace_bytes = bytes),
                    }
                    span { class: UNIT, "MB per workspace" }
                }
                Row { term: "Stored in",
                    span {
                        id: "history-file",
                        class: "min-w-0 truncate font-mono text-2xs text-ink-dim select-text",
                        title: "{file}",
                        "{file}"
                    }
                    Button { id: "history-reveal", variant: Variant::Neutral, onclick: reveal, "Reveal" }
                }
            }
        }
        Section { title: "Workspaces", hint: WORKSPACES_HINT,
            if current.workspaces.is_empty() {
                p { class: "text-2xs text-ink-faint", {NO_WORKSPACES_HINT} }
            } else {
                div { id: "history-workspaces", class: GRID,
                    span { class: "{CELL} text-ink-faint", "Workspace" }
                    span { class: "{CELL} text-right text-ink-faint", "Entries" }
                    span { class: "{CELL} text-right text-ink-faint", "By agents" }
                    span { class: "{CELL} text-right text-ink-faint", "Size" }
                    span { class: CELL }
                    for usage in current.workspaces.iter().cloned() {
                        div { key: "{usage.root}", class: "contents",
                            span { class: "{CELL} min-w-0 truncate text-ink", title: "{usage.root}", "{usage.name}" }
                            span { class: "{CELL} text-right font-mono text-ink-dim", "{usage.entries}" }
                            span { class: "{CELL} text-right font-mono text-ink-dim", "{usage.by_agents}" }
                            span { class: "{CELL} text-right font-mono text-ink-dim", "{format_bytes(usage.bytes)}" }
                            span { class: CELL,
                                Button {
                                    variant: Variant::Quiet,
                                    disabled: usage.entries == 0,
                                    onclick: {
                                        let root = usage.root.clone();
                                        let name = usage.name.clone();
                                        move |_| clear(
                                            Some(root.clone()),
                                            format!("Clear the history of {name}?"),
                                            format!("Every entry kept for {name} is deleted. This cannot be undone."),
                                        )
                                    },
                                    "Clear"
                                }
                            }
                        }
                    }
                }
            }
            div {
                Button {
                    id: "history-clear-all",
                    variant: Variant::Danger,
                    disabled: current.workspaces.is_empty(),
                    onclick: move |_| clear(None, "Clear all history?".to_owned(), CLEAR_ALL_BODY.to_owned()),
                    "Clear all history"
                }
            }
        }
    }
}

/// A byte limit typed in whole megabytes; committed on blur when it changed.
#[component]
fn MegabyteField(id: &'static str, bytes: u64, on_commit: EventHandler<u64>) -> Element {
    let initial = megabytes(bytes);
    rsx! {
        for shown in std::iter::once(initial) {
            input {
                key: "{shown}",
                id,
                class: NUMBER_FIELD,
                r#type: "number",
                min: MIN_MEGABYTES,
                initial_value: "{shown}",
                onblur: move |event| {
                    let typed = crate::dom::event_value(&event).unwrap_or_default();
                    let wanted = parse_megabytes(&typed).filter(|bytes| *bytes >= MIN_MEGABYTES * BYTES_PER_MB);
                    if let Some(bytes) = wanted.filter(|bytes| megabytes(*bytes) != shown) {
                        on_commit.call(bytes);
                    }
                },
            }
        }
    }
}
