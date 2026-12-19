//! `panes/RequestEditor.tsx`: one request's draft, edited field by field.
//!
//! Every edit is a `FieldEdit` on the open tab (`stores/tabs.ts`), projected over the saved document
//! for display; nothing reaches the engine until Save or Send. What is left out this round, and why,
//! is in `docs/migration/handoff/desktop-round-3.md`: the command aside, the protos pane, the token box and
//! the body preview all need engine answers the stub does not give.

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use futures_util::FutureExt;
use protocol::{
    CatalogNode, DialogAsk, EngineCall, FieldEdit, MessageShape, MethodChoices, PathStep, ProtoOrigin, RunArgs,
    SchemaDescription, SchemaFailure, SpecHealth, TextKind,
};
use serde_json::Value;

use crate::body_preview::BodyPreview;
use crate::bridge;
use crate::controls::{
    Banner, BannerPresence, BannerTone, Button, CellField, Choice, CopyButton, CopyRead, FIELD_LEAD_BUTTON, Field,
    IconButton, Labelled, Select, TabTrigger, Tier, Variant, notice,
};
use crate::editor::{CodeEditor, EditorEvent, Unresolved};
use crate::icons::{self, CARET_SIZE, ICON_SIZE, glyph};
use crate::kafka_editor::{
    KAFKA_CONSUMER_SUB_TABS, KAFKA_PRODUCER_SUB_TABS, KafkaAuthPane, KafkaMessagePane, KafkaReadPane, KafkaRequestBar,
    KafkaSettings,
};
use crate::key_value_grid::KeyValueGrid;
use crate::method::method_class;
use crate::model::auth::{
    API_KEY_IN_HEADER, API_KEY_IN_QUERY, AuthChoice, AuthScheme, CredentialField, INHERIT_LABEL, INHERIT_VALUE,
    auth_override, credential_value, edit_auth_choice, edit_credential, edit_credential_removed, has_credentials,
    inherited_auth, read_auth, scheme_label,
};
use crate::model::body::CodeLanguage;
use crate::model::breadcrumb::{ancestors, breadcrumb_path};
use crate::model::command::{HIDE_LABEL, command_title, draft_of, format_for};
use crate::model::format::format_json_template;
use crate::model::kafka::{HEADERS as KAFKA_HEADERS_FIELD, message_base};
use crate::model::palette::{
    FAILED_GROUP, PaletteItem, PaletteKind, PickerNotice, RowAction, method_choice_id, method_items, picker_notice,
    proto_failure,
};
use crate::model::reflection::{
    ASK_AGAIN_ID, CHOOSE_PROTO_ID, Reflected, reflected_items, reflection_failure, request_streams,
};
use crate::model::request::{
    BodyType, HTTP_METHODS, Pair, PairList, ScriptSlot, edit, edit_grpc_authority, edit_grpc_tls, edit_pair_added,
    edit_pair_enabled, edit_pair_key, edit_pair_removed, edit_pair_value, edit_script, field, form_field,
    has_descriptor, is_grpc, is_json_body, is_kafka, is_kafka_consumer, is_sql, is_text_form, lacks_method,
    read_body_type, read_grpc_url, read_method, read_pairs, read_scripts, read_settings, read_text, script_phase,
    script_types, steps, uses_reflection, value_at,
};
use crate::model::suggest::ScriptContext;
use crate::model::tabs::{BodyView, SubTab, SubTabEntry, resolve_sub_tab};
use crate::open_file::open_file;
use crate::pair_preview::ParamsPreview;
use crate::palette::{PaletteDialog, PaletteIds};
use crate::proto_chip::{ProtoChip, Reflection, ask_reflection, choose_proto, reflected_for};
use crate::proto_failure::ProtoFailureView;
use crate::session::{Ask, Failure, FailureSource, Overlay, SessionStore, open_node, take_theirs};
use crate::shell::AppearanceStore;
use crate::sql_editor::{SQL_SUB_TABS, SqlQueryPane, SqlRequestBar, SqlSettings};
use crate::token_box::{Anchor, ClickedToken, TokenBox};
use crate::workspace::WorkspaceStore;
use crate::{dom, editor};

const LOADING: &str = "Loading.";
const CHANGED_ON_DISK: &str = "This file changed on disk while you were editing it.";
const DELETED_ON_DISK: &str = "This file was deleted while you were editing it.";
const ORPHANED_MESSAGE: &str = "This file is gone from disk. Saving will write it back.";
const NOTHING_LOADED: &str = "Nothing loaded.";
const URL_PLACEHOLDER: &str = "{{base_url}}/path";
/// The names the fixtures and the docs use, so the empty field shows the form the parser reads.
const AUTHORITY_PLACEHOLDER: &str = "{{grpc_url}}";
const METHOD_PATH_PLACEHOLDER: &str = "package.Service.Method";
const TLS_PINNED_LABEL: &str = "grpcs:// with TLS pinned on; no port means :443. Click to let the target decide.";
const TLS_UNPINNED_LABEL: &str =
    "No scheme. TLS decided by the target (:443, or a known TLS host). Click to pin grpcs://.";
const PICK_METHOD_LABEL: &str = "Pick a method";
/// Said instead of `cannot parse methodPath ""`: there is nothing wrong to parse, only something
/// not chosen yet.
// One sentence in the message: a banner's detail line is set in mono for error text.
const PICK_METHOD_FIRST: &str = "Pick a method first. This request names no gRPC method, so there is nothing to send.";
const MANAGE_PROTOS_LABEL: &str = "Manage protos";
pub(crate) const SAVE_LABEL: &str = "Save (Cmd+S)";
pub(crate) const SAVED_LABEL: &str = "Saved";
const SECTION_HEADING: &str = "text-2xs font-medium tracking-wide text-ink-dim uppercase";
const ACTION_GROUP: &str = "ml-auto flex shrink-0 items-center gap-1";
const COPIED_LABEL: &str = "Copied";
const COPY_FEEDBACK_MS: u32 = 1500;

