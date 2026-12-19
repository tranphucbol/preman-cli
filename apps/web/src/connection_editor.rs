//! A connection's tab (record 134): the bar with its database and its connection string, the
//! fields that are the same string taken apart, the test, the requests that name it, and its
//! YAML.
//!
//! The url is the one value. A field commits by rewriting its span of the url, and the url
//! commits by being read back into the fields, so neither can drift from the other.

use dioxus::prelude::*;
use protocol::connection::url::{self, Database, Tls, UrlParts};
use protocol::connection::{ConnectionTest, ConnectionUse, VariableSource};
use protocol::{DialogAsk, EngineCall};

use crate::bridge;
use crate::connections::{self, database_mark};
use crate::controls::{
    Button, Choice, Field, IconButton, Labelled, Select, TabTrigger, Variant, hint, notice, tone_tag,
};
use crate::dom;
use crate::editor::{CodeEditor, EditorEvent};
use crate::icons::{self, CARET_SIZE, ICON_SIZE, glyph};
use crate::method::{SQL_CLASS, SQL_LABEL};
use crate::model::body::CodeLanguage;
use crate::model::connection::{
    self, Draft, LABEL, NAME, NEW_TITLE, Part, TLS_ENCRYPT, TLS_OFF, TLS_VERIFY, Tested, URL, changed_since,
    default_port_label, in_environment, is_new_tab, literal_password, not_tested_since, password_token, shown_url,
    source_note, source_phrase, tls_value, tls_written_label, typed_url, use_location, uses_through, with_database,
    with_part, with_tls, yaml_of,
};
use crate::model::response::Tone;
use crate::model::tabs::{SubTab, SubTabEntry};
use crate::request_editor::{DocumentBanners, SAVE_LABEL, SAVED_LABEL, load_failure};
use crate::session::{SessionStore, open_node};
use crate::shell::AppearanceStore;
use crate::token_box::{ClickedToken, TokenBox, token_pill};
use crate::workspace::WorkspaceStore;

const SUB_TABS: [SubTabEntry; 3] = [
    SubTabEntry {
        id: SubTab::Connection,
        label: "Connection",
    },
    SubTabEntry {
        id: SubTab::UsedBy,
        label: "Used by",
    },
    SubTabEntry {
        id: SubTab::Yaml,
        label: "YAML",
    },
];

const CONNECTIONS: &str = "Connections";
const URL_LABEL: &str = "Connection string";
const URL_PLACEHOLDER: &str = "Paste a connection string, or fill in the fields";
const DATABASE_LABEL: &str = "Database";
const TEST_LABEL: &str = "Test";
const NAME_LABEL: &str = "Name";
const NAME_PLACEHOLDER: &str = "orders_db";
const LABEL_LABEL: &str = "Label";
const LABEL_PLACEHOLDER: &str = "Optional";
const TLS_LABEL: &str = "TLS";
const BROWSE_LABEL: &str = "Browse";
const LITERAL_WARNING: &str = "This password is written into .postman/connections.yaml, which goes into git.";
const MOVE_LABEL: &str = "Move to personal environment";
const MOVE_NEEDS_PERSONAL: &str = "Select a personal environment to move it";
const BEFORE_TEST: &str = "Test reaches the database once and closes the connection.";
const TESTING: &str = "Testing";
const ENVIRONMENT_CHANGED: &str = "Not tested since the environment changed.";
const CONNECTED: &str = "CONNECTED";
const FAILED: &str = "ERROR";
const NO_USES: &str = "No request names it.";
const LOADING: &str = "Loading";
const NOTHING_LOADED: &str = "Nothing loaded";

const FORM: &str = "grid shrink-0 grid-cols-6 gap-x-3 gap-y-3.5 px-gutter pt-4 pb-3.5";
const NOTE: &str = "text-2xs text-ink-faint";
const NOTE_WARN: &str = "text-2xs text-warn";
const KEY: &str = "text-xs text-ink-faint";
const VALUE: &str = "min-w-0 text-xs text-ink";
const MONO_VALUE: &str = "min-w-0 truncate font-mono text-xs text-ink";

