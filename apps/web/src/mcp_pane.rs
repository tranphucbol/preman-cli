//! Settings → MCP (record 092): the server the app serves agents on, what they may do through it,
//! and what an agent's config needs to reach it. Every change is saved and applied at once.

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use futures_util::FutureExt;
use protocol::mcp::{McpActivity, McpOpenTabs, McpSettings, McpState, McpStatus};

use crate::bridge;
use crate::controls::{
    Button, CopyButton, CopyRead, Segment, Segmented, Switch, TabTrigger, Variant as ButtonVariant, tone_tag,
};
use crate::history_pane::{HistoryFeed, stamp};
use crate::model::history::{agent_name, outcome_tag, workspace_name};
use crate::model::mcp::{Client, Transport, snippet};
use crate::model::response::format_duration;
use crate::session::{Ask, SessionStore};
use crate::settings::{PANEL, Saved, SettingRow, ViewFailure};

const PORT_FIELD: &str =
    "h-control-lg w-28 rounded-sm border border-line-strong bg-control px-2 font-mono text-2xs text-ink";
const SNIPPET: &str = "rounded-sm border border-line bg-canvas p-1.5 font-mono text-2xs break-words whitespace-pre-wrap text-ink-dim select-text";
/// Below this the OS asks for privilege; 0 would move the server on every start.
const MIN_PORT: u16 = 1024;
const TOKEN_MASK: &str = "••••••••••••";
/// The underline group of the agent tabs, so it slides between them.
const CLIENT_TABS: &str = "mcp-clients";
const COPY_FEEDBACK_MS: u32 = 1500;
const COPIED_LABEL: &str = "Copied";
const SERVE_DETAIL: &str = "Listens on 127.0.0.1 only.";
const ACCESS_HINT: &str = "Agents can always read. Running and editing each need a switch.";
const ACCESS_WHILE_OFF: &str = "Takes effect when the server is on.";
const TOKEN_HINT: &str = "Agents send it with every call.";
const ACTIVITY_HINT: &str = "The last tool calls, from every workspace.";
/// A table, so each column lines up whatever the tool, workspace or client is called.
const ACTIVITY_TABLE: &str = "w-full border-collapse text-2xs";
const ACTIVITY_CELL: &str = "px-2 whitespace-nowrap first:pl-0 last:pr-0";
const NO_ACTIVITY_HINT: &str = crate::sidebar_sections::NO_AGENT_YET;
/// The shell keeps this many; the list shows them all.
const ACTIVITY_SHOWN: usize = 20;
const REGENERATE_WARNING: &str =
    "Every agent configured with the current token stops reaching preman until its config has the new one.";

const OPEN_TABS: [McpOpenTabs; 3] = [McpOpenTabs::Background, McpOpenTabs::Switch, McpOpenTabs::Agent];

fn open_tabs_id(open: McpOpenTabs) -> &'static str {
    match open {
        McpOpenTabs::Background => "background",
        McpOpenTabs::Switch => "switch",
        McpOpenTabs::Agent => "agent",
    }
}

fn open_tabs_label(open: McpOpenTabs) -> &'static str {
    match open {
        McpOpenTabs::Background => "In the background",
        McpOpenTabs::Switch => "In front",
        McpOpenTabs::Agent => "As the agent asks",
    }
}