const HTTP_SUB_TABS: [SubTabEntry; 7] = [
    SubTabEntry {
        id: SubTab::Params,
        label: "Params",
    },
    SubTabEntry {
        id: SubTab::Auth,
        label: "Auth",
    },
    SubTabEntry {
        id: SubTab::Headers,
        label: "Headers",
    },
    SubTabEntry {
        id: SubTab::Body,
        label: "Body",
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
const GRPC_SUB_TABS: [SubTabEntry; 5] = [
    SubTabEntry {
        id: SubTab::Params,
        label: "Metadata",
    },
    SubTabEntry {
        id: SubTab::Body,
        label: "Message",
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

const AUTH_TYPE_HINT: &str = "Inheriting means the nearest parent that declares auth supplies it.";
const DELETE_AUTH_WARNING: &str =
    "Inheriting is the absence of an auth block, so the credentials below are removed. Save to write it.";
const EXTRA_HEADING: &str = "Other credentials in this file";
const EXTRA_NOTE: &str = "Kept and written back untouched. This scheme does not read them.";
const NO_INHERITED_AUTH: &str = "No parent declares auth, so this request is sent unauthenticated.";
const PARENT_OPTED_OUT: &str = "That parent opted out, so this request is sent unauthenticated.";
const NO_AUTH_TYPE: &str = "noauth";
const AUTHORED_PREFIX: &str = "Not sent: ";
const OVERRIDE_REMEDY: &str = "Set Type to Inherit from parent on the Auth tab to send this header instead.";
const OVERRIDE_REMEDY_INHERITED: &str = "Set Type to No Auth on the Auth tab to send this header instead.";

const BODY_VIEWS: [(BodyView, &str); 2] = [(BodyView::Edit, "Edit"), (BodyView::Preview, "Preview")];
const NO_BODY_NOTICE: &str = "No body is sent.";
const BEAUTIFY_LABEL: &str = "Beautify";
const BEAUTIFY_REFUSED: &str = "Beautify left this body as it is.";
const COPY_BODY_LABEL: &str = "Copy request body";
const COPY_MESSAGE_LABEL: &str = "Copy message";
const MESSAGE_HINT: &str = "The request message, as JSON. {{tokens}} interpolate before the call.";
const GENERATE_LABEL: &str = "Generate example";
const METHOD_PATH_HINT: &str = "Set a method path first. The example comes from its proto.";
const STREAM_MESSAGE_HINT: &str = "An array sends each item as a message.";
const REPLACE_MESSAGE_WARNING: &str = "The example is generated from the proto, so whatever is in the message now is replaced. Nothing is written to disk until you save.";
const FILE_PLACEHOLDER: &str = "upload/receipt.txt";
const SECTION_LABEL: &str = "shrink-0 border-y border-line bg-panel px-gutter py-1 font-mono text-2xs text-ink-dim";

const NO_SCRIPT_PHASES: &str = "This request kind has no script phases.";
const SCRIPT_PLACEHOLDER: &str = "pm.test(\"it works\", () => { ... })";
const PHASE_CLASS: &str = "group flex h-row shrink-0 items-center gap-2 px-gutter text-left text-xs hover:bg-hover data-[state=active]:bg-selected focus:outline-none";
const PHASE_LABEL_CLASS: &str = "truncate group-hover:text-ink group-data-[state=active]:text-ink";

const NAME_HINT: &str = "Renaming here does not rename the file.";
const DESCRIPTION_HINT: &str = "Markdown, kept as written.";
const PROTO_HINT: &str = "Relative to this request file.";
const PROTO_PLACEHOLDER: &str = "../../proto/service.proto";
const EMBEDDED_DESCRIPTOR: &str =
    "This request carries an embedded descriptor, so it runs without the proto file. preman never rewrites it.";
const NO_DESCRIPTOR: &str = "No embedded descriptor. The proto file above is how this method is resolved.";
const NO_SETTINGS: &str = "None set, so core applies its defaults.";

/// The id a sub-tab is reachable by in e2e: `request-tab-<id>`.
fn sub_tab_id(tab: SubTab) -> &'static str {
    tab.id()
}

fn script_label(r#type: &str) -> &str {
    match r#type {
        "prerequest" => "Pre-request",
        "beforeInvoke" => "Before invoke",
        "test" => "After response",
        "beforeProduce" => "Before produce",
        "afterProduce" => "After produce",
        "beforeConsume" => "Before consume",
        "afterConsume" => "After consume",
        other => other,
    }
}

/// `apply` in `RequestEditor.tsx`: every edit lands on the tab, in order.
pub(crate) fn apply(workspace: WorkspaceStore, node_id: &str, edits: Vec<FieldEdit>) {
    let mut tabs = workspace.tabs;
    let mut tabs = tabs.write();
    for change in edits {
        tabs.set_field(node_id, change);
    }
}

fn set_text(workspace: WorkspaceStore, node_id: &str, path: &[&str], value: String) {
    apply(workspace, node_id, vec![edit(steps(path), Some(Value::String(value)))]);
}

/// `commit`: a field that did not change is not an edit, and must not dirty the tab.
fn commit(workspace: WorkspaceStore, node_id: &str, path: &[&str], current: &str, next: String) {
    if next != current {
        set_text(workspace, node_id, path, next);
    }
}

/// The draft as the window holds it now, after the focused editor has committed.
async fn current_text(workspace: WorkspaceStore, node_id: &str, path: &[&str]) -> Option<String> {
    editor::flush();
    dom::sleep(0).await;
    let tabs = workspace.tabs.peek();
    let tab = tabs.get(node_id)?;
    Some(read_text(&tab.data()?, path))
}

fn ancestors_of(workspace: WorkspaceStore, node_id: &str) -> Vec<CatalogNode> {
    let tree = workspace.tree.read();
    ancestors(&tree, node_id).into_iter().cloned().collect()
}

#[component]
pub fn RequestEditor(node_id: String) -> Element {
    let workspace = use_context::<WorkspaceStore>();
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
    let Some(saved) = &tab.saved else {
        return notice(NOTHING_LOADED);
    };
    let data = tab.data().unwrap_or_default();
    let grpc = is_grpc(&data);
    let kafka = is_kafka(&data);
    let consumer = kafka && is_kafka_consumer(&data);
    let sql = is_sql(&data);
    let entries: &[SubTabEntry] = match (grpc, kafka, consumer) {
        _ if sql => &SQL_SUB_TABS,
        (true, ..) => &GRPC_SUB_TABS,
        (_, true, true) => &KAFKA_CONSUMER_SUB_TABS,
        (_, true, false) => &KAFKA_PRODUCER_SUB_TABS,
        _ => &HTTP_SUB_TABS,
    };
    let sub_tab = resolve_sub_tab(entries, tab.sub_tab);
    let dirty = tab.dirty();
    let unsaved_scripts: Vec<usize> = tab
        .edits
        .iter()
        .filter_map(|change| match change.path.as_slice() {
            [PathStep::Key(scripts), PathStep::Index(at), ..] if scripts == "scripts" => Some(*at),
            _ => None,
        })
        .collect();
    let yaml = tab.text.clone().unwrap_or_else(|| saved.text.clone());

    let (pair_field, pair_noun) = if grpc {
        ("metadata", "metadata entry")
    } else {
        ("queryParams", "param")
    };
    let pane = match sub_tab {
        SubTab::Params => rsx! {
            PairPane {
                node_id: node_id.clone(),
                data: data.clone(),
                field: pair_field,
                noun: pair_noun,
                view: tab.params_view,
            }
        },
        SubTab::Auth if kafka => rsx! { KafkaAuthPane { node_id: node_id.clone(), data: data.clone() } },
        SubTab::Auth => rsx! { AuthPane { node_id: node_id.clone(), data: data.clone() } },
        SubTab::Headers if kafka => rsx! {
            PairPane {
                node_id: node_id.clone(),
                data: data.clone(),
                field: KAFKA_HEADERS_FIELD,
                noun: "header",
                view: tab.params_view,
                under: message_base(),
            }
        },
        SubTab::Headers => rsx! { HeadersPane { node_id: node_id.clone(), data: data.clone() } },
        SubTab::Body if sql => rsx! { SqlQueryPane { node_id: node_id.clone(), data: data.clone() } },
        SubTab::Body if consumer => rsx! { KafkaReadPane { node_id: node_id.clone(), data: data.clone() } },
        SubTab::Body if kafka => rsx! { KafkaMessagePane { node_id: node_id.clone(), data: data.clone() } },
        SubTab::Body if grpc => rsx! {
            MessagePane { node_id: node_id.clone(), data: data.clone(), view: tab.body_view }
        },
        SubTab::Body => rsx! { BodyPane { node_id: node_id.clone(), data: data.clone(), view: tab.body_view } },
        SubTab::Scripts => rsx! {
            ScriptsPane {
                node_id: node_id.clone(),
                data: data.clone(),
                phase: tab.script_phase.clone(),
                unsaved: unsaved_scripts,
            }
        },
        SubTab::Settings => rsx! { SettingsPane { node_id: node_id.clone(), data: data.clone() } },
        SubTab::Yaml | SubTab::Variables | SubTab::Connection | SubTab::UsedBy => {
            rsx! { YamlPane { node_id: node_id.clone(), text: yaml } }
        }
    };

    rsx! {
        div {
            id: "request-editor",
            class: "flex min-h-0 flex-1 flex-col",
            "data-node": "{node_id}",
            "data-dirty": "{dirty}",
            DocumentChrome { node_id: node_id.clone() }
            DocumentBanners { node_id: node_id.clone(), conflicted: tab.conflicted, orphaned: tab.orphaned.then(|| tab.saved.as_ref().map(|saved| saved.file.clone()).unwrap_or_default()) }
            if kafka {
                KafkaRequestBar { node_id: node_id.clone(), data: data.clone(), dirty }
            } else if sql {
                SqlRequestBar { node_id: node_id.clone(), data: data.clone(), dirty }
            } else {
                RequestBar { node_id: node_id.clone(), data: data.clone(), dirty }
            }
            div {
                role: "tablist",
                "aria-label": "Request sections",
                class: "flex shrink-0 items-center border-b border-line px-gutter",
                for entry in entries.iter().copied() {
                    TabTrigger {
                        key: "{sub_tab_id(entry.id)}",
                        id: format!("request-tab-{}", sub_tab_id(entry.id)),
                        group: "request-sections",
                        label: entry.label,
                        active: entry.id == sub_tab,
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

const FOLDER_SUB_TABS: [SubTabEntry; 2] = [
    SubTabEntry {
        id: SubTab::Auth,
        label: "Auth",
    },
    SubTabEntry {
        id: SubTab::Yaml,
        label: "YAML",
    },
];

/// A collection also has its `variables:`. A folder does not: Postman has no folder variables,
/// and the runner reads them from the collection's own definition only.
const COLLECTION_SUB_TABS: [SubTabEntry; 3] = [
    SubTabEntry {
        id: SubTab::Auth,
        label: "Auth",
    },
    SubTabEntry {
        id: SubTab::Variables,
        label: "Variables",
    },
    SubTabEntry {
        id: SubTab::Yaml,
        label: "YAML",
    },
];

const VARIABLES_FIELD: &str = "variables";

/// `GroupEditor.tsx`: a collection's or a folder's own `auth:` block, its variables when it is a
/// collection, and its YAML. No Send and no response: running a group is the sidebar's `Run…`.
#[component]
pub fn GroupEditor(node_id: String, collection: bool) -> Element {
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
    let Some(saved) = &tab.saved else {
        return notice(NOTHING_LOADED);
    };
    let data = tab.data().unwrap_or_default();
    let entries: &[SubTabEntry] = if collection {
        &COLLECTION_SUB_TABS
    } else {
        &FOLDER_SUB_TABS
    };
    let sub_tab = resolve_sub_tab(entries, tab.sub_tab);
    let dirty = tab.dirty();
    // A group with no definition file opens empty; the first save creates it.
    let yaml = tab.text.clone().unwrap_or_else(|| saved.text.clone());
    let pane = match sub_tab {
        SubTab::Variables => rsx! {
            PairPane { node_id: node_id.clone(), data: data.clone(), field: VARIABLES_FIELD, noun: "variable" }
        },
        SubTab::Yaml => rsx! { YamlPane { node_id: node_id.clone(), text: yaml } },
        _ => rsx! { AuthPane { node_id: node_id.clone(), data: data.clone() } },
    };
    rsx! {
        div {
            id: "group-editor",
            class: "flex min-h-0 flex-1 flex-col",
            "data-node": "{node_id}",
            "data-dirty": "{dirty}",
            DocumentChrome { node_id: node_id.clone() }
            DocumentBanners { node_id: node_id.clone(), conflicted: tab.conflicted, orphaned: tab.orphaned.then(|| tab.saved.as_ref().map(|saved| saved.file.clone()).unwrap_or_default()) }
            // Save hangs on the sub-tab row: a group has no target to address, so there is no bar.
            div {
                role: "tablist",
                "aria-label": "Group sections",
                class: "flex shrink-0 items-center border-b border-line px-gutter",
                // The window's top-corner alerts hang below this row, clear of Save.
                "data-alert-anchor": "",
                for entry in entries.iter().copied() {
                    TabTrigger {
                        key: "{sub_tab_id(entry.id)}",
                        id: format!("group-tab-{}", sub_tab_id(entry.id)),
                        group: "group-sections",
                        label: entry.label,
                        active: entry.id == sub_tab,
                        onclick: {
                            let node_id = node_id.clone();
                            move |_| {
                                let mut tabs = workspace.tabs;
                                tabs.write().set_sub_tab(&node_id, entry.id);
                            }
                        },
                    }
                }
                div { class: "ml-auto",
                    IconButton {
                        id: "group-save",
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
            div { role: "tabpanel", class: "flex min-h-0 flex-1 flex-col focus:outline-none", {pane} }
        }
    }
}

pub(crate) fn load_failure(message: &str, details: &[String]) -> Element {
    rsx! {
        div { class: "flex min-h-0 flex-1 flex-col gap-2 overflow-auto p-gutter",
            p { class: "text-xs text-danger", "{message}" }
            for detail in details {
                p { class: "font-mono text-2xs text-ink-dim", "{detail}" }
            }
        }
    }
}

/// `DocumentChrome`'s two banners, each in its own presence as there: the file changed under
/// unsaved work, and the file gone. `orphaned` carries the file the banner names. A third says
/// what failed on this request (a save, a send, its protos), here rather than in the corner
/// (record 097).
#[component]
pub(crate) fn DocumentBanners(node_id: String, conflicted: bool, orphaned: Option<String>) -> Element {
    let session = use_context::<SessionStore>();
    let mut failure = session.failure;
    let still_there = orphaned.is_some();
    let ours = failure().filter(|current| current.request.as_deref() == Some(node_id.as_str()));
    rsx! {
        BannerPresence {
            shown: ours,
            render: move |current: Failure| rsx! {
                div { id: "request-failure-banner", class: "contents",
                    Banner { tone: BannerTone::Danger, message: current.message, details: current.details,
                        Button { variant: Variant::Neutral, onclick: move |_| failure.set(None), "Dismiss" }
                    }
                }
            },
        }
        BannerPresence {
            shown: conflicted.then_some(still_there),
            render: move |orphaned: bool| rsx! { ConflictBanner { node_id: node_id.clone(), orphaned } },
        }
        BannerPresence {
            shown: orphaned,
            render: move |file: String| rsx! {
                div { id: "orphan-banner", class: "contents",
                    Banner { tone: BannerTone::Danger, message: ORPHANED_MESSAGE.to_owned(), detail: file }
                }
            },
        }
    }
}

/// `DocumentChrome`'s `ConflictBanner`: the file changed on disk under unsaved work. On a file
/// that is gone there is no theirs to take, so only Keep mine stays.
#[component]
fn ConflictBanner(node_id: String, orphaned: bool) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let mut tabs = workspace.tabs;
    let theirs = node_id.clone();
    let message = if orphaned { DELETED_ON_DISK } else { CHANGED_ON_DISK };
    rsx! {
        div { id: "conflict-banner", class: "contents",
            Banner { tone: BannerTone::Warn, message: message.to_owned(),
                if !orphaned {
                    Button {
                        variant: Variant::Neutral,
                        id: "conflict-theirs",
                        onclick: move |_| take_theirs(workspace, &theirs),
                        "Take theirs"
                    }
                }
                Button {
                    variant: Variant::Neutral,
                    id: "conflict-mine",
                    onclick: move |_| tabs.write().keep_mine(&node_id),
                    "Keep mine"
                }
            }
        }
    }
}

/// `DocumentChrome`'s breadcrumb: where this request lives, and a click that copies it.
#[component]
fn DocumentChrome(node_id: String) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let mut copied = use_signal(|| 0_u32);
    let (crumbs, name) = {
        let tree = workspace.tree.read();
        let crumbs: Vec<String> = ancestors(&tree, &node_id)
            .iter()
            .map(|node| node.name.clone())
            .collect();
        let name = tree.get(&node_id).map(|node| node.name.clone());
        (crumbs, name)
    };
    // An orphaned tab has its banner; a breadcrumb into a tree without the node would be a lie.
    let Some(name) = name else {
        return rsx! {};
    };
    let path = {
        let tree = workspace.tree.read();
        breadcrumb_path(ancestors(&tree, &node_id), &name)
    };
    rsx! {
        nav { "aria-label": "Location", class: "flex h-tab shrink-0 items-center border-b border-line",
            button {
                id: "breadcrumb",
                r#type: "button",
                class: "flex h-full w-full min-w-0 cursor-default items-center gap-1.5 px-gutter text-left text-sm transition-colors duration-(--duration-press) ease-out hover:bg-hover focus-visible:outline-1 focus-visible:-outline-offset-1 focus-visible:outline-accent",
                title: "{path}",
                onclick: move |_| {
                    let path = path.clone();
                    async move {
                        if !dom::copy_text(&path).await {
                            return;
                        }
                        copied += 1;
                        let mine = copied();
                        dom::sleep(COPY_FEEDBACK_MS).await;
                        if copied() == mine {
                            copied.set(0);
                        }
                    }
                },
                {glyph(icons::COLLECTION, ICON_SIZE, "shrink-0 text-ink-dim")}
                for (at , crumb) in crumbs.into_iter().enumerate() {
                    span { key: "{at}", class: "min-w-0 truncate text-ink-dim", "{crumb}" }
                    {glyph(icons::CARET_RIGHT, CARET_SIZE, "shrink-0 text-glyph")}
                }
                span { class: "min-w-0 truncate font-medium text-ink", "{name}" }
                if copied() > 0 {
                    span { class: "ml-auto flex shrink-0 items-center gap-1 pl-2 text-2xs text-ok",
                        {glyph(icons::CHECK, CARET_SIZE, "")}
                        "{COPIED_LABEL}"
                    }
                }
            }
        }
    }
}

#[component]
fn RequestBar(node_id: String, data: Value, dirty: bool) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let grpc = is_grpc(&data);
    let running = session.runs.read().running_for(&node_id).map(|run| run.run_id.clone());
    let method = read_method(&data);
    let methods: Vec<Choice> = HTTP_METHODS
        .iter()
        .map(|candidate| Choice {
            class: method_class(Some(candidate)),
            ..Choice::new(*candidate, *candidate)
        })
        .collect();
    let url = read_text(&data, field::URL);
    let method_path = read_text(&data, field::METHOD_PATH);
    let grpc_url = read_grpc_url(&data);
    let tls = grpc_url.tls;
    let tls_label = if tls { TLS_PINNED_LABEL } else { TLS_UNPINNED_LABEL };
    let tls_tone = if tls { "text-ok" } else { "text-ink-dim hover:text-ink" };
    let tls_data = data.clone();
    let tls_node = node_id.clone();
    let lead = rsx! {
        button {
            id: "request-tls",
            r#type: "button",
            class: "{FIELD_LEAD_BUTTON} {tls_tone}",
            "aria-pressed": "{tls}",
            "aria-label": tls_label,
            title: tls_label,
            onclick: move |_| apply(workspace, &tls_node, edit_grpc_tls(&tls_data, !tls)),
            {glyph(if tls { icons::SECURE } else { icons::INSECURE }, ICON_SIZE, "")}
        }
    };
    let command_label = command_title(format_for(grpc));
    let command_open = (session.command_open)();
    let mut clicked = use_signal(|| None::<ClickedToken>);
    // Held here, so the proto chip and "Pick a method first" open the same picker.
    let mut picking = use_signal(|| false);
    // Held here too, so the chip's dot and the picker's list are one answer from the server.
    let reflection = use_signal(|| None::<Reflected>);
    let reflects = uses_reflection(&data);
    let asked_for_method =
        grpc && lacks_method(&data) && session.pick_method.read().as_deref() == Some(node_id.as_str());

    rsx! {
        div { class: "flex shrink-0 items-center gap-1.5 border-b border-line px-gutter py-2",
            // The window's top-corner alerts hang below this row, clear of Send.
            "data-alert-anchor": "",
            if !grpc {
                Select {
                    id: "request-method",
                    label: "Method",
                    mono: true,
                    value: method,
                    choices: methods,
                    on_change: {
                        let node_id = node_id.clone();
                        move |next: String| set_text(workspace, &node_id, field::METHOD, next)
                    },
                }
            }
            div { class: if grpc { "w-72 shrink-0" } else { "min-w-0 flex-1" },
                if grpc {
                    Field {
                        id: "request-authority",
                        value: grpc_url.authority.clone(),
                        placeholder: AUTHORITY_PLACEHOLDER,
                        label: "Target authority",
                        mono: true,
                        lead,
                        on_token: move |token| clicked.set(Some(token)),
                        on_commit: {
                            let node_id = node_id.clone();
                            let data = data.clone();
                            move |typed: String| apply(workspace, &node_id, edit_grpc_authority(&data, &typed))
                        },
                    }
                } else {
                    Field {
                        id: "request-url",
                        value: url.clone(),
                        placeholder: URL_PLACEHOLDER,
                        label: "URL",
                        mono: true,
                        on_token: move |token| clicked.set(Some(token)),
                        on_commit: {
                            let node_id = node_id.clone();
                            move |typed: String| commit(workspace, &node_id, field::URL, &url, typed)
                        },
                    }
                }
            }
            if grpc {
                div { class: "flex min-w-0 flex-1 items-center gap-1",
                    ProtoChip { node_id: node_id.clone(), data: data.clone(), picking, reflection }
                    div { class: "min-w-0 flex-1",
                        Field {
                            id: "request-method-path",
                            value: method_path.clone(),
                            placeholder: METHOD_PATH_PLACEHOLDER,
                            label: "Method path",
                            mono: true,
                            on_token: move |token| clicked.set(Some(token)),
                        on_commit: {
                                let node_id = node_id.clone();
                                move |typed: String| {
                                    commit(workspace, &node_id, field::METHOD_PATH, &method_path, typed)
                                }
                            },
                        }
                    }
                    MethodPicker {
                        node_id: node_id.clone(),
                        method_path: read_text(&data, field::METHOD_PATH),
                        open: picking,
                        reflects,
                        reflection,
                    }
                    // The other half of the same sentence: a method missing from the picker means
                    // its proto is not declared here, and this is the door to declaring it.
                    IconButton {
                        id: "request-manage-protos",
                        label: MANAGE_PROTOS_LABEL,
                        onclick: move |_| {
                            let mut overlay = session.overlay;
                            overlay.set(Some(Overlay::Protos { declare: Vec::new(), focus: None }));
                        },
                        {glyph(icons::PROTOS, ICON_SIZE, "")}
                    }
                }
            }
            if let Some(run_id) = running {
                Button {
                    id: "request-cancel",
                    variant: Variant::Danger,
                    onclick: move |_| session.cancel(&run_id),
                    {icons::cancel()}
                    "Cancel"
                }
            } else {
                Button {
                    id: "request-send",
                    variant: Variant::Primary,
                    onclick: {
                        let node_id = node_id.clone();
                        move |_| session.send_from_editor(workspace, &node_id)
                    },
                    {icons::send()}
                    "Send"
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
            // It toggles rather than opens, and says so while the aside is up: a control that only
            // ever opens leaves the panel the sole way to shut it.
            IconButton {
                id: "request-command",
                label: if command_open { HIDE_LABEL } else { command_label },
                active: command_open,
                onclick: move |_| {
                    let mut open = session.command_open;
                    open.toggle();
                },
                {glyph(icons::COMMAND, ICON_SIZE, "")}
            }
        }
        BannerPresence {
            shown: asked_for_method.then_some(()),
            render: move |()| rsx! {
                div { id: "pick-method-first", class: "contents",
                    Banner {
                        tone: BannerTone::Warn,
                        message: PICK_METHOD_FIRST.to_owned(),
                        Button {
                            variant: Variant::Neutral,
                            id: "pick-method-first-open",
                            onclick: move |_| picking.set(true),
                            "{PICK_METHOD_LABEL}"
                        }
                    }
                }
            },
        }
        for token in clicked().into_iter() {
            TokenBox {
                key: "{token.name}",
                clicked: token.clone(),
                on_dismiss: move |()| clicked.set(None),
            }
        }
    }
}

/// `useMethodPicker`: the methods the engine finds in the workspace's protos, offered in the
/// command palette's dialog so they can be filtered as Electron's are.
#[component]
fn MethodPicker(
    node_id: String,
    method_path: String,
    open: Signal<bool>,
    reflects: bool,
    reflection: Reflection,
) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let mut open = open;
    // Kept between openings and replaced by each one's answer, as Electron's state is. `None`
    // until the first answer, so the picker does not say "no protos" while it asks.
    let mut choices = use_signal(|| None::<MethodChoices>);
    // A reflected request lists its server's methods, the answer the proto chip shows too (D18).
    let reflected = reflects.then(|| reflected_for(reflection, &node_id)).flatten();
    let items = use_memo(use_reactive!(|reflects, node_id| {
        if reflects {
            return reflected_for(reflection, &node_id)
                .map(|choices| reflected_items(&choices))
                .unwrap_or_default();
        }
        choices.read().as_ref().map(method_items).unwrap_or_default()
    }));
    let notice = if reflects {
        match reflected.as_ref() {
            None => Some(rsx! { p { id: "method-picker-notice", "data-notice": "asking", "{ASKING_SERVER}" } }),
            Some(answer) => reflection_failure(answer)
                .cloned()
                .map(|failure| rsx! { ReflectionFailureView { failure } }),
        }
    } else {
        choices
            .read()
            .as_ref()
            .and_then(picker_notice)
            .map(|notice| rsx! { PickerNoticeView { notice, open } })
    };
    let picked = node_id.clone();
    let mut retrying = use_signal(|| false);
    // `fresh` is Retry: the Protos pane's recompile first, which drops every compiled proto, so
    // an import fixed on disk (the file named in the request did not move) is read again too.
    let mut ask = move |node_id: String, fresh: bool| {
        // The draft, so a schema.location typed but not saved is what the picker reads.
        let draft = workspace.tabs.peek().get(&node_id).and_then(draft_of);
        retrying.set(fresh);
        let at = node_id.clone();
        spawn(async move {
            let answer = async {
                if fresh {
                    bridge::engine::<Vec<SpecHealth>>(EngineCall::ProtoHealth { fresh }).await?;
                }
                bridge::engine::<MethodChoices>(EngineCall::ListMethods {
                    node_id: Some(node_id),
                    draft,
                })
                .await
            };
            match answer.await {
                Ok(found) => {
                    // A spec that would not load is a row in the list now, where its methods
                    // would be; a banner from before, raised by this list, no longer holds.
                    choices.set(Some(found));
                    session.settle(FailureSource::Protos);
                }
                Err(error) => {
                    open.set(false);
                    let mut failure = Failure::from(error);
                    failure.source = Some(FailureSource::Protos);
                    session.fail_on(&at, failure);
                }
            }
            retrying.set(false);
        });
    };
    // Whoever opened it, the list is asked for on every open: the engine caches the parse by
    // mtime, and a list held here would go stale the moment a proto changed. A server's answer
    // is the engine's cache (D19): asking on every open costs nothing until Ask again.
    let question = (node_id.clone(), open(), reflects);
    use_effect(use_reactive!(|question| {
        let (node_id, opened, reflects) = question;
        if opened && reflects {
            ask_reflection(workspace, session, reflection, node_id, false);
        } else if opened {
            ask(node_id, false);
        }
    }));
    let retry_id = node_id.clone();
    let act = move |(item, action): (PaletteItem, RowAction)| {
        if action == RowAction::Retry {
            if !*retrying.peek() {
                ask(retry_id.clone(), true);
            }
            return;
        }
        let Some(open) = choices
            .peek()
            .as_ref()
            .and_then(|choices| proto_failure(choices, &item.id))
            .and_then(|failure| failure.open)
        else {
            return;
        };
        if action == RowAction::Open {
            open_file(session, open);
            return;
        }
        spawn(async move {
            if let Err(error) = bridge::reveal_in_file_manager(&open.file).await {
                session.fail(error);
            }
        });
    };
    let footer_act = act.clone();
    let footer = move |item: PaletteItem| {
        if item.kind != PaletteKind::Proto {
            return None;
        }
        let failure = choices
            .read()
            .as_ref()
            .and_then(|choices| proto_failure(choices, &item.id))?;
        let mut act = footer_act.clone();
        Some(rsx! {
            ProtoFailureView { failure, retrying: retrying(), on_action: move |action| act((item.clone(), action)) }
        })
    };
    rsx! {
        IconButton {
            id: "request-pick-method",
            label: PICK_METHOD_LABEL,
            onclick: move |_| open.set(true),
            {glyph(icons::PICKER, ICON_SIZE, "")}
        }
        if open() {
            PaletteDialog {
                ids: METHOD_PICKER,
                label: METHOD_PICKER_LABEL,
                placeholder: METHOD_PICKER_PLACEHOLDER,
                items,
                notice,
                footer: Callback::new(footer),
                on_action: act.clone(),
                on_dismiss: move |()| open.set(false),
                on_choose: move |item: PaletteItem| {
                    if item.kind == PaletteKind::Action {
                        if item.id == ASK_AGAIN_ID {
                            // The picker stays up for the new answer, with the server's row in it.
                            open.set(true);
                            ask_reflection(workspace, session, reflection, picked.clone(), true);
                        } else if item.id == CHOOSE_PROTO_ID {
                            choose_proto(workspace, session, picked.clone(), None, method_path.clone(), reflects, open);
                        }
                        return;
                    }
                    if item.kind == PaletteKind::Proto {
                        // Where a proto that gave nothing is mended: the Protos pane, with an
                        // undeclared one staged to declare, as the chip's action does.
                        let undeclared = choices.peek().as_ref().is_some_and(|choices| {
                            choices
                                .protos
                                .iter()
                                .any(|source| source.health.spec == item.id && source.origin != ProtoOrigin::Declared)
                        });
                        let declare = if undeclared { vec![item.id] } else { Vec::new() };
                        let mut overlay = session.overlay;
                        overlay.set(Some(Overlay::Protos { declare, focus: None }));
                        return;
                    }
                    let offered = if reflects { reflected_for(reflection, &picked) } else { choices.peek().clone() };
                    let Some(choice) = offered
                        .and_then(|choices| choices.methods.into_iter().find(|choice| method_choice_id(choice) == item.id))
                    else {
                        return;
                    };
                    let mut edits = vec![edit(steps(field::METHOD_PATH), Some(Value::String(choice.method_path)))];
                    if let Some(location) = choice.schema_location {
                        edits.push(edit(steps(field::SCHEMA_LOCATION), Some(Value::String(location))));
                    }
                    apply(workspace, &picked, edits);
                    let mut asked = session.pick_method;
                    if asked.peek().as_deref() == Some(picked.as_str()) {
                        asked.set(None);
                    }
                    // It sends as it is; declaring it is what offers it to every other request,
                    // so the plan is put up for review rather than written behind the user's back.
                    if choice.undeclared {
                        let mut overlay = session.overlay;
                        overlay.set(Some(Overlay::Protos { declare: vec![choice.spec], focus: None }));
                    }
                },
            }
        }
    }
}

const METHOD_PICKER: PaletteIds = PaletteIds {
    dialog: "method-picker",
    input: "method-picker-input",
    rows: "method-picker-rows",
};
const METHOD_PICKER_LABEL: &str = "Pick a gRPC method";
const ASKING_SERVER: &str = "Asking the server…";
const METHOD_PICKER_PLACEHOLDER: &str = "Filter methods";
const NO_PROTOS: &str = "This workspace declares no protos.";
const FOUND_HINT: &str = "The methods below are in protos found in its checkout; choosing one declares its file.";
const NONE_LOADS: &str = "None of the declared protos loads. Each row below says why; choose it to open Protos.";
const NO_SERVICES: &str = "The declared protos define no service.";
const CHOOSE_PROTOS_LABEL: &str = "Choose .proto files…";
const OPEN_PROTOS_LABEL: &str = "Open Protos";

fn declare_found_label(count: usize) -> String {
    if count == 1 {
        "Declare the one found".to_owned()
    } else {
        format!("Declare the {count} found")
    }
}

/// Why a reflected request's server gave no methods, where a proto's failure would sit: under the
/// same heading, the message wrapping and the hint below it, the ways on in the rows beneath.
#[component]
fn ReflectionFailureView(failure: SchemaFailure) -> Element {
    rsx! {
        div { id: "method-picker-notice", "data-notice": "reflection-failed", class: "flex flex-col gap-1.5",
            p { class: "font-mono text-2xs text-ink-faint", "{FAILED_GROUP}" }
            div { class: "flex items-start gap-2",
                {glyph(icons::WARNING, ICON_SIZE, "shrink-0 text-danger")}
                div { class: "flex min-w-0 flex-col gap-0.5",
                    p { id: "method-picker-failure", class: "break-words text-xs text-ink", {failure.message.clone()} }
                    for detail in failure.details.iter() {
                        p { class: "font-mono text-2xs break-words text-ink-faint", "{detail}" }
                    }
                }
            }
        }
    }
}

/// Why the method picker's list is short, and the way out of it: a workspace that declares no
/// protos is offered the ones found in its checkout, or a file sheet, and both land in the Protos
/// pane with the declaration staged for review.
#[component]
fn PickerNoticeView(notice: PickerNotice, open: Signal<bool>) -> Element {
    let session = use_context::<SessionStore>();
    let mut open = open;
    let mut overlay = session.overlay;
    let mut protos = move |declare: Vec<String>| {
        open.set(false);
        overlay.set(Some(Overlay::Protos { declare, focus: None }));
    };
    let choose = move |_| {
        open.set(false);
        // The picker is gone by the time the sheet answers, so the task cannot be its.
        spawn_forever(async move {
            match bridge::dialog(&DialogAsk::ProtoFiles).await {
                Ok(files) if !files.is_empty() => overlay.set(Some(Overlay::Protos {
                    declare: files,
                    focus: None,
                })),
                Ok(_) => {}
                Err(error) => session.fail(error),
            }
        });
    };
    match notice {
        PickerNotice::NoProtos { found } => {
            let count = found.len();
            rsx! {
                p { id: "method-picker-notice", "data-notice": "no-protos",
                    "{NO_PROTOS}"
                    if count > 0 { " {FOUND_HINT}" }
                }
                div { class: "flex flex-wrap gap-2",
                    if count > 0 {
                        Button {
                            id: "method-picker-declare-found",
                            variant: Variant::Neutral,
                            tier: Tier::Chrome,
                            onclick: move |_| protos(found.clone()),
                            "{declare_found_label(count)}"
                        }
                    }
                    Button {
                        id: "method-picker-choose",
                        variant: Variant::Quiet,
                        tier: Tier::Chrome,
                        onclick: choose,
                        "{CHOOSE_PROTOS_LABEL}"
                    }
                }
            }
        }
        PickerNotice::NoneLoads | PickerNotice::NoServices => {
            let (kind, text) = if notice == PickerNotice::NoneLoads {
                ("none-loads", NONE_LOADS)
            } else {
                ("no-services", NO_SERVICES)
            };
            rsx! {
                p { id: "method-picker-notice", "data-notice": kind, "{text}" }
                div { class: "flex flex-wrap gap-2",
                    Button {
                        id: "method-picker-open-protos",
                        variant: Variant::Quiet,
                        tier: Tier::Chrome,
                        onclick: move |_| protos(Vec::new()),
                        "{OPEN_PROTOS_LABEL}"
                    }
                }
            }
        }
    }
}

/// `PairPane`: a list field as a key-value grid. `under` is where the list's holder sits: `body`
/// for the url-encoded and form-data bodies, a Kafka producer's first message for its headers.
#[component]
pub(crate) fn PairPane(
    node_id: String,
    data: Value,
    field: &'static str,
    noun: &'static str,
    #[props(default)] under: Vec<PathStep>,
    #[props(default)] headers: bool,
    /// The Params sub-tab's view; absent, the pane has no Preview.
    #[props(default)]
    view: Option<BodyView>,
) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let lead = view.map(|view| {
        rsx! {
            ViewSwitch { node_id: node_id.clone(), view, of: ViewOf::Params }
        }
    });

    let holder = value_at(&data, &under).cloned().unwrap_or(Value::Null);
    let list = read_pairs(&holder, field);
    let pairs = list.pairs.clone();
    if view == Some(BodyView::Preview) {
        return rsx! {
            ParamsPreview { pairs, lead }
        };
    }
    let send = move |edits: Vec<FieldEdit>| {
        let edits = edits
            .into_iter()
            .map(|change| {
                let mut path = under.clone();
                path.extend(change.path);
                FieldEdit { path, ..change }
            })
            .collect();
        apply(workspace, &node_id, edits);
    };
    // One copy of the list and of the sender per callback: each handler owns what it reads.
    let (toggle, key, value, remove, add): (PairList, PairList, PairList, PairList, PairList) =
        (list.clone(), list.clone(), list.clone(), list.clone(), list);
    let (s1, s2, s3, s4, s5, s6) = (
        send.clone(),
        send.clone(),
        send.clone(),
        send.clone(),
        send.clone(),
        send,
    );
    rsx! {
        KeyValueGrid {
            pairs,
            noun,
            toggles: true,
            headers,
            lead,
            on_toggle: move |(at, disabled): (usize, bool)| {
                if let Some(pair) = toggle.pairs.get(at) {
                    s1(edit_pair_enabled(field, &toggle, pair, disabled));
                }
            },
            on_key: move |(at, next): (usize, String)| {
                if let Some(pair) = key.pairs.get(at) {
                    s2(edit_pair_key(field, &key, pair, &next));
                }
            },
            on_value: move |(at, next): (usize, String)| {
                if let Some(pair) = value.pairs.get(at) {
                    s3(vec![edit_pair_value(field, &value, pair, &next)]);
                }
            },
            on_remove: move |at: usize| {
                if let Some(pair) = remove.pairs.get(at) {
                    s4(edit_pair_removed(field, &remove, pair));
                }
            },
            on_add: move |next: String| s5(edit_pair_added(field, &add, &next, "")),
            on_bulk: move |entries: Vec<crate::model::request::PairEntry>| {
                let entries = entries.iter().map(crate::model::request::PairEntry::to_value).collect();
                s6(vec![edit(vec![PathStep::from(field)], Some(Value::Array(entries)))]);
            },
        }
    }
}

#[component]
fn HeadersPane(node_id: String, data: Value) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let ancestors = ancestors_of(workspace, &node_id);
    let banner = auth_override(&data, &ancestors).map(|found| {
        let whence = found.origin.as_ref().map_or_else(
            || "below".to_owned(),
            |origin| format!("inherited from {}", origin.label),
        );
        let mut details: Vec<String> = found
            .displaced
            .iter()
            .map(|value| format!("{AUTHORED_PREFIX}{value}"))
            .collect();
        details.push(
            if found.origin.is_none() {
                OVERRIDE_REMEDY
            } else {
                OVERRIDE_REMEDY_INHERITED
            }
            .to_owned(),
        );
        (
            format!("{} auth replaces the \"{}\" header {whence}.", found.r#type, found.name),
            details,
        )
    });
    rsx! {
        BannerPresence {
            shown: banner,
            initial: false,
            render: move |(message, details): (String, Vec<String>)| rsx! {
                div { id: "auth-override-banner", class: "contents",
                    Banner { tone: BannerTone::Warn, message, details }
                }
            },
        }
        PairPane { node_id, data, field: "headers", noun: "header", headers: true }
    }
}

#[component]
fn AuthPane(node_id: String, data: Value) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let block = read_auth(&data);
    let ancestors = ancestors_of(workspace, &node_id);
    let value = match &block.choice {
        AuthChoice::Inherit => INHERIT_VALUE.to_owned(),
        AuthChoice::Scheme(scheme) => scheme.as_str().to_owned(),
        AuthChoice::Unsupported(_) => block.r#type.clone(),
    };
    let mut choices = vec![Choice::new(INHERIT_VALUE, INHERIT_LABEL)];
    choices.extend(
        AuthScheme::ALL
            .iter()
            .map(|scheme| Choice::new(scheme.as_str(), scheme.label())),
    );
    if matches!(block.choice, AuthChoice::Unsupported(_)) {
        choices.push(Choice::new(block.r#type.clone(), block.r#type.clone()));
    }
    let supported: Vec<&str> = AuthScheme::ALL.iter().map(|scheme| scheme.as_str()).collect();
    let fields: &'static [CredentialField] = match &block.choice {
        AuthChoice::Scheme(scheme) => scheme.fields(),
        _ => &[],
    };
    let mut clicked = use_signal(|| None::<ClickedToken>);
    let choose = {
        let node_id = node_id.clone();
        let block = block.clone();
        move |next: String| {
            let choice = if next == INHERIT_VALUE {
                AuthChoice::Inherit
            } else {
                AuthScheme::parse(&next).map_or(AuthChoice::Unsupported(next), AuthChoice::Scheme)
            };
            let edits = edit_auth_choice(&choice);
            if choice == AuthChoice::Inherit && has_credentials(&block) {
                let node_id = node_id.clone();
                session.ask(Ask::Confirm {
                    title: "Delete this auth block?".to_owned(),
                    body: DELETE_AUTH_WARNING.to_owned(),
                    submit: "Delete".to_owned(),
                    on_confirm: std::rc::Rc::new(move || apply(workspace, &node_id, edits.clone())),
                });
                return;
            }
            apply(workspace, &node_id, edits);
        }
    };

    rsx! {
        div { id: "auth-pane", class: "flex min-h-0 flex-1 flex-col gap-4 overflow-auto p-gutter",
            Labelled { label: "Type", id: "auth-type", hint: AUTH_TYPE_HINT.to_owned(),
                div { class: "w-56",
                    Select {
                        id: "auth-type",
                        label: "Auth type",
                        full: true,
                        value,
                        choices,
                        on_change: choose,
                    }
                }
            }
            if let AuthChoice::Unsupported(declared) = &block.choice {
                Banner {
                    tone: BannerTone::Danger,
                    message: format!("This app cannot render auth type \"{declared}\"."),
                    detail: format!(
                        "Sending it fails with: supported types: {}. Edit the block on the YAML tab.",
                        supported.join(", ")
                    ),
                }
            }
            if block.choice == AuthChoice::Inherit {
                InheritedAuth { ancestors }
            }
            if !fields.is_empty() {
                div { class: "flex flex-col gap-3",
                    for credential in fields.iter().copied() {
                        CredentialRow {
                            key: "{credential.key}",
                            credential,
                            value: credential_value(&block, credential.key).to_owned(),
                            on_token: move |token| clicked.set(Some(token)),
                            on_commit: {
                                let node_id = node_id.clone();
                                let block = block.clone();
                                move |next: String| {
                                    apply(workspace, &node_id, edit_credential(&block, credential.key, &next))
                                }
                            },
                        }
                    }
                }
            }
            if !block.extra.is_empty() {
                div { class: "flex flex-col gap-2",
                    p { class: SECTION_HEADING, "{EXTRA_HEADING}" }
                    p { class: "text-2xs text-ink-faint", "{EXTRA_NOTE}" }
                    for pair in block.extra.clone() {
                        div { key: "{pair.at:?}", class: "flex items-center gap-2 border-b border-line",
                            span { class: "w-44 shrink-0 truncate font-mono text-xs text-ink-dim", "{pair.key}" }
                            div { class: "min-w-0 flex-1",
                                CellField {
                                    value: pair.value.clone(),
                                    label: pair.key.clone(),
                                    on_commit: {
                                        let node_id = node_id.clone();
                                        let block = block.clone();
                                        let key = pair.key.clone();
                                        move |next: String| apply(workspace, &node_id, edit_credential(&block, &key, &next))
                                    },
                                }
                            }
                            IconButton {
                                label: format!("Remove {}", pair.key),
                                onclick: {
                                    let node_id = node_id.clone();
                                    let block = block.clone();
                                    let pair = pair.clone();
                                    move |_| apply(workspace, &node_id, edit_credential_removed(&block, &pair))
                                },
                                {glyph(icons::DELETE, ICON_SIZE, "")}
                            }
                        }
                    }
                }
            }
        }
        for token in clicked().into_iter() {
            TokenBox {
                key: "{token.name}",
                clicked: token.clone(),
                on_dismiss: move |()| clicked.set(None),
            }
        }
    }
}

/// A typed credential is interpolated at send time, so its `{{token}}`s are pills like the URL's.
#[component]
fn CredentialRow(
    credential: CredentialField,
    value: String,
    on_token: EventHandler<ClickedToken>,
    on_commit: EventHandler<String>,
) -> Element {
    let id = format!("auth-credential-{}", credential.key);
    let hint = credential.hint.map(str::to_owned);
    if !credential.choices.is_empty() {
        let shown = if value.trim().to_lowercase() == API_KEY_IN_QUERY {
            API_KEY_IN_QUERY
        } else {
            API_KEY_IN_HEADER
        };
        let choices = credential
            .choices
            .iter()
            .map(|choice| Choice::new(choice.value, choice.label))
            .collect::<Vec<_>>();
        return rsx! {
            Labelled { label: credential.label, id: id.clone(), hint,
                div { class: "w-56",
                    Select {
                        id,
                        label: credential.label,
                        full: true,
                        value: shown,
                        choices,
                        on_change: move |next| on_commit.call(next),
                    }
                }
            }
        };
    }
    rsx! {
        Labelled { label: credential.label, id: id.clone(), hint,
            Field {
                id,
                value,
                label: credential.label,
                mono: true,
                on_token,
                on_commit: move |next| on_commit.call(next),
            }
        }
    }
}

#[component]
fn InheritedAuth(ancestors: Vec<CatalogNode>) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let Some(origin) = inherited_auth(&ancestors) else {
        return rsx! {
            p { class: "text-2xs text-ink-faint", "{NO_INHERITED_AUTH}" }
        };
    };
    let kind = origin.label.split(' ').next().unwrap_or_default().to_owned();
    let target = origin.node_id.clone();
    rsx! {
        div { class: "flex flex-col gap-1.5",
            p { class: "text-2xs text-ink-dim",
                "Inherited from "
                Button { variant: Variant::Quiet, onclick: move |_| open_node(workspace, &target),
                    "{kind} {origin.name}"
                }
            }
            p { class: "text-sm text-ink", "{scheme_label(&origin.r#type)}" }
            if origin.r#type == NO_AUTH_TYPE {
                p { class: "text-2xs text-ink-faint", "{PARENT_OPTED_OUT}" }
            }
        }
    }
}

/// The pane an Edit | Preview switch turns: each keeps its own view on the tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewOf {
    Body,
    Params,
}

impl ViewOf {
    fn group(self) -> &'static str {
        match self {
            Self::Body => "body-view",
            Self::Params => "params-view",
        }
    }

    fn aria(self) -> &'static str {
        match self {
            Self::Body => "Body view",
            Self::Params => "Params view",
        }
    }
}

#[component]
fn ViewSwitch(node_id: String, view: BodyView, #[props(default = ViewOf::Body)] of: ViewOf) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    rsx! {
        div { role: "tablist", "aria-label": of.aria(), class: "flex items-center",
            for (candidate , label) in BODY_VIEWS {
                TabTrigger {
                    key: "{label}",
                    id: format!("{}-{}", of.group(), label.to_lowercase()),
                    group: of.group(),
                    label,
                    active: candidate == view,
                    onclick: {
                        let node_id = node_id.clone();
                        move |_| {
                            let mut tabs = workspace.tabs;
                            match of {
                                ViewOf::Body => tabs.write().set_body_view(&node_id, candidate),
                                ViewOf::Params => tabs.write().set_params_view(&node_id, candidate),
                            }
                        }
                    },
                }
            }
        }
    }
}

/// `BeautifyButton`: re-indents the draft at `path`, or says why it would not.
#[component]
fn BeautifyButton(node_id: String, path: &'static [&'static str]) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    rsx! {
        IconButton {
            id: "request-beautify",
            label: BEAUTIFY_LABEL,
            onclick: move |_| {
                let node_id = node_id.clone();
                async move {
                    let Some(current) = current_text(workspace, &node_id, path).await else {
                        return;
                    };
                    match format_json_template(&current) {
                        Ok(text) if text != current => set_text(workspace, &node_id, path, text),
                        Ok(_) => {}
                        Err(reason) => session.fail_on(&node_id, Failure {
                            message: BEAUTIFY_REFUSED.to_owned(),
                            details: vec![reason],
                            source: None,
                            request: None,
                        }),
                    }
                }
            },
            {glyph(icons::FORMAT, ICON_SIZE, "")}
        }
    }
}

