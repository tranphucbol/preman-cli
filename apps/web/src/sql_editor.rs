//! A SQL request's editor (record 131): the connection it runs on, the query, and how much it may
//! read and change.
//!
//! Every edit goes through the tab's field edits like any other request's, so the YAML keeps every
//! byte the editor did not touch (record 069).

use std::rc::Rc;

use dioxus::prelude::*;
use futures_util::FutureExt;
use protocol::connection::url::token_name;
use protocol::{EngineCall, SqlTarget};
use serde_json::Value;

use crate::body_preview::NO_ENVIRONMENT_LABEL;
use crate::brand::{UNKNOWN_GLYPH, brand, brand_class, brand_glyph};
use crate::bridge;
use crate::connections::{self, database_mark};
use crate::controls::{Button, CopyButton, CopyRead, Field, IconButton, Labelled, Switch, Variant};
use crate::dom;
use crate::editor::{self, CodeEditor, EditorEvent, FormatReply};
use crate::icons::{self, ICON_SIZE, glyph};
use crate::model::body::CodeLanguage;
use crate::model::connection::place_reach;
use crate::model::kafka::{number_or_text, text_or_absent};
use crate::model::request::edit;
use crate::model::runs::RequestStatus;
use crate::model::sql::{
    DEFAULT_ROW_LIMIT, DEFAULT_TIMEOUT_MS, QUERY_TIMEOUT_MS, ROW_LIMIT, SCHEMA, brand_after_run, edit_connection,
    edit_mutations, edit_query, read_connection, read_mutations, read_query, read_setting, server_of, setting_path,
};
use crate::model::tabs::{SubTab, SubTabEntry};
use crate::request_editor::{SAVE_LABEL, SAVED_LABEL, apply};
use crate::session::{Failure, SessionStore};
use crate::shell::AppearanceStore;
use crate::token_box::{ClickedToken, TokenBox, session_environment};
use crate::workspace::WorkspaceStore;

pub const SQL_SUB_TABS: [SubTabEntry; 4] = [
    SubTabEntry {
        id: SubTab::Body,
        label: "Query",
    },
    SubTabEntry {
        id: SubTab::Scripts,
        label: "Scripts",
    },
    SubTabEntry {
        id: SubTab::Settings,
        label: "Settings",
    },
    SubTabEntry {
        id: SubTab::Yaml,
        label: "YAML",
    },
];

const CONNECTION_PLACEHOLDER: &str = "orders_db";
const QUERY_PLACEHOLDER: &str = "SELECT * FROM orders WHERE id = {{orderId}}";
const RUN_LABEL: &str = "Run";
const CANCEL_LABEL: &str = "Cancel";
const PICK_CONNECTION_LABEL: &str = "Pick a connection";
const NO_CONNECTIONS: &str = "No connections yet.";
const NEW_CONNECTION: &str = "New connection";
const EDIT_CONNECTION: &str = "Edit connection";
/// The chip where no database is known ahead of a run.
const UNKNOWN_DIALECT: &str = "SQL";
/// The chip where an unset variable or an empty field leaves no database to name.
const NOT_SET: &str = "Not set";
const READING_TARGET: &str = "Reading the connection";
const HEADING: &str = "text-xs font-medium text-ink";
const QUERY_HEADING: &str = "Query";
const FORMAT_LABEL: &str = "Format (⇧⌥F)";
const COPY_QUERY_LABEL: &str = "Copy query";
const NOTE: &str = "text-2xs text-ink-faint";
const WRITES_TITLE: &str = "Allow writes";
const WRITES_DETAIL: &str =
    "A statement that changes data runs in a transaction you commit or roll back. Off, the server refuses it.";
const ROW_LIMIT_HINT: &str = "Rows past this are cut, and the result says so. 0 keeps every row.";
const TIMEOUT_HINT: &str = "The server stops the statement after this. 0 waits forever.";
const SCHEMA_HINT: &str = "Postgres only: where unqualified names resolve.";