/// The tab of one connection.
#[component]
pub fn ConnectionEditor(node_id: String) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let tab = workspace.tabs.read().get(&node_id).cloned();
    let Some(tab) = tab else {
        return notice(NOTHING_LOADED);
    };
    if tab.loading {
        return notice(LOADING);
    }
    if let Some(error) = &tab.error {
        return load_failure(&error.message, &error.details);
    }
    let Some(saved) = tab.saved.clone() else {
        return notice(NOTHING_LOADED);
    };
    let draft = Draft::of(&tab.data().unwrap_or_default());
    let saved_name = Draft::of(&saved.data).name;
    let fresh = is_new_tab(&node_id);
    let dirty = tab.dirty();
    let environment = connections::environment(session);
    let sub_tab = match tab.sub_tab {
        SubTab::UsedBy | SubTab::Yaml => tab.sub_tab,
        _ => SubTab::Connection,
    };
    let writes = workspace.connection_writes;
    let uses = use_resource(use_reactive!(|saved_name, fresh, environment| async move {
        let _ = writes();
        if fresh || saved_name.is_empty() {
            return Ok(Vec::new());
        }
        bridge::engine::<Vec<ConnectionUse>>(EngineCall::SqlConnectionUsedBy {
            name: saved_name,
            environment,
        })
        .await
        .map_err(|error| error.message)
    }));
    let listed = uses.read().clone();
    let count = listed.as_ref().and_then(|uses| uses.as_ref().ok()).map_or(0, Vec::len);

    let pane = match sub_tab {
        SubTab::UsedBy => {
            rsx! { UsedByPane { name: saved_name.clone(), environment: environment.clone(), uses: listed } }
        }
        SubTab::Yaml => rsx! { ConnectionYaml { draft: draft.clone() } },
        _ => rsx! {
            div { class: "flex min-h-0 flex-1 flex-col overflow-y-auto",
                ConnectionForm { node_id: node_id.clone(), draft: draft.clone(), environment: environment.clone() }
                TestPane { node_id: node_id.clone(), url: draft.url.clone(), environment: environment.clone() }
            }
        },
    };
    rsx! {
        div {
            id: "connection-editor",
            class: "flex min-h-0 flex-1 flex-col",
            "data-node": "{node_id}",
            "data-dirty": "{dirty}",
            ConnectionChrome { name: if fresh { None } else { Some(saved_name.clone()) } }
            DocumentBanners { node_id: node_id.clone(), conflicted: false, orphaned: None }
            ConnectionBar { node_id: node_id.clone(), draft: draft.clone(), dirty, fresh }
            div {
                role: "tablist",
                "aria-label": "Connection sections",
                class: "flex shrink-0 items-center border-b border-line px-gutter",
                for entry in SUB_TABS {
                    TabTrigger {
                        key: "{entry.id.id()}",
                        id: format!("connection-tab-{}", entry.id.id()),
                        group: "connection-sections",
                        label: entry.label,
                        active: entry.id == sub_tab,
                        count: (entry.id == SubTab::UsedBy).then_some(count),
                        onclick: {
                            let node_id = node_id.clone();
                            move |_| {
                                let mut tabs = workspace.tabs;
                                tabs.write().set_sub_tab(&node_id, entry.id);
                            }
                        },
                    }
                }
            }
            div { role: "tabpanel", class: "flex min-h-0 flex-1 flex-col focus:outline-none", {pane} }
        }
    }
}

/// `Connections › orders_db`: where a connection lives. A new one is not named yet.
#[component]
fn ConnectionChrome(name: Option<String>) -> Element {
    rsx! {
        nav { "aria-label": "Location", class: "flex h-tab shrink-0 items-center border-b border-line",
            div { id: "breadcrumb", class: "flex h-full w-full min-w-0 items-center gap-1.5 px-gutter text-sm",
                span { class: "shrink-0 text-ink-dim", "{CONNECTIONS}" }
                {glyph(icons::CARET_RIGHT, CARET_SIZE, "shrink-0 text-glyph")}
                match name {
                    Some(name) => rsx! { span { class: "min-w-0 truncate font-mono font-medium text-ink", "{name}" } },
                    None => rsx! { span { class: "min-w-0 truncate font-medium text-ink", "{NEW_TITLE}" } },
                }
            }
        }
    }
}