/// `CopyBodyButton`: the draft at `path` as authored, `{{tokens}}` and all.
#[component]
fn CopyBodyButton(node_id: String, path: &'static [&'static str], label: &'static str) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let read: CopyRead = Callback::new(move |()| {
        let node_id = node_id.clone();
        async move { current_text(workspace, &node_id, path).await }.boxed_local()
    });
    rsx! {
        CopyButton { label, read }
    }
}

/// `TemplateEditor`: the body or message as authored, with its `{{token}}`s clickable, or the
/// engine's preview of it. The preview's unresolved names come back to underline them here.
#[component]
fn TemplateEditor(
    node_id: String,
    path: &'static [&'static str],
    value: String,
    view: BodyView,
    #[props(default)] hint: String,
    /// A gRPC message's fields for the list; a body has none.
    #[props(default)]
    shape: ReadSignal<Option<MessageShape>>,
    /// Each focus of the editor, for a pane that asks the engine something then.
    #[props(default)]
    on_focus: Option<EventHandler<()>>,
    /// How the engine checks the text as it is typed (record 123); `None` checks nothing.
    #[props(default)]
    check: Option<TextKind>,
) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let store = use_context::<AppearanceStore>();
    let variant = use_memo(move || (store.preferences)().theme().variant);
    let mut unresolved = use_signal(|| None::<Unresolved>);
    let mut clicked = use_signal(|| None::<ClickedToken>);
    let suggest = crate::suggest::use_suggest();
    // Only an editor that took the focus is handed names: its island installs the list on the
    // first answer, and one nobody focused should carry none (record 121).
    let mut focused = use_signal(|| false);
    let variables = use_memo(move || if focused() { suggest.names() } else { None });
    if view == BodyView::Preview {
        return rsx! {
            BodyPreview { text: value, on_resolved: move |names| unresolved.set(Some(names)) }
        };
    }
    let current = value.clone();
    rsx! {
        CodeEditor {
            doc: value,
            variant,
            language: CodeLanguage::JsonTemplate,
            placeholder: hint,
            token_clicks: true,
            check,
            unresolved,
            variables,
            shape,
            on_event: move |event: EditorEvent| match event {
                EditorEvent::Commit { doc } => commit(workspace, &node_id, path, &current, doc),
                EditorEvent::Focus => {
                    if !*focused.peek() {
                        focused.set(true);
                    }
                    suggest.want();
                    if let Some(on_focus) = on_focus {
                        on_focus.call(());
                    }
                }
                EditorEvent::TokenClick { name, at } => clicked.set(Some(ClickedToken {
                    name,
                    at: Anchor {
                        left: at.left,
                        top: at.top,
                        width: at.width,
                        height: at.height,
                    },
                })),
                _ => {}
            },
        }
        for token in clicked().into_iter() {
            TokenBox {
                key: "{token.name}",
                clicked: token.clone(),
                on_dismiss: move |()| clicked.set(None),
                // A write may have defined a name the editor still underlines.
                on_write: move |name: String| {
                    let mut names = unresolved.write();
                    if let Some(names) = names.as_mut() {
                        names.names.retain(|candidate| *candidate != name);
                    }
                },
            }
        }
    }
}

