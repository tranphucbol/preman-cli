//! The updater on the page: the title bar's chip and the Settings pane's Updates section, as
//! `App.tsx`'s `UpdateChip` and `SettingsPane.tsx`'s `UpdatesSection` draw them. Both read one
//! store the shell's `update-state` event keeps current.

use dioxus::prelude::*;
use protocol::update::UpdateStatus;

use crate::bridge;
use crate::controls::{Button, Switch, Tier, Variant};
use crate::diagnostics_pane::UNKNOWN_VALUE;
use crate::icons::{self, ICON_SIZE, glyph};
use crate::model::update::{ChipAction, LOCAL_NETWORK_CAVEAT, update_chip, update_headline};
use crate::settings::{PANEL, SettingRow};

const CHIP_CLASS: &str = "flex h-control shrink-0 items-center gap-1.5 rounded-sm border px-1.5 text-xs font-medium transition-[color,background-color,transform] duration-(--duration-press) ease-out";
const CHIP_ACTION_CLASS: &str = "border-accent/40 bg-accent/10 text-accent hover:bg-accent/15 active:scale-[0.97]";
const CHIP_WAITING_CLASS: &str = "border-line-strong bg-control text-ink-dim";
const AUTO_CHECK_DETAIL: &str = "Shortly after the app starts, then every two hours while it runs.";
/// Before the shell has said which machine this is: the words Electron used.
const DEFAULT_PLATFORM: &str = "darwin";

#[derive(Clone, Copy)]
pub struct UpdateStore {
    pub status: Signal<UpdateStatus>,
    pub running: Signal<Option<String>>,
    pub platform: Signal<String>,
    pub auto_check: Signal<bool>,
}

/// The store, provided to the page and kept current for its lifetime.
pub fn use_updates() -> UpdateStore {
    let store = use_context_provider(|| UpdateStore {
        status: Signal::new(UpdateStatus::Idle),
        running: Signal::new(None),
        platform: Signal::new(DEFAULT_PLATFORM.to_owned()),
        auto_check: Signal::new(true),
    });
    use_future(move || async move {
        let mut status = store.status;
        // Listening first: a phase reported between the read and the listen is not lost.
        if let Err(error) = bridge::listen(bridge::UPDATE_STATE_EVENT, move |next: UpdateStatus| status.set(next)).await
        {
            web_sys::console::info_1(&format!("no update states: {error}").into());
            return;
        }
        match bridge::update_view().await {
            Ok(view) => {
                let (mut running, mut platform, mut auto_check) = (store.running, store.platform, store.auto_check);
                running.set(Some(view.running_version));
                platform.set(view.platform);
                auto_check.set(view.auto_check);
                status.set(view.status);
            }
            Err(error) => web_sys::console::info_1(&format!("no updater: {}", error.message).into()),
        }
    });
    store
}

fn send(command: &'static str) {
    spawn(async move {
        if let Err(error) = bridge::update_command(command).await {
            web_sys::console::warn_1(&format!("{command} failed: {}", error.message).into());
        }
    });
}

fn act(action: ChipAction) {
    send(match action {
        ChipAction::Download => "download_update",
        ChipAction::Install => "install_update",
        ChipAction::OpenNotes => "open_update_notes",
    });
}

/// The title bar's word on an update: only while one is on offer, coming down, or ready.
#[component]
pub fn UpdateChip() -> Element {
    let store = use_context::<UpdateStore>();
    let status = (store.status)();
    let platform = (store.platform)();
    let Some(chip) = update_chip(&status, &platform) else {
        return rsx! {};
    };
    let icon = if chip.action == Some(ChipAction::Install) {
        icons::REFRESH
    } else {
        icons::UPDATE
    };
    let body = rsx! {
        {glyph(icon, ICON_SIZE, "")}
        span { "{chip.label}" }
        span { class: "font-mono text-2xs", "{chip.detail}" }
    };
    match chip.action {
        Some(action) => rsx! {
            button {
                id: "update-chip",
                r#type: "button",
                class: "{CHIP_CLASS} {CHIP_ACTION_CLASS}",
                title: "{chip.title}",
                "data-phase": phase(&status),
                onclick: move |_| act(action),
                {body}
            }
        },
        None => rsx! {
            span {
                id: "update-chip",
                class: "{CHIP_CLASS} {CHIP_WAITING_CLASS}",
                title: "{chip.title}",
                "data-phase": phase(&status),
                {body}
            }
        },
    }
}