fn set(workspace: WorkspaceStore, node_id: &str, key: &str, value: &str) {
    let mut tabs = workspace.tabs;
    tabs.write().set_field(node_id, connection::edit(key, value));
}

/// The database, the connection string, Test and Save.
#[component]
fn ConnectionBar(node_id: String, draft: Draft, dirty: bool, fresh: bool) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let mut clicked = use_signal(|| None::<ClickedToken>);
    let mut typed_length = use_signal(|| 0_usize);
    let database = draft.database();
    let running = workspace
        .connection_tests
        .read()
        .get(&node_id)
        .is_some_and(|tested| tested.outcome.is_none());
    let mut choices: Vec<Choice> = Database::CHOICES
        .into_iter()
        .chain(database.filter(|database| !Database::CHOICES.contains(database)))
        .map(|choice| Choice {
            mark: Some(database_mark(Some(choice.slug()))),
            end: Some(default_port_label(choice)),
            ..Choice::new(choice.slug(), choice.label())
        })
        .collect();
    choices.sort_by_key(|choice| Database::CHOICES.iter().position(|each| each.slug() == choice.value));
    let current = draft.url.clone();
    rsx! {
        div { class: "flex shrink-0 items-center gap-1.5 border-b border-line px-gutter py-2", "data-alert-anchor": "",
            Select {
                id: "connection-kind",
                label: DATABASE_LABEL,
                value: database.map(Database::slug).unwrap_or_default().to_owned(),
                choices,
                placeholder: rsx! {
                    {database_mark(None)}
                    span { "{DATABASE_LABEL}" }
                },
                on_change: {
                    let node_id = node_id.clone();
                    let current = current.clone();
                    move |slug: String| {
                        if let Some(database) = Database::CHOICES.into_iter().find(|each| each.slug() == slug) {
                            set(workspace, &node_id, URL, &with_database(&current, database));
                        }
                    }
                },
            }
            div { class: "relative min-w-0 flex-1",
                Field {
                    id: "connection-url",
                    value: shown_url(&current),
                    placeholder: URL_PLACEHOLDER,
                    label: URL_LABEL,
                    mono: true,
                    on_token: move |token: ClickedToken| clicked.set(Some(token)),
                    on_edit: {
                        let node_id = node_id.clone();
                        let current = current.clone();
                        move |typed: String| {
                            // A url pasted into an empty field fills the fields at once; one typed
                            // a key at a time waits for its commit.
                            let pasted = typed.len() > *typed_length.peek() + 1;
                            typed_length.set(typed.len());
                            if pasted
                                && current.is_empty()
                                && url::parse(&typed).is_some_and(|parts| parts.database.is_some())
                            {
                                set(workspace, &node_id, URL, &typed);
                                spawn(async {
                                    dom::next_frame_within().await;
                                    dom::focus("#connection-url");
                                });
                            }
                        }
                    },
                    on_commit: {
                        let node_id = node_id.clone();
                        let current = current.clone();
                        move |typed: String| {
                            let next = typed_url(typed.trim(), &current);
                            if next != current {
                                set(workspace, &node_id, URL, &next);
                            }
                        }
                    },
                }
                for token in clicked().into_iter() {
                    TokenBox { key: "{token.name}", clicked: token.clone(), on_dismiss: move |()| clicked.set(None) }
                }
            }
            Button {
                id: "connection-test",
                variant: Variant::Primary,
                disabled: current.trim().is_empty() || running,
                onclick: {
                    let node_id = node_id.clone();
                    move |_| connections::test(workspace, session, &node_id)
                },
                {glyph(icons::PLUG, ICON_SIZE, "")}
                "{TEST_LABEL}"
            }
            IconButton {
                id: "connection-save",
                label: if dirty || fresh { SAVE_LABEL } else { SAVED_LABEL },
                disabled: !(dirty || fresh) || draft.name.trim().is_empty() || current.trim().is_empty(),
                onclick: {
                    let node_id = node_id.clone();
                    move |_| session.save(workspace, &node_id)
                },
                {glyph(icons::SAVE, ICON_SIZE, "")}
            }
        }
    }
}

