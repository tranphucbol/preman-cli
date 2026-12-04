//! Settings → History (record 095): whether the app records what it sends, how much it keeps, and
//! what each workspace's history weighs. Every change is saved and applied at once.

use std::rc::Rc;

use dioxus::prelude::*;
use protocol::history::{HistorySettings, HistoryStatus};

use crate::bridge;
use crate::controls::{Button, Switch, Tier, Variant};
use crate::history_pane::HistoryFeed;
use crate::icons::{self, ICON_SIZE, glyph};
use crate::model::body::format_bytes;
use crate::model::history::{BYTES_PER_MB, megabytes, parse_entries, parse_megabytes};
use crate::session::{Ask, SessionStore};
use crate::settings::{PANEL, Saved, SettingRow, ViewFailure};

/// A count is read right-aligned in even figures, and typed without the native stepper.
const NUMBER_FIELD: &str = "h-control-lg w-20 rounded-sm border border-line-strong bg-control px-2 text-right font-mono text-2xs tabular-nums text-ink [appearance:textfield] [&::-webkit-inner-spin-button]:appearance-none [&::-webkit-outer-spin-button]:appearance-none";
/// Each limit is a line of label, field and unit; the grid keeps the three fields on one edge.
const LIMITS: &str = "grid grid-cols-[auto_auto_minmax(0,1fr)] items-center gap-x-3 gap-y-2";
const LIMIT_LABEL: &str = "text-xs text-ink";
const UNIT: &str = "min-w-0 text-2xs text-ink-faint";
const BARE: &str = "flex min-h-control-lg min-w-0 items-center gap-2";
/// The rule is the row's, unbroken; a table draws it across the cells' gaps where a grid cannot.
const TABLE: &str = "w-full border-collapse text-2xs";
const HEAD_ROW: &str = "h-row border-b border-line-strong";
const BODY_ROW: &str = "h-row border-b border-line last:border-b-0";
const HEAD_CELL: &str = "px-2 text-left font-normal text-ink-faint first:pl-0";
const HEAD_NUMBER: &str = "whitespace-nowrap px-2 text-right font-normal text-ink-faint";
const NAME_CELL: &str = "w-full max-w-0 truncate px-2 pl-0 text-ink";
const NUMBER_CELL: &str = "px-2 text-right whitespace-nowrap tabular-nums text-ink-dim";
const ACTION_CELL: &str = "pl-2 pr-0 text-right";
const RECORDING_HINT: &str = "Every request preman sends, from this app, through MCP or from the command line.";
const OFF_NOTE: &str = "Turning it off stops recording. What is already kept stays until you clear it.";
const SECRETS_WARNING: &str = "Requests are kept exactly as sent, so passwords, tokens and secret variables are in the file. Only your user account can read it.";
const KEEP_HINT: &str = "Oldest entries go first when a workspace passes either limit.";
const WORKSPACES_HINT: &str = "What each workspace's history weighs.";
const NO_WORKSPACES_HINT: &str = "Nothing is kept yet.";
const CLEAR_HINT: &str = "Deletes every entry of every workspace. This cannot be undone.";
const CLEAR_ALL_BODY: &str = "Every entry of every workspace is deleted. This cannot be undone.";
/// The smallest limits the fields take: a zero would keep nothing while recording stays on.
const MIN_ENTRIES: u32 = 1;
const MIN_MEGABYTES: u64 = 1;