/// The phase's name as the protocol spells it, for the e2e suite to wait on.
fn phase(status: &UpdateStatus) -> &'static str {
    match status {
        UpdateStatus::Idle => "idle",
        UpdateStatus::Checking => "checking",
        UpdateStatus::Current => "current",
        UpdateStatus::Unsupported { .. } => "unsupported",
        UpdateStatus::Available { .. } => "available",
        UpdateStatus::Released { .. } => "released",
        UpdateStatus::Downloading { .. } => "downloading",
        UpdateStatus::Ready { .. } => "ready",
        UpdateStatus::Failed { .. } => "failed",
    }
}

/// `UpdatesSection`: what is running, what the updater knows, and the buttons that act on it.
#[component]
pub fn UpdatesSection() -> Element {
    let store = use_context::<UpdateStore>();
    let status = (store.status)();
    let platform = (store.platform)();
    let running = (store.running)();
    let mut auto_check = store.auto_check;
    let headline = update_headline(&status, &platform);
    let tone = if matches!(status, UpdateStatus::Failed { .. }) {
        "text-danger"
    } else {
        "text-ink-dim"
    };
    let ready = matches!(status, UpdateStatus::Ready { .. });
    // One panel: what is running, what the updater found and the button that acts on it, then
    // whether it looks on its own. Each alone was a box around one line.
    rsx! {
        // An id on the view's first row: the e2e suite waits for this one by it.
        SettingRow { id: "updates", title: "Version",
            div { class: PANEL,
                div { class: "flex flex-col gap-1",
                    span { id: "update-running", class: "text-xs text-ink",
                        "preman {running.as_deref().unwrap_or(UNKNOWN_VALUE)}"
                    }
                    div { class: "flex min-h-control flex-wrap items-center gap-2",
                        // Not `flex-1`: the action sits right after the headline rather than stranded
                        // at the far edge.
                        span { id: "update-status", class: "min-w-0 text-xs {tone}", "data-phase": phase(&status), "{headline}" }
                        UpdateActions { status: status.clone() }
                    }
                    if ready {
                        p { class: "text-2xs text-ink-faint", "{LOCAL_NETWORK_CAVEAT}" }
                    }
                }
                Switch {
                    id: "update-auto-check",
                    title: "Check for updates",
                    detail: AUTO_CHECK_DETAIL,
                    checked: auto_check(),
                    on_change: move |enabled: bool| {
                        auto_check.set(enabled);
                        spawn(async move {
                            if let Err(error) = bridge::set_auto_check(enabled).await {
                                web_sys::console::warn_1(&format!("auto-check not saved: {}", error.message).into());
                            }
                        });
                    },
                }
            }
        }
    }
}

#[component]
fn UpdateActions(status: UpdateStatus) -> Element {
    match status {
        UpdateStatus::Available { version, .. } => rsx! {
            span { class: "flex shrink-0 items-center gap-1",
            Button {
                id: "update-skip".to_owned(),
                variant: Variant::Neutral,
                tier: Some(Tier::Chrome),
                onclick: move |_| {
                    let version = version.clone();
                    spawn(async move {
                        if let Err(error) = bridge::skip_update(&version).await {
                            web_sys::console::warn_1(&format!("skip failed: {}", error.message).into());
                        }
                    });
                },
                "Skip"
            }
            Button {
                id: "update-download".to_owned(),
                variant: Variant::Primary,
                tier: Some(Tier::Chrome),
                onclick: move |_| act(ChipAction::Download),
                "Download"
            }
            }
        },
        UpdateStatus::Released { .. } => rsx! {
            Button {
                id: "update-notes".to_owned(),
                variant: Variant::Primary,
                tier: Some(Tier::Chrome),
                onclick: move |_| act(ChipAction::OpenNotes),
                "Open release page"
            }
        },
        UpdateStatus::Ready { .. } => rsx! {
            Button {
                id: "update-install".to_owned(),
                variant: Variant::Primary,
                tier: Some(Tier::Chrome),
                onclick: move |_| act(ChipAction::Install),
                "Restart and install"
            }
        },
        UpdateStatus::Checking | UpdateStatus::Downloading { .. } => rsx! {},
        // Named, not a bare refresh glyph: checking is what this view is opened for.
        _ => rsx! {
            Button {
                id: "update-check".to_owned(),
                variant: Variant::Neutral,
                tier: Some(Tier::Chrome),
                onclick: move |_| send("check_for_update"),
                "Check now"
            }
        },
    }
}