#[component]
fn MessagePane(node_id: String, data: Value, view: BodyView) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let method_path = read_text(&data, field::METHOD_PATH);
    let schema_location = read_text(&data, field::SCHEMA_LOCATION);
    let message = read_text(&data, field::MESSAGE);
    let environment = session.environment.read().clone().flatten();
    let mut shape = use_signal(|| None::<MessageShape>);
    let mut asked = use_signal(|| false);
    let mut serial = use_signal(|| 0_u32);
    // Asked on every focus, so an edit to the .proto is in the next list, and again when the method
    // or the schema changes under an editor that already asked. A failure clears the list: the
    // proto chip is where a broken schema is reported (record 088), not here.
    let ask_shape = move |node_id: String| {
        let draft = workspace.tabs.read().get(&node_id).and_then(draft_of);
        // A reflected request's schema is its server's, found through the environment's url.
        let environment = session.environment.peek().clone().flatten();
        let asking = serial.peek().wrapping_add(1);
        serial.set(asking);
        asked.set(true);
        spawn(async move {
            let call = EngineCall::MessageShape {
                node_id,
                draft,
                environment,
            };
            let answer = bridge::engine::<MessageShape>(call).await;
            if *serial.peek() == asking {
                shape.set(answer.ok());
            }
        });
    };
    // The node is part of the question: the effect keeps its first closure, so whatever it asks
    // about must come in through the question rather than be captured. The old shape goes at once:
    // until the new answer lands, another method's fields would be offered and could be accepted.
    let reflects = uses_reflection(&data);
    let question = (node_id.clone(), method_path.clone(), schema_location.clone(), reflects);
    use_effect(use_reactive!(|question| {
        if *asked.peek() {
            shape.set(None);
            let mut ask_shape = ask_shape;
            ask_shape(question.0);
        }
    }));
    let generate = {
        let node_id = node_id.clone();
        move || {
            let node_id = node_id.clone();
            let environment = environment.clone();
            // The request as the tab has it: the message comes from the schema Send would use
            // (record 084), and the collection's variables are tokens it may use too.
            let draft = workspace.tabs.read().get(&node_id).and_then(draft_of);
            spawn_forever(async move {
                match bridge::engine::<String>(EngineCall::MessageSkeleton {
                    method_path: None,
                    environment,
                    at: None,
                    node_id: Some(node_id.clone()),
                    draft,
                })
                .await
                {
                    Ok(example) => set_text(workspace, &node_id, field::MESSAGE, example),
                    Err(error) => session.fail_on(&node_id, error),
                }
            });
        }
    };
    let empty = message.trim().is_empty();
    let on_focus = {
        let node_id = node_id.clone();
        move |()| {
            let mut ask_shape = ask_shape;
            ask_shape(node_id.clone());
        }
    };
    let streams = use_request_streams(node_id.clone(), schema_location, reflects);
    let takes_stream = streams.read().contains(&method_path);
    let open_stream = session
        .runs
        .read()
        .open_stream_for(&node_id)
        .filter(|_| takes_stream)
        .map(str::to_owned);
    // The editor stays one element across the switch, so the text and the caret survive it.
    let toolbar = match open_stream {
        Some(run_id) => rsx! {
            StreamActions { node_id: node_id.clone(), run_id }
        },
        None => rsx! {
            if takes_stream {
                span { id: "stream-message-hint", class: "min-w-0 truncate text-2xs text-ink-faint", "{STREAM_MESSAGE_HINT}" }
            }
            div { class: ACTION_GROUP,
                    if method_path.is_empty() {
                        span { class: "text-2xs text-ink-faint", "{METHOD_PATH_HINT}" }
                    }
                    IconButton {
                        id: "request-generate",
                        label: GENERATE_LABEL,
                        disabled: method_path.is_empty(),
                        onclick: move |_| {
                            if empty {
                                generate();
                                return;
                            }
                            let generate = generate.clone();
                            session.ask(Ask::Confirm {
                                title: "Replace the message with an example?".to_owned(),
                                body: REPLACE_MESSAGE_WARNING.to_owned(),
                                submit: "Replace".to_owned(),
                                on_confirm: std::rc::Rc::new(generate),
                            });
                        },
                        {glyph(icons::GENERATE, ICON_SIZE, "")}
                    }
                    if view != BodyView::Preview {
                        BeautifyButton { node_id: node_id.clone(), path: field::MESSAGE }
                    }
                    CopyBodyButton { node_id: node_id.clone(), path: field::MESSAGE, label: COPY_MESSAGE_LABEL }
                }
        },
    };
    rsx! {
        div { class: "flex min-h-0 flex-1 flex-col",
            div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-gutter",
                ViewSwitch { node_id: node_id.clone(), view }
                {toolbar}
            }
            TemplateEditor {
                node_id,
                path: field::MESSAGE,
                value: message,
                view,
                hint: MESSAGE_HINT,
                shape,
                on_focus,
                check: TextKind::GrpcMessage,
            }
        }
    }
}