/// The bar over a SQL request: the database it reaches, the connection and Run.
#[component]
pub fn SqlRequestBar(node_id: String, data: Value, dirty: bool) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let running = session.runs.read().running_for(&node_id).map(|run| run.run_id.clone());
    let connection = read_connection(&data);
    let mut picking = use_signal(|| false);
    let mut clicked = use_signal(|| None::<ClickedToken>);
    let places = workspace.connections.read().clone();
    let environment = connections::environment(session);
    // The connection a `{{db}}` names in the environment, so the picker marks the one a run reaches.
    let mut reached = use_signal(|| None::<String>);
    let current = if token_name(&connection).is_some() {
        reached()
    } else {
        Some(connection.trim().to_owned())
    };
    let mut open_picker = {
        let node_id = node_id.clone();
        let connection = connection.clone();
        let environment = environment.clone();
        move || {
            picking.set(true);
            if token_name(&connection).is_none() {
                return;
            }
            let call = EngineCall::SqlTarget {
                connection: connection.clone(),
                environment: environment.clone(),
                at: Some(node_id.clone()),
            };
            spawn(async move {
                let answer = bridge::engine::<SqlTarget>(call).await;
                reached.set(answer.ok().and_then(|target| target.connection));
            });
        }
    };
    rsx! {
        div { class: "flex shrink-0 items-center gap-1.5 border-b border-line px-gutter py-2",
            "data-alert-anchor": "",
            SqlTargetChip { node_id: node_id.clone(), connection: connection.clone() }
            div { class: "relative flex min-w-0 flex-1 items-center gap-1",
                div { class: "min-w-0 flex-1",
                    Field {
                        id: "sql-connection",
                        value: connection.clone(),
                        placeholder: CONNECTION_PLACEHOLDER,
                        label: "Connection",
                        mono: true,
                        on_token: move |token: ClickedToken| clicked.set(Some(token)),
                        on_commit: {
                            let node_id = node_id.clone();
                            let current = connection.clone();
                            move |typed: String| {
                                if typed != current {
                                    apply(workspace, &node_id, vec![edit_connection(&typed)]);
                                }
                            }
                        },
                    }
                }
                for token in clicked().into_iter() {
                    TokenBox { key: "{token.name}", clicked: token.clone(), on_dismiss: move |()| clicked.set(None) }
                }
                IconButton {
                    id: "sql-connections",
                    label: PICK_CONNECTION_LABEL,
                    active: picking(),
                    onclick: move |_| {
                        if *picking.peek() {
                            picking.set(false);
                        } else {
                            open_picker();
                        }
                    },
                    {glyph(icons::CARET_DOWN, ICON_SIZE, "")}
                }
                if picking() {
                    div { class: "fixed inset-0 z-menu", onclick: move |_| picking.set(false) }
                    div {
                        id: "sql-connection-list",
                        role: "listbox",
                        "aria-label": PICK_CONNECTION_LABEL,
                        tabindex: "-1",
                        class: "surface-enter absolute top-full right-0 z-menu mt-1 flex max-h-80 w-[32rem] flex-col overflow-y-auto rounded-popover border border-line-strong bg-panel p-1 shadow-popover focus:outline-none",
                        // The list takes focus so Escape reaches it: WebKit leaves a clicked button unfocused.
                        onmounted: move |event| async move {
                            let _ = event.set_focus(true).await;
                        },
                        onkeydown: move |event| {
                            if event.key() == Key::Escape {
                                picking.set(false);
                            }
                        },
                        if places.is_empty() {
                            p { class: "px-2 py-1.5 {NOTE}", "{NO_CONNECTIONS}" }
                        }
                        for place in places.iter().cloned() {
                            div {
                                key: "{place.name}",
                                role: "option",
                                "aria-selected": "{current.as_deref() == Some(place.name.as_str())}",
                                "data-connection": "{place.name}",
                                class: "group grid grid-cols-[1.25rem_minmax(0,1fr)_auto_1.75rem] items-center gap-2 rounded-sm pl-2 hover:bg-hover aria-selected:bg-hover",
                                button {
                                    r#type: "button",
                                    class: "col-span-3 grid grid-cols-subgrid items-center py-1.5 text-left",
                                    title: "{place.url}",
                                    onclick: {
                                        let node_id = node_id.clone();
                                        let name = place.name.clone();
                                        move |_| {
                                            apply(workspace, &node_id, vec![edit_connection(&name)]);
                                            picking.set(false);
                                        }
                                    },
                                    {database_mark(if place.missing.is_empty() { place.database.as_deref() } else { None })}
                                    span { class: "flex min-w-0 flex-col",
                                        span { class: "truncate font-mono text-xs text-ink", "{place.name}" }
                                        if let Some(label) = &place.label {
                                            span { class: "truncate text-2xs text-ink-faint", "{label}" }
                                        }
                                    }
                                    match place_reach(&place, environment.as_deref()) {
                                        Ok(reach) => rsx! { span { class: "truncate text-right font-mono text-2xs text-ink-faint", "{reach}" } },
                                        Err(why) => rsx! { span { class: "truncate text-right text-2xs text-warn", "{why}" } },
                                    }
                                }
                                if current.as_deref() == Some(place.name.as_str()) {
                                    IconButton {
                                        id: "sql-connection-edit",
                                        label: EDIT_CONNECTION,
                                        onclick: {
                                            let name = place.name.clone();
                                            move |_| {
                                                picking.set(false);
                                                connections::open(workspace, session, &name);
                                            }
                                        },
                                        {glyph(icons::RENAME, ICON_SIZE, "")}
                                    }
                                }
                            }
                        }
                        div { class: "-mx-1 my-1 h-px bg-line", role: "separator" }
                        button {
                            r#type: "button",
                            id: "sql-connection-new",
                            class: "flex h-control w-full items-center gap-2 rounded-sm px-2 text-left text-xs text-ink-dim hover:bg-hover hover:text-ink",
                            onclick: move |_| {
                                picking.set(false);
                                connections::create(workspace);
                            },
                            {glyph(icons::ADD, ICON_SIZE, "")}
                            "{NEW_CONNECTION}"
                        }
                    }
                }
            }
            if let Some(run_id) = running {
                Button {
                    id: "request-cancel",
                    variant: Variant::Danger,
                    onclick: move |_| session.cancel(&run_id),
                    {icons::cancel()}
                    "{CANCEL_LABEL}"
                }
            } else {
                Button {
                    id: "request-send",
                    variant: Variant::Primary,
                    // From the editor, so a write waits for Commit or Roll back instead of
                    // rolling back by itself.
                    onclick: {
                        let node_id = node_id.clone();
                        move |_| session.send_from_editor(workspace, &node_id)
                    },
                    {icons::send()}
                    "{RUN_LABEL}"
                }
            }
            IconButton {
                id: "request-save",
                label: if dirty { SAVE_LABEL } else { SAVED_LABEL },
                disabled: !dirty,
                onclick: {
                    let node_id = node_id.clone();
                    move |_| session.save(workspace, &node_id)
                },
                {glyph(icons::SAVE, ICON_SIZE, "")}
            }
        }
    }
}