#[component]
pub fn McpSection() -> Element {
    let session = use_context::<SessionStore>();
    let saved = use_context::<Saved>();
    let failed = use_context::<ViewFailure>();
    let mut status = use_signal(|| None::<McpStatus>);
    let mut chosen_client = use_signal(|| Client::ClaudeCode);
    let mut chosen_transport = use_signal(|| Transport::Http);
    let mut copied = use_signal(|| 0_u32);
    let feed = use_context::<HistoryFeed>();
    // An agent's tool call is written to history too, so the activity list re-reads with it.
    use_effect(move || {
        let _changes = (feed.changes)();
        spawn(async move {
            match bridge::mcp_status().await {
                Ok(known) => status.set(Some(known)),
                Err(error) => failed.fail(error),
            }
        });
    });
    let save = move |edit: &dyn Fn(&mut McpSettings)| {
        let Some(mut next) = status.peek().as_ref().map(|known| known.settings.clone()) else {
            return;
        };
        edit(&mut next);
        spawn(async move {
            match bridge::save_mcp_settings(&next).await {
                Ok(known) => status.set(Some(known)),
                Err(error) => failed.fail(error),
            }
        });
    };
    // Asked first: it cannot be undone, and what it breaks is in another program's config.
    let regenerate = move |_| {
        session.ask(Ask::Confirm {
            title: "Regenerate the token?".to_owned(),
            body: REGENERATE_WARNING.to_owned(),
            submit: "Regenerate".to_owned(),
            on_confirm: std::rc::Rc::new(move || {
                // Forever, not `spawn`: this runs in the dialog's scope, which unmounts as it
                // calls us and would drop the task before the shell answers. The pane may have
                // closed by then too, so its signal is written only if it is still there.
                spawn_forever(async move {
                    match bridge::regenerate_mcp_token().await {
                        Ok(known) => {
                            if let Ok(mut shown) = status.try_write() {
                                *shown = Some(known);
                            }
                        }
                        Err(error) => failed.fail(error),
                    }
                });
            }),
        });
    };

    let Some(current) = status() else {
        return rsx! {
            SettingRow { title: "Server" }
        };
    };
    let settings = current.settings.clone();
    // Off says nothing the switch beside it does not; only a server that is up or failed is told.
    let (state, failed) = match &current.state {
        McpState::Off => (None, false),
        McpState::Listening { url } => (Some(format!("Listening on {url}")), false),
        McpState::Failed { message } => (Some(message.clone()), true),
    };
    let listening = matches!(current.state, McpState::Listening { .. });
    let (state_id, dot) = match current.state {
        McpState::Off => ("off", "bg-line-strong"),
        McpState::Listening { .. } => ("listening", "bg-ok"),
        McpState::Failed { .. } => ("failed", "bg-danger"),
    };
    let transports: Vec<Segment> = Transport::ALL
        .into_iter()
        .map(|each| Segment {
            id: format!("mcp-transport-{}", each.id()),
            value: each.id().to_owned(),
            label: each.label().to_owned(),
        })
        .collect();
    let open_tabs: Vec<Segment> = OPEN_TABS
        .into_iter()
        .map(|each| Segment {
            id: format!("mcp-open-tabs-{}", open_tabs_id(each)),
            value: open_tabs_id(each).to_owned(),
            label: open_tabs_label(each).to_owned(),
        })
        .collect();
    let copy_token: CopyRead = {
        let token = current.token.clone();
        Callback::new(move |()| {
            let token = token.clone();
            async move { Some(token) }.boxed_local()
        })
    };
    let client = chosen_client();
    let transport = chosen_transport();
    let copy_label = match (copied() > 0, transport.carries_token()) {
        (true, _) => COPIED_LABEL,
        (false, true) => "Copy with token",
        (false, false) => "Copy",
    };
    let copy_snippet = {
        let current = current.clone();
        move |_| {
            let text = snippet(client, transport, &current, true);
            spawn(async move {
                if !crate::dom::copy_text(&text).await {
                    return;
                }
                copied += 1;
                let mine = copied();
                crate::dom::sleep(COPY_FEEDBACK_MS).await;
                if copied() == mine {
                    copied.set(0);
                }
            });
        }
    };

    rsx! {
        SettingRow { title: "Server",
            div { class: PANEL,
                Switch {
                    id: "mcp-enabled",
                    title: "Serve agents",
                    detail: SERVE_DETAIL,
                    checked: settings.enabled,
                    on_change: move |enabled: bool| save(&|next| next.enabled = enabled),
                }
                div { class: "flex flex-wrap items-center gap-x-4 gap-y-2",
                    label { r#for: "mcp-port", class: "text-xs text-ink", "Port" }
                    for initial in std::iter::once(settings.port) {
                        input {
                            key: "{initial}",
                            id: "mcp-port",
                            class: PORT_FIELD,
                            r#type: "number",
                            min: MIN_PORT,
                            max: u16::MAX,
                            initial_value: "{initial}",
                            onblur: move |event| {
                                let typed = crate::dom::event_value(&event).unwrap_or_default();
                                let port = typed.trim().parse::<u16>().ok().filter(|port| *port >= MIN_PORT);
                                if let Some(port) = port.filter(|port| *port != initial) {
                                    save(&|next| next.port = port);
                                    saved.mark();
                                }
                            },
                        }
                    }
                    span {
                        id: "mcp-state",
                        "data-state": state_id,
                        class: if failed { "flex min-w-0 items-center gap-1.5 text-2xs text-danger" } else { "flex min-w-0 items-center gap-1.5 text-2xs text-ink-dim" },
                        if let Some(state) = state {
                            span { aria_hidden: "true", class: "size-1.5 shrink-0 rounded-full {dot}" }
                            span { class: if listening { "min-w-0 truncate font-mono" } else { "min-w-0" }, "{state}" }
                        }
                    }
                }
            }
        }
        SettingRow { title: "Access", hint: ACCESS_HINT,
            div { class: PANEL,
                Switch {
                    id: "mcp-allow-run",
                    title: "Run requests",
                    detail: "Send tabs, and cancel the runs it started.",
                    checked: settings.allow_run,
                    on_change: move |allowed: bool| save(&|next| next.allow_run = allowed),
                }
                Switch {
                    id: "mcp-allow-edit",
                    title: "Edit requests",
                    detail: "Draft requests, edit tabs, import commands and set variables too.",
                    checked: settings.allow_edit,
                    on_change: move |allowed: bool| save(&|next| next.allow_edit = allowed),
                }
                Switch {
                    id: "mcp-write-collection",
                    title: "Write the collection when asked",
                    detail: "Otherwise an agent's requests stay drafts until you save them.",
                    checked: settings.write_collection,
                    // Only an agent that may edit writes anything.
                    disabled: !settings.allow_edit,
                    on_change: move |allowed: bool| save(&|next| next.write_collection = allowed),
                }
                if !settings.enabled {
                    p { id: "mcp-access-while-off", class: "text-2xs text-ink-faint", {ACCESS_WHILE_OFF} }
                }
            }
        }
        SettingRow { title: "Window",
            div { class: PANEL,
                div { class: "flex flex-wrap items-center gap-x-3 gap-y-2",
                    span { class: "text-xs text-ink", "Open an agent's tab" }
                    Segmented {
                        name: "mcp-open-tabs",
                        label: "Open an agent's tab",
                        segments: open_tabs,
                        selected: open_tabs_id(settings.open_tabs).to_owned(),
                        on_pick: move |value: String| {
                            if let Some(picked) = OPEN_TABS.into_iter().find(|each| open_tabs_id(*each) == value) {
                                save(&|next| next.open_tabs = picked);
                            }
                        },
                    }
                }
                Switch {
                    id: "mcp-allow-focus",
                    title: "Bring the window forward",
                    detail: "When an agent's tab opens in front.",
                    checked: settings.allow_focus,
                    // A tab that opens in the background never brings the window forward.
                    disabled: settings.open_tabs == McpOpenTabs::Background,
                    on_change: move |allowed: bool| save(&|next| next.allow_focus = allowed),
                }
            }
        }
        SettingRow { title: "Connect an agent",
            div { id: "mcp-connect", class: PANEL, "data-client": client.id(), "data-transport": transport.id(),
                div { role: "tablist", aria_label: "Agent", class: "-mt-2 flex items-center border-b border-line",
                    for each in Client::ALL {
                        TabTrigger {
                            key: "{each.id()}",
                            id: format!("mcp-client-{}", each.id()),
                            group: CLIENT_TABS,
                            label: each.label(),
                            active: each == client,
                            onclick: move |_| chosen_client.set(each),
                        }
                    }
                }
                div { class: "flex flex-wrap items-center gap-x-3 gap-y-2",
                    Segmented {
                        name: "mcp-transport",
                        label: "Connect over",
                        segments: transports,
                        selected: transport.id().to_owned(),
                        on_pick: move |value: String| {
                            if let Some(picked) = Transport::ALL.into_iter().find(|each| each.id() == value) {
                                chosen_transport.set(picked);
                            }
                        },
                    }
                    span { class: "min-w-0 flex-1 text-2xs text-ink-faint", {transport.hint()} }
                }
                pre { id: "mcp-snippet", class: SNIPPET, "{snippet(client, transport, &current, false)}" }
                div { class: "flex items-center gap-3",
                    Button { id: "mcp-copy-snippet", variant: ButtonVariant::Primary, onclick: copy_snippet, "{copy_label}" }
                    span { id: "mcp-client-hint", class: "min-w-0 text-2xs text-ink-faint", {client.hint()} }
                }
            }
        }
        SettingRow { title: "Recent activity", hint: ACTIVITY_HINT,
            div { class: PANEL,
                if current.activity.is_empty() {
                    p { id: "mcp-activity-empty", class: "text-xs text-ink-faint", {NO_ACTIVITY_HINT} }
                } else {
                    table { id: "mcp-activity", class: ACTIVITY_TABLE,
                        tbody {
                            for (at , each) in current.activity.iter().take(ACTIVITY_SHOWN).enumerate() {
                                ActivityRow { key: "{at}", activity: each.clone() }
                            }
                        }
                    }
                }
            }
        }
        SettingRow { title: "Token", hint: TOKEN_HINT,
            div { class: PANEL,
                div { class: "flex flex-wrap items-center gap-2",
                    span { id: "mcp-token", class: "font-mono text-2xs text-ink-dim", {TOKEN_MASK} }
                    CopyButton { label: "Copy token", read: copy_token }
                    div { class: "flex-1" }
                    Button { id: "mcp-regenerate-token", variant: ButtonVariant::Danger, onclick: regenerate, "Regenerate…" }
                }
            }
        }
    }
}

#[component]
fn ActivityRow(activity: McpActivity) -> Element {
    let time = stamp(activity.at);
    let duration = format_duration(activity.duration_ms as f64);
    let client = agent_name(activity.client.as_deref()).to_owned();
    let workspace = activity
        .root
        .as_deref()
        .map(workspace_name)
        .unwrap_or_default()
        .to_owned();
    let (label, tone) = outcome_tag(&activity.tool, activity.outcome.as_str());
    rsx! {
        tr { class: "h-row border-b border-line last:border-b-0",
            td { class: "{ACTIVITY_CELL} font-mono tabular-nums text-ink-faint", "{time}" }
            td { class: "{ACTIVITY_CELL} font-mono text-ink", "{activity.tool}" }
            td { class: "w-full max-w-0 truncate px-2 text-ink-dim", title: activity.target.clone(), {activity.target.clone().unwrap_or_default()} }
            td { class: "{ACTIVITY_CELL} max-w-40 truncate text-ink-faint", title: activity.root.clone(), "{workspace}" }
            td { class: ACTIVITY_CELL, {tone_tag(label, tone)} }
            td { class: "{ACTIVITY_CELL} text-ink-faint", "{client}" }
            td { class: "{ACTIVITY_CELL} text-right tabular-nums text-ink-faint", "{duration}" }
        }
    }
}