/// A client or bidi stream the editor's Send left open (plan 037, decision 13): the message in the
/// editor goes as the next message, and End streaming half-closes. The request bar's Send is
/// Cancel meanwhile, so Send message is the pane's one accent.
#[component]
fn StreamActions(node_id: String, run_id: String) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let end = (node_id.clone(), run_id.clone());
    rsx! {
        div { class: ACTION_GROUP,
            Button {
                id: "stream-end",
                variant: Variant::Neutral,
                tier: Tier::Chrome,
                onclick: move |_| session.stream_close(&end.0, &end.1),
                "End streaming"
            }
            Button {
                id: "stream-send",
                variant: Variant::Primary,
                tier: Tier::Chrome,
                onclick: move |_| session.stream_send(workspace, &node_id, &run_id),
                {icons::send()}
                "Send message"
            }
        }
    }
}

/// The methods of the request's schema whose request is a stream, asked again when the request's
/// schema changes. A schema that will not load has none: the proto chip is where that is said.
/// A reflected request's are its server's, from the answer the engine keeps (D19).
fn use_request_streams(node_id: String, schema_location: String, reflects: bool) -> Signal<Vec<String>> {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let mut streams = use_signal(Vec::<String>::new);
    let question = (node_id, schema_location, reflects);
    use_effect(use_reactive!(|question| {
        let (node_id, _, reflects) = question;
        let draft = workspace.tabs.peek().get(&node_id).and_then(draft_of);
        if reflects {
            let mut args = RunArgs::new(node_id);
            args.environment = session.environment.peek().clone();
            args.draft = draft;
            spawn(async move {
                let call = EngineCall::ReflectMethods { args, fresh: false };
                let answer = bridge::engine::<MethodChoices>(call).await;
                streams.set(answer.map(|choices| request_streams(&choices)).unwrap_or_default());
            });
            return;
        }
        spawn(async move {
            let call = EngineCall::DescribeSchema {
                node_id,
                draft,
                proto: None,
            };
            let answer = bridge::engine::<SchemaDescription>(call).await;
            streams.set(answer.map(|described| described.request_streams).unwrap_or_default());
        });
    }));
    streams
}