/// The database a request reaches in the session's environment: its logo and its name, with a
/// card on hover or focus that walks the variables to the url (record 133). The engine resolves;
/// the page only draws what it answers.
#[component]
fn SqlTargetChip(node_id: String, connection: String) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let mut session = use_context::<SessionStore>();
    let environment = session_environment(session);
    // A catalog push is how an edited connections.yaml or environment reaches the chip; the write
    // counter is how a variable written from the token box reaches it first.
    let revision = Rc::as_ptr(&workspace.tree.read()) as usize;
    let writes = (session.variable_writes)();
    let mut target = use_signal(|| None::<Result<SqlTarget, String>>);
    let mut asked = use_signal(|| 0_u32);
    let question = (
        connection.clone(),
        environment.clone(),
        node_id.clone(),
        revision,
        writes,
    );
    use_effect(use_reactive!(|question| {
        let (connection, environment, at, _, _) = question;
        asked += 1;
        let mine = *asked.peek();
        spawn(async move {
            let answer = bridge::engine::<SqlTarget>(EngineCall::SqlTarget {
                connection,
                environment,
                at: Some(at),
            })
            .await;
            if *asked.peek() == mine {
                target.set(Some(answer.map_err(|error| error.message)));
            }
        });
    }));

    // A run that finishes while the chip is up names the server it reached; one from before the
    // chip mounted may have run in another environment, so it teaches nothing.
    let finished = session
        .runs
        .read()
        .latest_for(&node_id)
        .filter(|run| run.status == RequestStatus::Done)
        .map(|run| (run.run_id.clone(), run.body.as_ref().and_then(server_of)));
    let mut seen = use_signal(|| finished.as_ref().map(|(run_id, _)| run_id.clone()));
    let learned = (finished, (connection.clone(), environment.clone()));
    use_effect(use_reactive!(|learned| {
        let (finished, memory_key) = learned;
        let Some((run_id, server)) = finished else { return };
        if seen.peek().as_ref() == Some(&run_id) {
            return;
        }
        seen.set(Some(run_id));
        if let Some(server) = server {
            session.sql_servers.write().insert(memory_key, server);
        }
    }));

    let server = session
        .sql_servers
        .read()
        .get(&(connection.clone(), environment.clone()))
        .cloned();
    let known = target.read().clone();
    let answered = known.as_ref().and_then(|answer| answer.as_ref().ok());
    let slug = server
        .as_deref()
        .and_then(brand_after_run)
        .or_else(|| answered.and_then(|target| target.brand.as_deref()));
    let unset = connection.trim().is_empty() || answered.is_some_and(|target| !target.missing.is_empty());
    let name = if unset && server.is_none() {
        NOT_SET
    } else {
        brand_label(slug)
    };
    let shown = if unset && server.is_none() { None } else { slug };
    let in_environment = environment
        .as_deref()
        .map_or_else(|| format!(" with {NO_ENVIRONMENT_LABEL}"), |name| format!(" in {name}"));
    rsx! {
        div {
            id: "sql-target",
            class: "group relative flex h-control shrink-0 items-center gap-1.5 rounded-sm px-1.5 focus:outline-none focus-visible:ring-1 focus-visible:ring-accent",
            tabindex: "0",
            "data-brand": shown.unwrap_or(UNKNOWN_GLYPH),
            "aria-describedby": "sql-target-card",
            {brand_glyph(shown, ICON_SIZE, "")}
            span { id: "sql-target-name", class: "text-xs font-medium {brand_class(shown)}", "{name}" }
            div {
                id: "sql-target-card",
                role: "tooltip",
                class: "absolute top-full left-0 z-menu mt-1 hidden w-96 flex-col gap-1.5 rounded-popover border border-line-strong bg-panel p-2.5 shadow-popover group-hover:flex group-focus-within:flex",
                match &known {
                    None => rsx! { p { class: NOTE, "{READING_TARGET}" } },
                    Some(Err(message)) => rsx! { p { class: "text-2xs text-danger", "{message}" } },
                    Some(Ok(target)) => rsx! {
                        if let Some(resolved) = &target.connection {
                            p { class: "flex items-baseline gap-2",
                                span { class: "truncate font-mono text-xs text-ink", "{resolved}" }
                                if let Some(label) = &target.label {
                                    span { class: "truncate text-2xs text-ink-dim", "{label}" }
                                }
                            }
                        }
                        for hop in target.hops.iter() {
                            p { key: "{hop.token}", "data-hop": "{hop.token}", class: "flex items-baseline gap-1.5 text-2xs text-ink-dim",
                                span { class: "font-mono text-ink", "{{{{{hop.token}}}}}" }
                                span { "is" }
                                span { class: "min-w-0 truncate font-mono text-ink", "{hop.value}" }
                                span { class: "shrink-0", "from {hop.scope}" }
                            }
                        }
                        for name in target.missing.iter() {
                            p { key: "{name}", "data-missing": "{name}", class: "text-2xs text-warn",
                                span { class: "font-mono", "{{{{{name}}}}}" }
                                " is not set{in_environment}"
                            }
                        }
                        if let Some(url) = &target.url {
                            p { class: "truncate font-mono text-2xs text-ink-dim", title: "{url}", "{url}" }
                        }
                        if let Some(problem) = &target.problem {
                            p { class: "text-2xs text-ink-dim", "{problem}" }
                        }
                        if let Some(server) = &server {
                            p { class: NOTE, "The last run here reached {server}." }
                        }
                    },
                }
            }
        }
    }
}