/// Name and label, then the url's parts for its database.
#[component]
fn ConnectionForm(node_id: String, draft: Draft, environment: Option<String>) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let variables = session.variable_writes;
    let current = draft.url.clone();
    let sources = use_resource(use_reactive!(|current, environment| async move {
        let _ = variables();
        if url::token_names(&current).is_empty() {
            return Vec::new();
        }
        bridge::engine::<Vec<VariableSource>>(EngineCall::SqlConnectionSources {
            url: current,
            environment,
        })
        .await
        .unwrap_or_default()
    }));
    let sources = sources.read().clone().unwrap_or_default();
    let parts = draft.parts();
    let whole = url::token_name(draft.url.trim()).map(str::to_owned);
    rsx! {
        div { id: "connection-form", class: FORM,
            div { class: "col-span-3",
                Labelled { label: NAME_LABEL, id: "connection-name",
                    Field {
                        id: "connection-name",
                        value: draft.name.clone(),
                        placeholder: NAME_PLACEHOLDER,
                        label: NAME_LABEL,
                        mono: true,
                        on_commit: {
                            let node_id = node_id.clone();
                            move |typed: String| set(workspace, &node_id, NAME, typed.trim())
                        },
                    }
                }
            }
            div { class: "col-span-3",
                Labelled { label: LABEL_LABEL, id: "connection-label",
                    Field {
                        id: "connection-label",
                        value: draft.label.clone(),
                        placeholder: LABEL_PLACEHOLDER,
                        label: LABEL_LABEL,
                        on_commit: {
                            let node_id = node_id.clone();
                            move |typed: String| set(workspace, &node_id, LABEL, &typed)
                        },
                    }
                }
            }
            if let Some(token) = whole {
                WholeUrl { token, sources: sources.clone(), environment: environment.clone() }
            }
            if let Some(parts) = parts.filter(|parts| parts.database.is_some()) {
                UrlFields { node_id: node_id.clone(), url: draft.url.clone(), parts, sources, environment }
            }
        }
    }
}

/// A url that is one variable: its parts live where the variable does.
#[component]
fn WholeUrl(token: String, sources: Vec<VariableSource>, environment: Option<String>) -> Element {
    let session = use_context::<SessionStore>();
    let source = sources.into_iter().find(|source| source.token == token);
    let phrase = source
        .as_ref()
        .map(|source| source_phrase(source, environment.as_deref()));
    let home = source
        .as_ref()
        .and_then(|source| source.environment.clone())
        .or(environment);
    rsx! {
        div { id: "connection-whole", class: "col-span-6 flex items-center gap-3",
            p { class: "min-w-0 flex-1 text-xs text-ink-dim",
                "The whole connection string is "
                {token_pill(&token)}
                if let Some(phrase) = phrase {
                    " {phrase}"
                }
                "."
            }
            Button {
                id: "connection-edit-variable",
                variant: Variant::Neutral,
                onclick: move |_| connections::edit_variable(session, home.clone()),
                "Edit {token}"
            }
        }
    }
}

