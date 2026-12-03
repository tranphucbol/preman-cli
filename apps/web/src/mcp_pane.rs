//! Settings → MCP (record 092): the server the app serves agents on, what they may do through it,
//! and what an agent's config needs to reach it. Every change is saved and applied at once.

use dioxus::prelude::*;
use futures_util::FutureExt;
use protocol::mcp::{McpActivity, McpSettings, McpState, McpStatus};

use crate::bridge;
use crate::controls::{Button, CopyButton, CopyRead, TabTrigger, Variant as ButtonVariant, tone_tag};
use crate::diagnostics_pane::{Row, Section};
use crate::history_pane::{HistoryFeed, stamp};
use crate::model::history::{agent_name, outcome_tag, workspace_name};
use crate::model::mcp::{Client, Transport, snippet};
use crate::model::response::format_duration;
use crate::session::SessionStore;

const CHECK_LABEL: &str = "flex items-center gap-1.5 text-2xs text-ink-dim";
const CHECK: &str = "size-3 accent-accent";
const PORT_FIELD: &str =
    "h-control-lg w-28 rounded-sm border border-line-strong bg-control px-2 font-mono text-2xs text-ink";
const SNIPPET: &str =
    "overflow-x-auto rounded-sm border border-line bg-canvas p-1.5 font-mono text-2xs text-ink-dim select-text";
/// Below this the OS asks for privilege; 0 would move the server on every start.
const MIN_PORT: u16 = 1024;
const TOKEN_MASK: &str = "••••••••••••";
/// The underline group of the agent tabs, so it slides between them.
const CLIENT_TABS: &str = "mcp-clients";
const COPY_FEEDBACK_MS: u32 = 1500;
const COPIED_LABEL: &str = "Copied";
const SERVER_HINT: &str = "Lets an agent on this machine list, read and run this app's requests. Off until turned on here, and only ever on 127.0.0.1.";
const ACCESS_HINT: &str = "Reading is what turning the server on allows. Running and editing are asked for separately, because they can change something.";
const CONNECT_HINT: &str = "Pick the agent and how it connects, then paste what you copy into its MCP config.";
const ACTIVITY_HINT: &str = "From every workspace.";
/// A table, so each column lines up whatever the tool, workspace or client is called.
const ACTIVITY_TABLE: &str = "w-full max-w-[760px] border-collapse text-2xs";
const ACTIVITY_CELL: &str = "px-2 whitespace-nowrap first:pl-0 last:pr-0";
const NO_ACTIVITY_HINT: &str = "No agent has called a tool yet.";
/// The shell keeps this many; the list shows them all.
const ACTIVITY_SHOWN: usize = 20;

#[component]
pub fn McpSection() -> Element {
    let session = use_context::<SessionStore>();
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
                Err(error) => session.fail(error),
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
                Err(error) => session.fail(error),
            }
        });
    };
    let regenerate = move |_| {
        spawn(async move {
            match bridge::regenerate_mcp_token().await {
                Ok(known) => status.set(Some(known)),
                Err(error) => session.fail(error),
            }
        });
    };

    let Some(current) = status() else {
        return rsx! {
            Section { title: "MCP server", hint: SERVER_HINT }
        };
    };
    let settings = current.settings.clone();
    let (state, failed) = match &current.state {
        McpState::Off => ("Off".to_owned(), false),
        McpState::Listening { url } => (format!("Listening on {url}"), false),
        McpState::Failed { message } => (message.clone(), true),
    };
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
        Section { title: "MCP server", hint: SERVER_HINT,
            dl { class: "flex flex-col gap-1.5",
                Row { term: "Server",
                    label { class: CHECK_LABEL,
                        input {
                            id: "mcp-enabled",
                            r#type: "checkbox",
                            class: CHECK,
                            checked: settings.enabled,
                            onchange: move |event| {
                                let enabled = event.checked();
                                save(&|next| next.enabled = enabled);
                            },
                        }
                        "Serve agents"
                    }
                }
                Row { term: "Port",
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
                                }
                            },
                        }
                    }
                }
                Row { term: "Status",
                    span {
                        id: "mcp-state",
                        "data-state": match current.state { McpState::Off => "off", McpState::Listening { .. } => "listening", McpState::Failed { .. } => "failed" },
                        class: if failed { "min-w-0 text-2xs text-danger" } else { "min-w-0 truncate font-mono text-2xs text-ink-dim" },
                        "{state}"
                    }
                }
            }
        }
        Section { title: "Access", hint: ACCESS_HINT,
            div { class: "flex flex-col gap-1.5",
                label { class: CHECK_LABEL,
                    input {
                        id: "mcp-allow-run",
                        r#type: "checkbox",
                        class: CHECK,
                        checked: settings.allow_run,
                        onchange: move |event| {
                            let allowed = event.checked();
                            save(&|next| next.allow_run = allowed);
                        },
                    }
                    "Run requests, and cancel the runs it started"
                }
                label { class: CHECK_LABEL,
                    input {
                        id: "mcp-allow-edit",
                        r#type: "checkbox",
                        class: CHECK,
                        checked: settings.allow_edit,
                        onchange: move |event| {
                            let allowed = event.checked();
                            save(&|next| next.allow_edit = allowed);
                        },
                    }
                    "Edit requests, import commands and set variables"
                }
            }
        }
        Section { title: "Connect an agent", hint: CONNECT_HINT,
            dl { class: "flex flex-col gap-1.5",
                Row { term: "Token",
                    span { id: "mcp-token", class: "font-mono text-2xs text-ink-dim", {TOKEN_MASK} }
                    CopyButton { label: "Copy token", read: copy_token }
                    Button { id: "mcp-regenerate-token", variant: ButtonVariant::Neutral, onclick: regenerate, "Regenerate" }
                }
            }
            div { id: "mcp-connect", class: "flex flex-col gap-2", "data-client": client.id(), "data-transport": transport.id(),
                div { role: "tablist", aria_label: "Agent", class: "flex items-center border-b border-line",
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
                div { role: "radiogroup", aria_label: "Connect over", class: "flex items-center gap-4",
                    for each in Transport::ALL {
                        label { key: "{each.id()}", class: CHECK_LABEL,
                            input {
                                id: "mcp-transport-{each.id()}",
                                r#type: "radio",
                                name: "mcp-transport",
                                class: CHECK,
                                checked: each == transport,
                                onchange: move |_| chosen_transport.set(each),
                            }
                            "{each.label()}"
                        }
                    }
                    span { class: "min-w-0 flex-1 truncate text-2xs text-ink-faint", title: transport.hint(), {transport.hint()} }
                }
                pre { id: "mcp-snippet", class: SNIPPET, "{snippet(client, transport, &current, false)}" }
                div { class: "flex items-center gap-2",
                    Button { id: "mcp-copy-snippet", variant: ButtonVariant::Primary, onclick: copy_snippet, "{copy_label}" }
                    span { id: "mcp-client-hint", class: "min-w-0 text-2xs text-ink-faint", {client.hint()} }
                }
            }
        }
        Section { title: "Recent activity", hint: ACTIVITY_HINT,
            if current.activity.is_empty() {
                p { id: "mcp-activity-empty", class: "text-2xs text-ink-faint", {NO_ACTIVITY_HINT} }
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
        tr { class: "h-row border-b border-line",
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