fn brand_label(slug: Option<&str>) -> &'static str {
    slug.and_then(brand).map_or(UNKNOWN_DIALECT, |mark| mark.name)
}

/// The statement, in the SQL editor with the workspace's variables.
#[component]
pub fn SqlQueryPane(node_id: String, data: Value) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let store = use_context::<AppearanceStore>();
    let variant = use_memo(move || (store.preferences)().theme().variant);
    let mut format_requests = use_signal(|| 0u32);
    let mut format_reply = use_signal(|| None::<FormatReply>);
    let query = read_query(&data);
    let connection = read_connection(&data);
    let current = query.clone();
    let read: CopyRead = {
        let node_id = node_id.clone();
        Callback::new(move |()| {
            let node_id = node_id.clone();
            async move {
                editor::flush();
                dom::sleep(0).await;
                let data = workspace.tabs.peek().get(&node_id)?.data()?;
                Some(read_query(&data))
            }
            .boxed_local()
        })
    };
    rsx! {
        div { id: "sql-query", class: "flex min-h-0 flex-1 flex-col",
            div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-gutter",
                span { class: NOTE, "{QUERY_HEADING}" }
                div { class: "ml-auto flex shrink-0 items-center gap-1",
                    IconButton {
                        id: "sql-format",
                        label: FORMAT_LABEL,
                        onclick: move |_| format_requests += 1,
                        {glyph(icons::FORMAT, ICON_SIZE, "")}
                    }
                    CopyButton { label: COPY_QUERY_LABEL, read }
                }
            }
            CodeEditor {
                doc: query,
                variant,
                language: CodeLanguage::Sql,
                placeholder: QUERY_PLACEHOLDER,
                format: true,
                format_requests,
                format_reply,
                on_event: move |event: EditorEvent| match event {
                    EditorEvent::Commit { doc } if doc != current => {
                        apply(workspace, &node_id, vec![edit_query(&doc)]);
                    }
                    EditorEvent::FormatRequest { serial, text } => {
                        let call = EngineCall::SqlFormat {
                            text,
                            connection: connection.clone(),
                            environment: session_environment(session),
                            at: Some(node_id.clone()),
                        };
                        let node_id = node_id.clone();
                        spawn(async move {
                            let text = match bridge::engine::<String>(call).await {
                                Ok(text) => Some(text),
                                Err(error) => {
                                    session.fail_on(&node_id, Failure {
                                        message: error.message,
                                        details: error.details,
                                        source: None,
                                        request: None,
                                    });
                                    None
                                }
                            };
                            format_reply.set(Some(FormatReply { serial, text }));
                        });
                    }
                    _ => {}
                },
            }
        }
    }
}