/// The url's parts: host and port, user, password and database, TLS; one File for SQLite.
#[component]
fn UrlFields(
    node_id: String,
    url: String,
    parts: UrlParts,
    sources: Vec<VariableSource>,
    environment: Option<String>,
) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let database = parts.database;
    let file = database.is_some_and(Database::is_file);
    let postgres = database.is_some_and(Database::is_postgres);
    let field = |part: Part, span: &'static str, mono: bool| {
        let node_id = node_id.clone();
        let url = url.clone();
        rsx! {
            div { class: span,
                Labelled { label: part.label(), id: part.id(),
                    Field {
                        id: part.id(),
                        value: part.get(&parts),
                        label: part.label(),
                        mono,
                        on_commit: move |typed: String| {
                            if let Some(next) = with_part(&url, part, typed.trim()) {
                                set(workspace, &node_id, URL, &next);
                            }
                        },
                    }
                }
            }
        }
    };
    if file {
        return rsx! {
            {field(Part::File, "col-span-4", true)}
            div { class: "col-span-2 flex items-end",
                Button {
                    id: "connection-browse",
                    variant: Variant::Neutral,
                    onclick: {
                        let node_id = node_id.clone();
                        let url = url.clone();
                        move |_| browse(workspace, node_id.clone(), url.clone())
                    },
                    "{BROWSE_LABEL}"
                }
            }
        };
    }
    let tls = parts.tls();
    let tls_current = tls_value(&tls);
    let mut tls_choices = vec![
        Choice::new(TLS_OFF, "Off"),
        Choice::new(TLS_ENCRYPT, "Encrypt"),
        Choice::new(TLS_VERIFY, "Verify identity"),
    ];
    if let Tls::Written(written) = &tls {
        tls_choices.push(Choice::new(tls_current.clone(), tls_written_label(written)));
    }
    rsx! {
        {field(Part::Host, "col-span-4", true)}
        {field(Part::Port, "col-span-2", true)}
        {field(Part::User, "col-span-2", true)}
        PasswordField {
            node_id: node_id.clone(),
            url: url.clone(),
            parts: parts.clone(),
            sources,
            environment,
        }
        {field(Part::Database, "col-span-2", true)}
        if literal_password(&url) {
            LiteralWarning { node_id: node_id.clone() }
        }
        div { class: "col-span-2",
            Labelled { label: TLS_LABEL, id: "connection-tls",
                Select {
                    id: "connection-tls",
                    label: TLS_LABEL,
                    value: tls_current,
                    choices: tls_choices,
                    full: true,
                    on_change: {
                        let node_id = node_id.clone();
                        let url = url.clone();
                        move |value: String| {
                            if let Some(next) = with_tls(&url, &value) {
                                set(workspace, &node_id, URL, &next);
                            }
                        }
                    },
                }
            }
        }
        if postgres {
            {field(Part::Schema, "col-span-2", true)}
        }
    }
}

fn browse(workspace: WorkspaceStore, node_id: String, url: String) {
    let root = workspace.root.peek().clone();
    spawn(async move {
        let Ok(picked) = bridge::dialog(&DialogAsk::SqliteFile { start_in: root.clone() }).await else {
            return;
        };
        let Some(path) = picked.into_iter().next() else {
            return;
        };
        let relative = root
            .as_deref()
            .and_then(|root| path.strip_prefix(&format!("{}/", root.trim_end_matches('/'))))
            .map_or(path.clone(), str::to_owned);
        if let Some(next) = with_part(&url, Part::File, &relative) {
            set(workspace, &node_id, URL, &next);
        }
    });
}

/// The password: a `{{variable}}` with the layer it comes from, or a literal, masked.
#[component]
fn PasswordField(
    node_id: String,
    url: String,
    parts: UrlParts,
    sources: Vec<VariableSource>,
    environment: Option<String>,
) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let mut clicked = use_signal(|| None::<ClickedToken>);
    let password = parts.password.clone();
    let token = password_token(&parts).map(str::to_owned);
    let literal = !password.is_empty() && token.is_none() && url::token_names(&password).is_empty();
    let note = token.as_ref().and_then(|token| {
        sources
            .iter()
            .find(|source| &source.token == token)
            .map(|source| source_note(source, environment.as_deref()))
    });
    let part = Part::Password;
    rsx! {
        div { class: "relative col-span-2",
            Labelled { label: part.label(), id: part.id(),
                Field {
                    id: part.id(),
                    value: password,
                    label: part.label(),
                    mono: true,
                    secret: literal,
                    on_token: move |token: ClickedToken| clicked.set(Some(token)),
                    on_commit: move |typed: String| {
                        if let Some(next) = with_part(&url, part, &typed) {
                            set(workspace, &node_id, URL, &next);
                        }
                    },
                }
                if let Some((note, warn)) = note {
                    p { id: "connection-password-note", class: if warn { NOTE_WARN } else { NOTE }, "{note}" }
                }
            }
            for token in clicked().into_iter() {
                TokenBox { key: "{token.name}", clicked: token.clone(), on_dismiss: move |()| clicked.set(None) }
            }
        }
    }
}