#[component]
pub fn HistorySettingsSection() -> Element {
    let session = use_context::<SessionStore>();
    let feed = use_context::<HistoryFeed>();
    let saved = use_context::<Saved>();
    let failed = use_context::<ViewFailure>();
    let mut status = use_signal(|| None::<HistoryStatus>);
    use_effect(move || {
        let _changes = (feed.changes)();
        spawn(async move {
            match bridge::history_status().await {
                Ok(known) => status.set(Some(known)),
                Err(error) => failed.fail(error),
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
                Err(error) => failed.fail(error),
            }
        });
    };
    // A typed limit shows nowhere else once its field is left, so it says it was kept.
    let save_typed = move |edit: &dyn Fn(&mut HistorySettings)| {
        save(edit);
        saved.mark();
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
                        Err(error) => failed.fail(error),
                    }
                });
            }),
        });
    };

    let Some(current) = status() else {
        return rsx! {
            SettingRow { title: "Recording", hint: RECORDING_HINT }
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
                    failed.fail(error);
                }
            });
        }
    };

    rsx! {
        SettingRow { title: "Recording", hint: RECORDING_HINT,
            div { class: PANEL,
                Switch {
                    id: "history-enabled",
                    title: "Record history",
                    detail: OFF_NOTE,
                    checked: settings.enabled,
                    on_change: move |enabled: bool| save(&|next| next.enabled = enabled),
                }
                p { id: "history-secrets", class: "flex items-start gap-1.5 text-2xs text-ink-dim",
                    {glyph(icons::WARNING, ICON_SIZE, "shrink-0 text-warn")}
                    span { {SECRETS_WARNING} }
                }
                if let Some(error) = current.error.as_ref() {
                    p { id: "history-error", class: "text-2xs text-danger select-text", "{error}" }
                }
            }
        }
        SettingRow { title: "Keep", hint: KEEP_HINT,
            div { class: PANEL,
                div { class: LIMITS,
                    label { class: LIMIT_LABEL, r#for: "history-max-entries", "Entries" }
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
                                    save_typed(&|next| next.max_entries = count);
                                }
                            },
                        }
                    }
                    span { class: UNIT, "per workspace" }
                    label { class: LIMIT_LABEL, r#for: "history-max-body", "Response bodies" }
                    MegabyteField {
                        id: "history-max-body",
                        bytes: settings.max_body_bytes,
                        on_commit: move |bytes| save_typed(&|next| next.max_body_bytes = bytes),
                    }
                    span { class: UNIT, "MB each. Larger ones are cut and marked." }
                    label { class: LIMIT_LABEL, r#for: "history-max-workspace", "Total" }
                    MegabyteField {
                        id: "history-max-workspace",
                        bytes: settings.max_workspace_bytes,
                        on_commit: move |bytes| save_typed(&|next| next.max_workspace_bytes = bytes),
                    }
                    span { class: UNIT, "MB per workspace" }
                }
            }
        }
        SettingRow { title: "Stored in",
            div { class: BARE,
                span {
                    id: "history-file",
                    class: "min-w-0 flex-1 truncate font-mono text-2xs text-ink-dim select-text",
                    title: "{file}",
                    "{file}"
                }
                Button { id: "history-reveal", variant: Variant::Neutral, tier: Some(Tier::Chrome), onclick: reveal, "Show in folder" }
            }
        }
        SettingRow { title: "Workspaces", hint: WORKSPACES_HINT,
            div { class: PANEL,
                if current.workspaces.is_empty() {
                    p { class: "text-xs text-ink-faint", {NO_WORKSPACES_HINT} }
                } else {
                    table { id: "history-workspaces", class: TABLE,
                        thead {
                            tr { class: HEAD_ROW,
                                th { class: HEAD_CELL, scope: "col", "Workspace" }
                                th { class: HEAD_NUMBER, scope: "col", "Entries" }
                                th { class: HEAD_NUMBER, scope: "col", "By agents" }
                                th { class: HEAD_NUMBER, scope: "col", "Size" }
                                th { class: HEAD_CELL, scope: "col",
                                    span { class: "sr-only", "Actions" }
                                }
                            }
                        }
                        tbody {
                            for usage in current.workspaces.iter().cloned() {
                                tr { key: "{usage.root}", class: BODY_ROW,
                                    td { class: NAME_CELL, title: "{usage.root}", "{usage.name}" }
                                    td { class: NUMBER_CELL, "{usage.entries}" }
                                    td { class: NUMBER_CELL, "{usage.by_agents}" }
                                    td { class: NUMBER_CELL, "{format_bytes(usage.bytes)}" }
                                    td { class: ACTION_CELL,
                                        Button {
                                            variant: Variant::Quiet,
                                            tier: Some(Tier::Chrome),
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
                                            "Clear…"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        // Last and on its own, as the MCP token is: the one setting here that cannot be taken back.
        SettingRow { title: "Clear history", hint: CLEAR_HINT,
            div { class: BARE,
                Button {
                    id: "history-clear-all",
                    variant: Variant::Danger,
                    disabled: current.workspaces.is_empty(),
                    onclick: move |_| clear(None, "Clear all history?".to_owned(), CLEAR_ALL_BODY.to_owned()),
                    "Clear all history…"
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