#[component]
fn BodyPane(node_id: String, data: Value, view: BodyView) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let kind = read_body_type(&data);
    let previewable = matches!(kind, BodyType::Raw | BodyType::Graphql);
    let raw = kind == BodyType::Raw;
    let view = if previewable { view } else { BodyView::Edit };
    let choices = BodyType::ALL
        .iter()
        .map(|candidate| Choice::new(candidate.as_str(), candidate.as_str()))
        .collect::<Vec<_>>();
    let content = match kind {
        BodyType::None => notice(NO_BODY_NOTICE),
        BodyType::Urlencoded if is_text_form(&data, kind) => rsx! {
            TemplateEditor {
                node_id: node_id.clone(),
                path: field::BODY_CONTENT,
                value: read_text(&data, field::BODY_CONTENT),
                view,
            }
        },
        BodyType::Urlencoded | BodyType::Formdata => rsx! {
            PairPane {
                node_id: node_id.clone(),
                data: data.clone(),
                field: form_field(&data, kind),
                noun: "field",
                under: steps(&["body"]),
            }
        },
        BodyType::File => {
            let current = read_text(&data, field::FILE_SRC);
            let node_id = node_id.clone();
            rsx! {
                div { class: "p-gutter",
                    Labelled { label: "File", id: "body-file", hint: "Relative to the workspace root.".to_owned(),
                        Field {
                            id: "body-file",
                            value: current.clone(),
                            placeholder: FILE_PLACEHOLDER,
                            label: "File",
                            mono: true,
                            on_commit: move |next| commit(workspace, &node_id, field::FILE_SRC, &current, next),
                        }
                    }
                }
            }
        }
        BodyType::Graphql => rsx! {
            GraphqlBody { node_id: node_id.clone(), data: data.clone(), view }
        },
        BodyType::Raw => rsx! {
            TemplateEditor {
                node_id: node_id.clone(),
                path: field::BODY_CONTENT,
                value: read_text(&data, field::BODY_CONTENT),
                view,
                check: is_json_body(&data).then_some(TextKind::HttpJsonBody),
            }
        },
    };
    rsx! {
        div { class: "flex min-h-0 flex-1 flex-col",
            div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-gutter",
                Select {
                    id: "body-type",
                    label: "Body type",
                    tier: Tier::Chrome,
                    value: kind.as_str(),
                    choices,
                    on_change: {
                        let node_id = node_id.clone();
                        move |next: String| {
                            let value = (next != BodyType::None.as_str()).then_some(Value::String(next));
                            apply(workspace, &node_id, vec![edit(steps(field::BODY_TYPE), value)]);
                        }
                    },
                }
                if previewable {
                    ViewSwitch { node_id: node_id.clone(), view }
                }
                if raw {
                    div { class: ACTION_GROUP,
                        if view != BodyView::Preview {
                            BeautifyButton { node_id: node_id.clone(), path: field::BODY_CONTENT }
                        }
                        CopyBodyButton {
                            node_id: node_id.clone(),
                            path: field::BODY_CONTENT,
                            label: COPY_BODY_LABEL,
                        }
                    }
                }
            }
            {content}
        }
    }
}