/// The literal password's warning, and the button that moves it out of the file.
#[component]
fn LiteralWarning(node_id: String) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let environment = connections::environment(session);
    let personal = environment.as_ref().is_some_and(|name| {
        workspace
            .environments
            .read()
            .iter()
            .any(|each| &each.name == name && each.personal)
    });
    rsx! {
        div {
            id: "connection-literal-password",
            role: "status",
            class: "col-span-6 flex items-center gap-3 rounded-sm bg-warn/10 py-1.5 pr-1.5 pl-3",
            p { class: "min-w-0 flex-1 text-xs text-ink", "{LITERAL_WARNING}" }
            if !personal {
                span { class: NOTE, "{MOVE_NEEDS_PERSONAL}" }
            }
            Button {
                id: "connection-move-password",
                variant: Variant::Neutral,
                disabled: !personal,
                onclick: move |_| connections::move_password(workspace, session, &node_id),
                "{MOVE_LABEL}"
            }
        }
    }
}

/// The lower pane, where a request's response sits: what the last test of this url found.
#[component]
fn TestPane(node_id: String, url: String, environment: Option<String>) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let tested: Option<Tested> = workspace.connection_tests.read().get(&node_id).cloned();
    let body = match &tested {
        None => TestBody::Note(BEFORE_TEST.to_owned()),
        Some(tested) if tested.outcome.is_none() => TestBody::Note(TESTING.to_owned()),
        Some(tested) if tested.url != url => TestBody::Note(not_tested_since(
            changed_since(&tested.url, &url).unwrap_or("connection string"),
        )),
        Some(tested) if tested.environment != environment => TestBody::Note(ENVIRONMENT_CHANGED.to_owned()),
        Some(tested) => match tested.outcome.clone() {
            Some(Ok(test)) => TestBody::Done(Box::new(test)),
            Some(Err(message)) => TestBody::Refused(message),
            None => TestBody::Note(TESTING.to_owned()),
        },
    };
    rsx! {
        section { id: "connection-test-pane", class: "flex min-h-40 flex-1 flex-col border-t border-line",
            div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-gutter",
                h3 { class: "text-xs font-medium text-ink", "{TEST_LABEL}" }
                div { class: "flex-1" }
                match &body {
                    TestBody::Done(test) => rsx! {
                        span { id: "connection-test-tag", class: "contents",
                            {tone_tag(if test.ok { CONNECTED } else { FAILED }, if test.ok { Tone::Ok } else { Tone::Danger })}
                        }
                        span { class: "font-mono text-2xs text-ink-dim tabular-nums", "{test.duration_ms} ms" }
                    },
                    TestBody::Refused(_) => rsx! {
                        span { id: "connection-test-tag", class: "contents", {tone_tag(FAILED, Tone::Danger)} }
                    },
                    TestBody::Note(_) => rsx! {},
                }
            }
            match body {
                TestBody::Note(text) => rsx! {
                    div { id: "connection-test-note", class: "contents", {hint(&text)} }
                },
                TestBody::Refused(message) => rsx! {
                    p { id: "connection-test-message", class: "p-gutter text-xs text-ink", "{message}" }
                },
                TestBody::Done(test) if test.ok => rsx! { Reached { test: *test } },
                TestBody::Done(test) => rsx! { Failed { test: *test, environment } },
            }
        }
    }
}

#[derive(Clone, PartialEq)]
enum TestBody {
    Note(String),
    Done(Box<ConnectionTest>),
    Refused(String),
}

/// A passed test: the server, where it was reached, and what TLS did.
#[component]
fn Reached(test: ConnectionTest) -> Element {
    // A SQLite file has no TLS to report, so its row is left off.
    let rows = [
        Some(("Server", test.server.clone().unwrap_or_default(), false)),
        Some(("Reached", test.reached.clone().unwrap_or_default(), true)),
        test.tls.clone().map(|tls| ("TLS", tls, false)),
    ]
    .into_iter()
    .flatten();
    rsx! {
        dl { id: "connection-test-result", class: "grid grid-cols-[9rem_1fr] gap-x-3 gap-y-2 p-gutter",
            for (key , value , mono) in rows {
                Fragment { key: "{key}",
                    dt { class: KEY, "{key}" }
                    dd { class: if mono { MONO_VALUE } else { VALUE }, "{value}" }
                }
            }
        }
    }
}