/// The request's `settings`: writes, the row limit, the timeout and the Postgres schema.
#[component]
pub fn SqlSettings(node_id: String, data: Value) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let writes = read_mutations(&data);
    rsx! {
        div { id: "sql-settings", class: "flex flex-col gap-3",
            h3 { class: HEADING, "Statement" }
            Switch {
                id: "sql-writes",
                title: WRITES_TITLE,
                detail: WRITES_DETAIL,
                checked: writes,
                on_change: {
                    let node_id = node_id.clone();
                    move |on: bool| {
                        if on != writes {
                            apply(workspace, &node_id, vec![edit_mutations(on)]);
                        }
                    }
                },
            }
            div { class: "flex flex-wrap items-start gap-3",
                div { class: "w-40",
                    SettingField {
                        node_id: node_id.clone(),
                        id: "sql-row-limit",
                        label: "Row limit",
                        hint: ROW_LIMIT_HINT,
                        value: read_setting(&data, ROW_LIMIT),
                        placeholder: DEFAULT_ROW_LIMIT,
                        key_name: ROW_LIMIT,
                        number: true,
                    }
                }
                div { class: "w-40",
                    SettingField {
                        node_id: node_id.clone(),
                        id: "sql-timeout",
                        label: "Timeout (ms)",
                        hint: TIMEOUT_HINT,
                        value: read_setting(&data, QUERY_TIMEOUT_MS),
                        placeholder: DEFAULT_TIMEOUT_MS,
                        key_name: QUERY_TIMEOUT_MS,
                        number: true,
                    }
                }
                div { class: "w-56",
                    SettingField {
                        node_id: node_id.clone(),
                        id: "sql-schema",
                        label: "Schema",
                        hint: SCHEMA_HINT,
                        value: read_setting(&data, SCHEMA),
                        placeholder: "public",
                        key_name: SCHEMA,
                        number: false,
                    }
                }
            }
        }
    }
}

/// One key of `settings`, taken away when emptied so the engine's default applies.
#[component]
fn SettingField(
    node_id: String,
    id: &'static str,
    label: &'static str,
    hint: &'static str,
    value: String,
    placeholder: &'static str,
    key_name: &'static str,
    number: bool,
) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let current = value.clone();
    rsx! {
        Labelled { label, id, hint: hint.to_owned(),
            Field {
                id,
                value,
                placeholder,
                label,
                mono: true,
                on_commit: move |typed: String| {
                    if typed != current {
                        let next = if number { number_or_text(&typed) } else { text_or_absent(&typed) };
                        apply(workspace, &node_id, vec![edit(setting_path(key_name), next)]);
                    }
                },
            }
        }
    }
}