#[component]
fn GraphqlBody(node_id: String, data: Value, view: BodyView) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let store = use_context::<AppearanceStore>();
    let variant = use_memo(move || (store.preferences)().theme().variant);
    let query = read_text(&data, field::GRAPHQL_QUERY);
    let current = query.clone();
    let query_node = node_id.clone();
    rsx! {
        p { class: SECTION_LABEL, "Query" }
        CodeEditor {
            doc: query,
            variant,
            on_event: move |event: EditorEvent| {
                if let EditorEvent::Commit { doc } = event {
                    commit(workspace, &query_node, field::GRAPHQL_QUERY, &current, doc);
                }
            },
        }
        p { class: SECTION_LABEL, "Variables" }
        TemplateEditor {
            node_id,
            path: field::GRAPHQL_VARIABLES,
            value: read_text(&data, field::GRAPHQL_VARIABLES),
            view,
            check: TextKind::GraphqlVariables,
        }
    }
}

#[component]
fn ScriptsPane(node_id: String, data: Value, phase: Option<String>, unsaved: Vec<usize>) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let store = use_context::<AppearanceStore>();
    let variant = use_memo(move || (store.preferences)().theme().variant);
    // Names for `pm.environment.get('…')` and its siblings, asked for on focus as a template
    // editor asks for them.
    let suggest = crate::suggest::use_suggest();
    let mut focused = use_signal(|| false);
    let variables = use_memo(move || if focused() { suggest.names() } else { None });
    let types = script_types(&data);
    let slots: Vec<ScriptSlot> = read_scripts(&data, types);
    let Some(active) = slots
        .iter()
        .find(|slot| phase.as_deref() == Some(slot.r#type.as_str()))
        .or_else(|| slots.first())
        .cloned()
    else {
        return notice(NO_SCRIPT_PHASES);
    };
    let code = active.code.clone();
    let editing = active.clone();
    let editor_node = node_id.clone();
    let phase = script_phase(&active.r#type);
    // The island knows the members of an HTTP and a gRPC script; a Kafka or SQL one is offered
    // them all.
    let script = Some(if is_kafka(&data) || is_sql(&data) {
        ScriptContext { protocol: None, phase }
    } else {
        ScriptContext::new(is_grpc(&data), phase)
    });
    rsx! {
        div { class: "flex min-h-0 flex-1",
            div {
                role: "tablist",
                "aria-label": "Script phases",
                "aria-orientation": "vertical",
                class: "flex w-40 shrink-0 flex-col border-r border-line bg-panel",
                for slot in slots.clone() {
                    button {
                        key: "{slot.r#type}",
                        id: "script-phase-{slot.r#type}",
                        r#type: "button",
                        role: "tab",
                        class: PHASE_CLASS,
                        "aria-selected": "{slot.r#type == active.r#type}",
                        "data-state": if slot.r#type == active.r#type { "active" } else { "inactive" },
                        onclick: {
                            let node_id = node_id.clone();
                            let phase = slot.r#type.clone();
                            move |_| {
                                let mut tabs = workspace.tabs;
                                tabs.write().set_script_phase(&node_id, &phase);
                            }
                        },
                        span {
                            class: format!(
                                "{PHASE_LABEL_CLASS} {}",
                                if slot.code.is_empty() { "text-ink-dim" } else { "text-ink" },
                            ),
                            "{script_label(&slot.r#type)}"
                        }
                        if slot.at.is_some_and(|at| unsaved.contains(&at)) {
                            span { class: "ml-auto size-1.5 shrink-0 rounded-full bg-accent" }
                            span { class: "sr-only", ", unsaved" }
                        }
                    }
                }
            }
            div { role: "tabpanel", class: "flex min-h-0 flex-1 flex-col focus:outline-none",
                for phase in std::iter::once(active.r#type.clone()) {
                    div { key: "{phase}", class: "flex min-h-0 flex-1 flex-col",
                        CodeEditor {
                            doc: code.clone(),
                            variant,
                            language: CodeLanguage::Javascript,
                            placeholder: SCRIPT_PLACEHOLDER,
                            script,
                            variables,
                            check: TextKind::Script,
                            on_event: {
                                let node_id = editor_node.clone();
                                let data = data.clone();
                                let editing = editing.clone();
                                move |event: EditorEvent| match event {
                                    EditorEvent::Commit { doc } if doc != editing.code => {
                                        apply(workspace, &node_id, edit_script(&data, &editing, &doc));
                                    }
                                    EditorEvent::Focus => {
                                        if !*focused.peek() {
                                            focused.set(true);
                                        }
                                        suggest.want();
                                    }
                                    _ => {}
                                }
                            },
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn SettingsPane(node_id: String, data: Value) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let name = read_text(&data, field::NAME);
    let description = read_text(&data, field::DESCRIPTION);
    let location = read_text(&data, field::SCHEMA_LOCATION);
    let grpc = is_grpc(&data);
    let kafka = is_kafka(&data);
    let sql = is_sql(&data);
    let descriptor = has_descriptor(&data);
    let settings: Vec<Pair> = read_settings(&data);
    let name_node = node_id.clone();
    let description_node = node_id.clone();
    let location_node = node_id.clone();
    let current_name = name.clone();
    let current_description = description.clone();
    let current_location = location.clone();
    rsx! {
        div { id: "settings-pane", class: "flex min-h-0 flex-1 flex-col gap-3 overflow-auto p-gutter",
            Labelled { label: "Name", id: "request-name", hint: NAME_HINT.to_owned(),
                div { class: "w-72",
                    Field {
                        id: "request-name",
                        value: name,
                        label: "Name",
                        on_commit: move |next| commit(workspace, &name_node, field::NAME, &current_name, next),
                    }
                }
            }
            Labelled { label: "Description", id: "request-description", hint: DESCRIPTION_HINT.to_owned(),
                for key in std::iter::once(description) {
                    textarea {
                        key: "{key}",
                        id: "request-description",
                        rows: "5",
                        class: "w-full resize-y rounded-sm border border-line-strong bg-control px-2 py-1.5 text-xs text-ink focus:outline-none",
                        initial_value: "{key}",
                        onblur: {
                            let node_id = description_node.clone();
                            let current = current_description.clone();
                            move |event: FocusEvent| {
                                if let Some(next) = dom::event_value(&event) {
                                    commit(workspace, &node_id, field::DESCRIPTION, &current, next);
                                }
                            }
                        },
                    }
                }
            }
            if grpc {
                Labelled { label: "Proto file", id: "schema-location", hint: PROTO_HINT.to_owned(),
                    Field {
                        id: "schema-location",
                        value: location,
                        placeholder: PROTO_PLACEHOLDER,
                        label: "Proto file",
                        mono: true,
                        on_commit: move |next| {
                            commit(workspace, &location_node, field::SCHEMA_LOCATION, &current_location, next)
                        },
                    }
                }
                p { class: "text-2xs text-ink-faint",
                    if descriptor { "{EMBEDDED_DESCRIPTOR}" } else { "{NO_DESCRIPTOR}" }
                }
            }
            if kafka {
                KafkaSettings { node_id: node_id.clone(), data: data.clone() }
            } else if sql {
                SqlSettings { node_id: node_id.clone(), data: data.clone() }
            } else {
            div {
                p { class: "mb-1 text-2xs font-medium tracking-wide text-ink-faint uppercase", "Settings" }
                if settings.is_empty() {
                    p { class: "text-2xs text-ink-faint", "{NO_SETTINGS}" }
                } else {
                    div { class: "flex flex-col",
                        for pair in settings {
                            div { key: "{pair.key}", class: "flex items-center gap-2 border-b border-line",
                                span { class: "w-44 shrink-0 truncate font-mono text-xs text-ink-dim", "{pair.key}" }
                                div { class: "min-w-0 flex-1",
                                    CellField {
                                        value: pair.value.clone(),
                                        label: pair.key.clone(),
                                        on_commit: {
                                            let node_id = node_id.clone();
                                            let key = pair.key.clone();
                                            move |next: String| {
                                                apply(
                                                    workspace,
                                                    &node_id,
                                                    vec![edit(
                                                        vec![PathStep::from("settings"), PathStep::from(key.as_str())],
                                                        Some(Value::String(next)),
                                                    )],
                                                )
                                            }
                                        },
                                    }
                                }
                            }
                        }
                    }
                }
            }
            }
        }
    }
}

#[component]
fn YamlPane(node_id: String, text: String) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let store = use_context::<AppearanceStore>();
    let variant = use_memo(move || (store.preferences)().theme().variant);
    let current = text.clone();
    rsx! {
        CodeEditor {
            doc: text,
            variant,
            language: CodeLanguage::Yaml,
            on_event: move |event: EditorEvent| {
                if let EditorEvent::Commit { doc } = event
                    && doc != current
                {
                    let mut tabs = workspace.tabs;
                    tabs.write().set_text(&node_id, doc);
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sub_tabs_are_the_ones_electron_lists() {
        let http: Vec<&str> = HTTP_SUB_TABS.iter().map(|entry| entry.label).collect();
        assert_eq!(
            http,
            ["Params", "Auth", "Headers", "Body", "Scripts", "Settings", "YAML"]
        );
        let grpc: Vec<&str> = GRPC_SUB_TABS.iter().map(|entry| entry.label).collect();
        assert_eq!(grpc, ["Metadata", "Message", "Scripts", "Settings", "YAML"]);
    }

    #[test]
    fn script_phases_read_the_way_electron_reads_them() {
        assert_eq!(script_label("prerequest"), "Pre-request");
        assert_eq!(script_label("beforeInvoke"), "Before invoke");
        assert_eq!(script_label("test"), "After response");
    }
}