/// A failed test: the server's message and code, and the variable behind the field it blames.
#[component]
fn Failed(test: ConnectionTest, environment: Option<String>) -> Element {
    let session = use_context::<SessionStore>();
    let variable = test.variable.clone();
    let sentence = variable.as_ref().zip(test.field.as_ref()).map(|(variable, field)| {
        (
            field.clone(),
            variable.token.clone(),
            source_phrase(variable, environment.as_deref()),
        )
    });
    rsx! {
        div { id: "connection-test-failure", class: "flex flex-col items-start gap-1.5 p-gutter",
            p { id: "connection-test-message", class: "text-xs text-ink", "{test.message.clone().unwrap_or_default()}" }
            if let Some(detail) = &test.detail {
                p { id: "connection-test-detail", class: "text-xs text-ink-faint", "{detail}" }
            }
            if let Some((field, token, phrase)) = sentence {
                p { class: "mt-1.5 text-xs text-ink-dim",
                    "The {field} is "
                    {token_pill(&token)}
                    " {phrase}."
                }
            }
            if let Some(variable) = variable {
                Button {
                    id: "connection-edit-variable",
                    variant: Variant::Neutral,
                    class: "mt-1",
                    onclick: {
                        let home = variable.environment.clone().or(environment.clone());
                        move |_| connections::edit_variable(session, home.clone())
                    },
                    "Edit {variable.token}"
                }
            }
        }
    }
}

/// The requests that name the connection, as written or through a variable in this environment.
#[component]
fn UsedByPane(name: String, environment: Option<String>, uses: Option<Result<Vec<ConnectionUse>, String>>) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let Some(uses) = uses else {
        return hint(LOADING);
    };
    let uses = match uses {
        Ok(uses) => uses,
        Err(message) => return rsx! { p { class: "p-gutter text-xs text-danger", "{message}" } },
    };
    if uses.is_empty() {
        return hint(NO_USES);
    }
    let through = uses_through(&uses);
    rsx! {
        div { id: "connection-used-by", class: "flex min-h-0 flex-1 flex-col overflow-y-auto py-1",
            ul { class: "flex flex-col",
                for used in uses.iter().cloned() {
                    li { key: "{used.id}",
                        button {
                            r#type: "button",
                            class: "flex h-row w-full min-w-0 items-center gap-2 pr-gutter text-left hover:bg-hover",
                            "data-request": "{used.id}",
                            onclick: {
                                let id = used.id.clone();
                                move |_| open_node(workspace, &id)
                            },
                            span { class: "shrink-0 pr-1 text-right font-mono text-2xs {SQL_CLASS}", style: "width: 7ch", "{SQL_LABEL}" }
                            span { class: "min-w-0 flex-1 truncate text-xs text-ink", "{used.name}" }
                            span { class: "shrink-0 text-2xs text-ink-faint", "{use_location(&used)}" }
                        }
                    }
                }
            }
            if let Some(token) = through {
                p { id: "connection-used-by-note", class: "mt-2 pr-gutter text-xs text-ink-faint", style: "padding-left: calc(7ch + 0.75rem)",
                    "Requests that write "
                    {token_pill(&token)}
                    " count here when "
                    span { class: "font-mono", "{token}" }
                    " is "
                    span { class: "font-mono", "{name}" }
                    " {in_environment(environment.as_deref())}."
                }
            }
        }
    }
}

/// The entry as the file holds it, a literal password masked. Read only: the fields write it.
#[component]
fn ConnectionYaml(draft: Draft) -> Element {
    let store = use_context::<AppearanceStore>();
    let variant = use_memo(move || (store.preferences)().theme().variant);
    let shown = Draft {
        url: shown_url(&draft.url),
        ..draft
    };
    let read_only = use_signal(|| true);
    rsx! {
        CodeEditor {
            doc: yaml_of(&shown),
            variant,
            language: CodeLanguage::Yaml,
            read_only,
            on_event: move |_: EditorEvent| {},
        }
    }
}
