//! The flow tab's inspector: the selected node's settings, drawn from its kind's descriptor with
//! one editor per field kind, and its firings in the run shown. A kind that needs more than the
//! descriptor says registers in `CUSTOM_INSPECTORS`, keyed by its type id; nothing else in the page
//! looks at a type id.

use std::rc::Rc;

use dioxus::prelude::*;
use protocol::flow::log::{Firing, RequestDigest, Tone as LogTone};
use protocol::flow::{EntryModes, FieldKind, FieldSpec, FiringStatus, FlowEditOp, PacketRef, PortSource, SettingLayer};
use protocol::{CatalogNodeKind, EngineCall, Status};
use serde_json::{Map, Value, json};

use crate::controls::{Button, Choice, Select, TabTrigger, Variant, hint, status_tag};
use crate::editor::{CodeEditor, EditorEvent};
use crate::flow_canvas::{FiringInputs, node_glyph};
use crate::flow_editor::{FlowState, InspectorTab, Selection, shown_run};
use crate::flow_packet::{PacketValue, packet_shown};
use crate::icons::{self, CARET_SIZE, ICON_SIZE, MARK_SIZE, glyph};
use crate::method::{GRPC_LABEL, SQL_LABEL, UNSUPPORTED_LABEL, Verb, method_class, verb};
use crate::model::body::CodeLanguage;
use crate::model::flow::edit::{
    GLOBAL_PREFIX, configuration, configuration_value, configurations, named_nodes, new_id, unfilled,
};
use crate::model::flow::pick::Reading;
use crate::model::flow::problem::{Concern, Problem, problem_of};
use crate::model::flow::run::{Run, lineage_of};
use crate::model::flow::view::{Sections, chosen, option_label};
use crate::model::flow::write::{WriteTable, write_table};
use crate::model::tree::Tree;
use crate::session::SessionStore;
use crate::shell::{AppearanceStore, FIELD};
use crate::workspace::WorkspaceStore;
use crate::{bridge, dom};

/// A section for a kind's firings beyond the generic one: the request node shows the exchange.
type CustomInspector = fn(&Firing) -> Element;
const CUSTOM_INSPECTORS: &[(&str, CustomInspector)] = &[("task/http-request@2", request_exchange)];

const ROW: &str = "flex flex-col gap-1 px-gutter py-1.5";
const LABEL: &str = "text-xs text-ink-dim";
const HELP: &str = "text-2xs text-ink-faint";
/// Beside a required field's label while it is empty: the run cannot start without it.
const REQUIRED: &str = "ml-1.5 text-2xs text-warn";
const REQUIRED_WORD: &str = "Required";
const RUN_ENVIRONMENT: &str = "The run's environment";
const AREA: &str = "min-h-20 w-full min-w-0 resize-y rounded-sm border border-line-strong bg-control p-2 font-mono text-xs text-ink outline-none focus:border-accent";
pub const PACKET: &str = "max-h-48 overflow-auto rounded-sm bg-control p-2 font-mono text-2xs whitespace-pre text-ink";
/// An unset choice: the engine applies the kind's own default.
const DEFAULT_CHOICE: &str = "Default";
pub const SECTION: &str = "pt-2 text-xs text-ink-dim";
/// A Config section's heading: what the card's footer and settings row used to say.
const CONFIG_HEADING: &str = "px-gutter pt-3 pb-1 text-xs font-semibold text-ink-dim";
/// A variable's two ways to get its value, as two chrome-tier buttons in one frame.
const MODE_SWITCH: &str =
    "inline-flex h-control w-max shrink-0 items-center gap-px rounded-sm border border-line bg-control p-px";
const MODE_BUTTON: &str = "flex h-full items-center rounded-xs px-2 text-2xs text-ink-dim hover:text-ink aria-pressed:bg-selected aria-pressed:text-ink";
/// A script's editor: the field frame around the code island, tall enough for a dozen lines.
const CODE_AREA: &str = "flex h-48 min-w-0 flex-col overflow-hidden rounded-sm border border-line-strong bg-control outline-none focus-within:border-accent";
/// One case's expression: a few lines, no gutter.
const CASE_AREA: &str = "flex h-16 min-w-0 flex-col overflow-hidden rounded-sm border border-line-strong bg-control outline-none focus-within:border-accent";
/// What a case list's name box says.
const CASE_NAME: &str = "Name";
/// A schema field's example: a few lines of JSON to infer the schema from.
const EXAMPLE_AREA: &str = "flex h-24 min-w-0 flex-col overflow-hidden rounded-sm border border-line-strong bg-control outline-none focus-within:border-accent";
const EXAMPLE_LABEL: &str = "Example";
const GENERATE_SCHEMA: &str = "Generate from example";
const NO_EXAMPLE: &str = "Write an example first";
const NO_CONFIGURATION: &str = "Select a configuration";
const STRING_TYPE: &str = "string";
/// The types a configuration's value is read as, and how the panel names each.
const CONFIGURATION_TYPES: [(&str, &str); 3] = [("string", "Text"), ("number", "Number"), ("boolean", "Bool")];
/// What a request's scripts set in the environment, one row a variable, the rules stopping at the
/// frame as a settings table's do.
const WRITE_FRAME: &str = "rounded-sm border border-line px-2";
const WRITE_TABLE: &str = "w-full table-fixed border-collapse text-2xs";
const WRITE_HEAD_ROW: &str = "h-row border-b border-line-strong";
const WRITE_ROW: &str = "h-row border-b border-line last:border-b-0";
const WRITE_HEAD_CELL: &str = "truncate px-2 text-left font-normal text-ink-faint first:pl-0 last:pr-0";
const WRITE_NAME: &str = "truncate px-2 pl-0 font-mono text-ink";
/// A value: one line, the whole of it in the tooltip, copied on a click.
const WRITE_VALUE: &str = "cursor-copy truncate px-2 font-mono last:pr-0 data-[copied=true]:text-ok";
/// A value the request changed, in full ink beside the faint one it replaced. Not a fill: the
/// runner reports only values that differ from the file, so nearly every row is one, and a fill
/// on every row marks nothing.
const WRITE_CHANGED: &str = "text-ink";
/// What an empty value or a variable the environment did not have reads as: words, not a bare `=`.
const WRITE_ABSENT: &str = "font-sans text-ink-faint";
const EMPTY_VALUE: &str = "empty";
const NOT_SET: &str = "not set";
const COPIED_MS: u32 = 1500;

pub fn log_tone_class(tone: LogTone) -> &'static str {
    match tone {
        // A step that went as expected reads quietly; only a failure takes a tone.
        LogTone::Ok => "text-ink-dim",
        LogTone::Danger => "text-danger",
        LogTone::Dim => "text-ink-dim",
        LogTone::Plain => "text-ink",
    }
}

#[component]
pub fn Inspector() -> Element {
    let state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let selected = state.selected.read().clone();
    let body = match &selected {
        Selection::None => hint("Select a block to see its settings. Add one with + Block."),
        Selection::Nodes(nodes) if nodes.len() > 1 => hint(&format!(
            "{} nodes selected. Delete removes them; the arrow keys move them.",
            nodes.len()
        )),
        Selection::Edge(edge) => {
            let edge = edge.clone();
            rsx! {
                div { class: "flex h-tab shrink-0 items-center border-b border-line px-gutter text-sm text-ink", "Connection" }
                div { class: "p-gutter",
                    Button {
                        variant: Variant::Neutral,
                        id: "flow-disconnect".to_owned(),
                        onclick: move |_| {
                            let mut selected = state.selected;
                            selected.set(Selection::None);
                            state.edit(session, workspace, vec![FlowEditOp::Disconnect { connection: edge.clone() }]);
                        },
                        "Disconnect"
                    }
                }
            }
        }
        Selection::Nodes(nodes) => rsx! {
            NodeInspector { key: "{nodes[0]}", node: nodes[0].clone() }
        },
    };
    rsx! {
        aside {
            id: "flow-inspector",
            "aria-label": "Inspector",
            tabindex: "-1",
            class: "flex min-h-0 flex-1 flex-col overflow-y-auto outline-none",
            {body}
        }
    }
}

#[component]
fn NodeInspector(node: String) -> Element {
    let state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    // A node that failed in the run on show opens on what went wrong, unless a field was asked
    // for; so does an open one the moment its run fails.
    let watched = node.clone();
    let failed = use_memo(move || {
        let runs = session.flow_runs.read();
        let replayed = state.replayed.read();
        let file = state.node_id.read();
        shown_run(&runs, &replayed, &state.pick.read(), &file)
            .and_then(|run| run.fold.latest(&watched))
            .is_some_and(|firing| firing.status == Some(FiringStatus::Failed))
    });
    use_effect(move || {
        if failed() && state.focus_field.peek().is_none() {
            let mut tab = state.tab;
            tab.set(InspectorTab::LastRun);
        }
    });
    // A press on a field drawn on the card opens this with focus in that field.
    let focused = node.clone();
    use_effect(move || {
        let Some(key) = state.focus_field.read().clone() else {
            return;
        };
        let mut focus_field = state.focus_field;
        focus_field.set(None);
        // The field may be one of the folded additional settings.
        let mut expanded = state.expanded;
        expanded.write().insert(focused.clone());
        spawn(async move {
            dom::next_frame_within().await;
            let selector = format!("#flow-field-{key}");
            dom::focus(&selector);
            // A picker asked for from the card opens its list: the card's box said to pick.
            dom::open_combobox(&selector);
        });
    });
    let kinds = session.flow_kinds.read().clone().unwrap_or_default();
    let draft = state.draft.read();
    let Some(draft) = draft.as_ref() else {
        return rsx! {};
    };
    let Some(view) = draft
        .view
        .as_ref()
        .and_then(|view| view.nodes.iter().find(|view| view.id == node))
        .cloned()
    else {
        return hint("This node is gone from the flow.");
    };
    let config = draft
        .doc
        .pointer(&format!("/flow/nodes/{node}/config"))
        .cloned()
        .unwrap_or(Value::Null);
    let kind = kinds.iter().find(|kind| kind.reads(&view.type_id)).cloned();
    let tab = (state.tab)();
    // Named as the page says them: the engine's words name the node by id, the field by key.
    let problems: Vec<Problem> = draft.view.as_ref().map_or_else(Vec::new, |flow| {
        view.problems
            .iter()
            .map(|problem| problem_of(problem, flow, &kinds))
            .collect()
    });
    // Each problem goes under the field it is about: a field left empty, or the list an
    // unwired variable's input was grown from. The rest goes above the fields.
    let field_of = |problem: &Problem| -> Option<String> {
        match &problem.concern {
            Concern::Field(key) => Some(key.clone()),
            Concern::Input(port) => kind.as_ref().and_then(|kind| {
                kind.dynamic_ports.iter().find_map(|ports| match &ports.source {
                    PortSource::ConfigList { list, .. } if port.starts_with(ports.prefix.as_ref()) => {
                        Some(list.to_string())
                    }
                    _ => None,
                })
            }),
            Concern::Whole => None,
        }
    };
    let placed: Vec<(Option<String>, String)> = problems
        .iter()
        .map(|problem| (field_of(problem), problem.said()))
        .collect();
    let has_field = |key: &String| {
        kind.as_ref()
            .is_some_and(|kind| kind.fields.iter().any(|field| field.key == key.as_str()))
    };
    let (path, tint) = node_glyph(kind.as_ref(), &config, &workspace.tree.read());
    let mut tabs = state.tab;
    rsx! {
        div { class: "flex h-tab shrink-0 items-center gap-1.5 border-b border-line px-gutter",
            {glyph(path, ICON_SIZE, &format!("shrink-0 {tint}"))}
            span { id: "flow-inspector-title", class: "min-w-0 flex-1 truncate text-sm text-ink", "{view.title}" }
            span { class: "shrink-0 font-mono text-2xs text-ink-faint", "{view.type_id}" }
        }
        div { role: "tablist", class: "flex shrink-0 items-center border-b border-line px-gutter",
            TabTrigger {
                id: "flow-tab-config".to_owned(),
                group: "flow-inspector",
                label: "Config".to_owned(),
                active: tab == InspectorTab::Config,
                onclick: move |_| tabs.set(InspectorTab::Config),
            }
            TabTrigger {
                id: "flow-tab-last-run".to_owned(),
                group: "flow-inspector",
                label: "Last run".to_owned(),
                active: tab == InspectorTab::LastRun,
                onclick: move |_| tabs.set(InspectorTab::LastRun),
            }
        }
        if tab == InspectorTab::Config {
            for (_, said) in placed.iter().filter(|(field, _)| field.as_ref().is_none_or(|key| !has_field(key))) {
                {problem_line(said)}
            }
            match kind {
                None => hint(&format!("preman does not know {}; the node stays as the file has it.", view.type_id)),
                // A block with nothing to set shows nothing: an empty tab says so on its own.
                Some(kind) if kind.fields.is_empty() => rsx! {},
                Some(kind) => {
                    let sections = Sections::of(&kind);
                    let picked = sections.language.map(|field| chosen(field, &config));
                    let under = |key: &str| {
                        placed
                            .iter()
                            .filter(|(field, _)| field.as_deref() == Some(key))
                            .map(|(_, said)| said.clone())
                            .collect::<Vec<_>>()
                    };
                    // The variables the request uses that no entry names: the card lists them, so
                    // the list here says they are there too.
                    let reading = Reading::of(&kind);
                    let used = view
                        .inputs
                        .iter()
                        .filter_map(|port| reading.as_ref()?.used(&port.id))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let used_under = |key: &str| {
                        reading
                            .as_ref()
                            .filter(|reading| reading.list == key && !used.is_empty())
                            .map(|_| format!("{USED_LINE}{used}"))
                    };
                    let editor = |field: &FieldSpec| rsx! {
                        FieldEditor {
                            key: "{field.key}",
                            node: node.clone(),
                            field: field.clone(),
                            value: config.get(field.key.as_ref()).cloned().unwrap_or(Value::Null),
                            modes: Reading::of(&kind).filter(|reading| reading.list == field.key.as_ref()).map(|reading| reading.modes.clone()),
                            picked: picked.clone(),
                        }
                        if let Some(line) = used_under(&field.key) {
                            p { class: "px-gutter pb-1.5 text-2xs text-ink-faint", "data-used-list": "{node}", "{line}" }
                        }
                        for said in under(&field.key) {
                            {problem_line(&said)}
                        }
                    };
                    let shown_code = sections.shown_code(&config);
                    let count = |field: &FieldSpec| config.get(field.key.as_ref()).and_then(Value::as_array).map_or(0, Vec::len);
                    // A setting with a problem is never folded out of sight.
                    let open = state.expanded.read().contains(&node)
                        || sections.settings.iter().any(|field| !under(&field.key).is_empty());
                    let fold_node = node.clone();
                    let settings = sections.settings.len();
                    rsx! {
                        div { class: "flex flex-col py-1",
                            if !shown_code.is_empty() {
                                section { "data-config-section": "code",
                                    if let Some(field) = sections.language {
                                        {editor(field)}
                                    }
                                    for field in shown_code.iter() {
                                        {editor(field)}
                                    }
                                }
                            }
                            if let Some(field) = sections.request {
                                section { "data-config-section": "request", {editor(field)} }
                            }
                            if let Some(field) = sections.list {
                                section { "data-config-section": "list",
                                    h3 { class: CONFIG_HEADING, "{field.label} ({count(field)})" }
                                    {editor(&FieldSpec { label: "".into(), ..field.clone() })}
                                }
                            }
                            if let Some(field) = sections.environment {
                                section { "data-config-section": "environment", {editor(field)} }
                            }
                            if settings > 0 && (sections.request.is_some() || sections.list.is_some() || sections.environment.is_some() || !shown_code.is_empty()) {
                                section { "data-config-section": "settings",
                                    button {
                                        id: "flow-settings-toggle",
                                        r#type: "button",
                                        class: "{CONFIG_HEADING} flex w-full items-center gap-1.5 text-left hover:text-ink",
                                        "aria-expanded": "{open}",
                                        onclick: move |_| {
                                            let mut expanded = state.expanded;
                                            let mut folds = expanded.write();
                                            if !folds.remove(&fold_node) {
                                                folds.insert(fold_node.clone());
                                            }
                                        },
                                        {glyph(if open { icons::CARET_DOWN } else { icons::CARET_RIGHT }, CARET_SIZE, "shrink-0 text-glyph")}
                                        "Additional settings ({settings})"
                                    }
                                    if open {
                                        for field in sections.settings.iter() {
                                            {editor(field)}
                                        }
                                    }
                                }
                            } else {
                                for field in sections.settings.iter() {
                                    {editor(field)}
                                }
                            }
                        }
                    }
                }
            }
        } else {
            LastRun { node: node.clone(), type_id: view.type_id.clone() }
        }
    }
}

/// What keeps the block from running, under what it is about: a warning while the flow is being
/// built, not an error.
/// Before the variables a request uses that no entry names.
const USED_LINE: &str = "The request also uses, from the environment until wired: ";

fn problem_line(said: &str) -> Element {
    rsx! {
        p { class: "flex items-start gap-1.5 px-gutter pt-1 pb-1.5 text-xs text-warn", "data-problem-line": "",
            {glyph(icons::WARNING_FILL, MARK_SIZE, "mt-0.5 shrink-0")}
            span { class: "min-w-0 whitespace-pre-line", "{said}" }
        }
    }
}

/// Every request in the workspace, named, with its verb and where it lives: two requests of one
/// name in two folders read apart, and the filter finds either.
fn request_choices(tree: &Tree) -> Vec<Choice> {
    tree.nodes
        .iter()
        .filter(|node| node.kind == CatalogNodeKind::Request)
        .map(|node| {
            let verb = match verb(node) {
                Verb::Grpc => GRPC_LABEL.to_owned(),
                Verb::Kafka { label } => label.to_owned(),
                Verb::Sql => SQL_LABEL.to_owned(),
                Verb::Http { label, .. } => label.to_uppercase(),
                Verb::Unsupported => UNSUPPORTED_LABEL.to_owned(),
            };
            let place = tree
                .ancestors(&node.id)
                .iter()
                .filter_map(|id| tree.get(id).map(|group| group.name.as_str()))
                .collect::<Vec<_>>()
                .join(" / ");
            Choice {
                detail: Some(format!("{verb} · {place}")),
                ..Choice::new(node.id.clone(), node.name.clone())
            }
        })
        .collect()
}

/// One descriptor field: its label, the editor its kind calls for, and its help.
#[component]
fn FieldEditor(
    node: String,
    field: FieldSpec,
    value: Value,
    /// For a list whose entries read a path or hold a value: how to tell which.
    #[props(default)]
    modes: Option<EntryModes>,
    /// The option the kind's language field reads, for a code field written in it.
    #[props(default)]
    picked: Option<String>,
) -> Element {
    let state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let mut invalid = use_signal(|| None::<String>);
    // A request field's choices, built once per catalog rather than once per paint.
    let picks_request = matches!(field.kind, FieldKind::RequestRef);
    let request_choices = use_memo(move || {
        if picks_request {
            Rc::new(request_choices(&workspace.tree.read()))
        } else {
            Rc::default()
        }
    });
    let key = field.key.to_string();
    let id = format!("flow-field-{key}");
    let set = {
        let node = node.clone();
        let key = key.clone();
        move |value: Value| {
            state.edit(
                session,
                workspace,
                vec![FlowEditOp::SetField {
                    node: node.clone(),
                    path: vec![key.clone()],
                    value,
                }],
            );
        }
    };
    let text = match &value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    let editor = match &field.kind {
        FieldKind::Text | FieldKind::Template | FieldKind::PathRef | FieldKind::ConnectionRef => rsx! {
            input {
                id: "{id}",
                class: if matches!(field.kind, FieldKind::Template | FieldKind::PathRef) { format!("{FIELD} font-mono") } else { FIELD.to_owned() },
                value: "{text}",
                onchange: move |event| set(text_value(event.value())),
            }
        },
        FieldKind::Number => rsx! {
            input {
                id: "{id}",
                r#type: "number",
                class: "{FIELD} font-mono",
                value: "{text}",
                onchange: move |event| set(number_value(&event.value())),
            }
        },
        FieldKind::Duration => rsx! {
            div { class: "flex items-center gap-2",
                input {
                    id: "{id}",
                    r#type: "number",
                    min: "0",
                    class: "{FIELD} font-mono",
                    value: "{text}",
                    onchange: move |event| set(number_value(&event.value())),
                }
                span { class: HELP, "ms" }
            }
        },
        FieldKind::Bool => {
            let on = value.as_bool().unwrap_or(false);
            rsx! {
                input {
                    id: "{id}",
                    r#type: "checkbox",
                    class: "size-4 self-start accent-accent",
                    checked: on,
                    onchange: move |event| set(Value::Bool(event.checked())),
                }
            }
        }
        FieldKind::Layered => {
            let own = value.as_bool();
            let inherited = state
                .draft
                .read()
                .as_ref()
                .and_then(|draft| draft.view.as_ref())
                .map(|view| view.scripts_write)
                .unwrap_or_default();
            let (on, from) = inherited.of(own);
            let said = layered_said(on, from);
            let inherit = set.clone();
            rsx! {
                div { class: "flex items-center gap-2",
                    input {
                        id: "{id}",
                        r#type: "checkbox",
                        class: "size-4 accent-accent",
                        checked: on,
                        "data-layer": layer_name(from),
                        onchange: move |event| set(Value::Bool(event.checked())),
                    }
                    span { id: "{id}-from", class: "min-w-0 flex-1 truncate text-2xs text-ink-faint", "{said}" }
                    if own.is_some() {
                        Button {
                            variant: Variant::Quiet,
                            id: format!("{id}-inherit"),
                            onclick: move |_| inherit(Value::Null),
                            "Inherit"
                        }
                    }
                }
            }
        }
        // A choice whose options are named reads as the option the engine applies; one that is
        // not keeps an unset Default.
        FieldKind::Choice { options, labels } if !labels.is_empty() => rsx! {
            Select {
                id: id.clone(),
                label: field.label.to_string(),
                full: true,
                value: chosen(&field, &json!({ field.key.to_string(): value.clone() })),
                choices: options
                    .iter()
                    .map(|option| Choice::new(option.to_string(), option_label(&field, option).unwrap_or_else(|| option.to_string())))
                    .collect::<Vec<_>>(),
                on_change: move |value: String| set(Value::String(value)),
            }
        },
        FieldKind::Choice { options, .. } => rsx! {
            Select {
                id: id.clone(),
                label: field.label.to_string(),
                full: true,
                value: text.clone(),
                choices: std::iter::once(Choice::new(String::new(), DEFAULT_CHOICE.to_owned()))
                    .chain(options.iter().map(|option| Choice::new(option.to_string(), option.to_string())))
                    .collect::<Vec<_>>(),
                on_change: move |value: String| set(if value.is_empty() { Value::Null } else { Value::String(value) }),
            }
        },
        FieldKind::RequestRef => {
            let current = value.get("path").and_then(Value::as_str).unwrap_or_default().to_owned();
            rsx! {
                Select {
                    id: id.clone(),
                    label: field.label.to_string(),
                    full: true,
                    filter: true,
                    value: current,
                    choices: request_choices.read().as_ref().clone(),
                    on_change: move |picked: String| {
                        let tree = workspace.tree.peek();
                        if let Some(request) = tree.get(&picked).filter(|node| node.kind == CatalogNodeKind::Request) {
                            set(json!({ "name": request.name, "method": request.label, "path": request.id }));
                        }
                    },
                }
            }
        }
        FieldKind::FlowRef => {
            let tree = workspace.tree.read().clone();
            let choices = tree
                .flows()
                .map(|flow| Choice::new(flow.id.clone(), flow.name.clone()))
                .collect::<Vec<_>>();
            rsx! {
                Select {
                    id: id.clone(),
                    label: field.label.to_string(),
                    full: true,
                    value: text.clone(),
                    choices,
                    on_change: move |value: String| set(Value::String(value)),
                }
            }
        }
        // preman runs every request with the run's environment, whatever the file names, so
        // there is nothing to choose: a select here offered a choice that did nothing.
        FieldKind::EnvironmentRef => rsx! {
            p { id: id.clone(), class: "text-xs text-ink", "{RUN_ENVIRONMENT}" }
        },
        FieldKind::Json => {
            let shown = if value.is_null() {
                String::new()
            } else {
                serde_json::to_string_pretty(&value).unwrap_or_default()
            };
            rsx! {
                textarea {
                    id: "{id}",
                    class: AREA,
                    spellcheck: false,
                    value: "{shown}",
                    onchange: move |event| {
                        let raw = event.value();
                        if raw.trim().is_empty() {
                            invalid.set(None);
                            set(Value::Null);
                            return;
                        }
                        match serde_json::from_str::<Value>(&raw) {
                            Ok(parsed) => {
                                invalid.set(None);
                                set(parsed);
                            }
                            Err(error) => invalid.set(Some(error.to_string())),
                        }
                    },
                }
            }
        }
        FieldKind::Schema => rsx! {
            SchemaField { id: id.clone(), value: value.clone(), on_change: set }
        },
        FieldKind::Code { lang, .. } => rsx! {
            CodeField {
                id: id.clone(),
                value: text.clone(),
                language: grammar(lang, picked.as_deref()),
                class: CODE_AREA,
                on_change: move |code: String| set(Value::String(code)),
            }
        },
        FieldKind::CodeList { lang, title, code, .. } => rsx! {
            CodeCases {
                id: id.clone(),
                value: value.clone(),
                title: title.to_string(),
                code: code.to_string(),
                language: grammar(lang, picked.as_deref()),
                noun: field.label.strip_suffix('s').unwrap_or(&field.label).to_owned(),
                on_change: set,
            }
        },
        FieldKind::KeyValues => rsx! {
            KeyValues { id: id.clone(), value: value.clone(), on_change: set, modes: modes.clone() }
        },
        FieldKind::Date | FieldKind::DateTime => rsx! {
            input {
                id: "{id}",
                r#type: if matches!(field.kind, FieldKind::Date) { "date" } else { "datetime-local" },
                class: "{FIELD} font-mono",
                value: "{text}",
                onchange: move |event| set(text_value(event.value())),
            }
        },
        FieldKind::NodeRef { of, .. } => {
            let named = state
                .draft
                .read()
                .as_ref()
                .map(|draft| named_nodes(&draft.doc, of))
                .unwrap_or_default();
            // Unset, the list opens on what to do; once set, the blank choice is gone.
            let unset = !named.iter().any(|(node, _)| *node == text);
            let choices = unset
                .then(|| Choice::new(String::new(), format!("Select a {}", field.label.to_lowercase())))
                .into_iter()
                .chain(named.into_iter().map(|(node, name)| Choice::new(node, name)))
                .collect::<Vec<_>>();
            rsx! {
                Select {
                    id: id.clone(),
                    label: field.label.to_string(),
                    full: true,
                    value: if unset { String::new() } else { text.clone() },
                    choices,
                    on_change: move |value: String| set(Value::String(value)),
                }
            }
        }
        FieldKind::ConfigRef => rsx! {
            ConfigField { node: node.clone(), id: id.clone(), value: text.clone() }
        },
    };
    let missing = field.required && unfilled(&value);
    rsx! {
        div { class: ROW,
            label { r#for: "{id}", class: LABEL,
                "{field.label}"
                if missing {
                    span { class: REQUIRED, "{REQUIRED_WORD}" }
                }
            }
            {editor}
            if let Some(error) = invalid() {
                p { class: "text-2xs text-danger", "{error}" }
            }
            if let Some(help) = field.help.as_ref() {
                p { class: HELP, "{help}" }
            }
        }
    }
}

/// One of the flow's configurations, picked by `@global/<id>`, and under the pick its name, type
/// and value, written where Postman keeps them. A new one is made and picked in one edit.
#[component]
fn ConfigField(node: String, id: String, value: String) -> Element {
    let state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let doc = state
        .draft
        .read()
        .as_ref()
        .map(|draft| draft.doc.clone())
        .unwrap_or_default();
    let named = configurations(&doc);
    let picked = value.strip_prefix(GLOBAL_PREFIX).unwrap_or_default().to_owned();
    let definition = configuration(&doc, &picked).cloned();
    let unset = definition.is_none();
    let choices = unset
        .then(|| Choice::new(String::new(), NO_CONFIGURATION))
        .into_iter()
        .chain(
            named
                .iter()
                .map(|(config, name)| Choice::new(format!("{GLOBAL_PREFIX}{config}"), name.clone())),
        )
        .collect::<Vec<_>>();
    let field = node.clone();
    let key = id.strip_prefix("flow-field-").unwrap_or(&id).to_owned();
    let pick = {
        let key = key.clone();
        move |chosen: String| {
            state.edit(
                session,
                workspace,
                vec![FlowEditOp::SetField {
                    node: field.clone(),
                    path: vec![key.clone()],
                    value: Value::String(chosen),
                }],
            );
        }
    };
    let create = {
        let doc = doc.clone();
        let count = named.len();
        move |_| {
            let config = new_id(&doc, count);
            state.edit(
                session,
                workspace,
                vec![
                    FlowEditOp::SetConfiguration {
                        id: config.clone(),
                        definition: json!({
                            "def": { "schema": { "type": STRING_TYPE }, "required": false, "secret": false },
                            "ui": { "color": "grey", "description": "", "name": format!("configuration{}", count + 1) },
                        }),
                        value: json!(""),
                    },
                    FlowEditOp::SetField {
                        node: node.clone(),
                        path: vec![key.clone()],
                        value: Value::String(format!("{GLOBAL_PREFIX}{config}")),
                    },
                ],
            );
        }
    };
    let details = definition.map(|definition| {
        let held = configuration_value(&doc, &picked)
            .map(|value| match value {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            })
            .unwrap_or_default();
        let name = definition
            .pointer("/ui/name")
            .and_then(Value::as_str)
            .unwrap_or(&picked)
            .to_owned();
        let kind = definition
            .pointer("/def/schema/type")
            .and_then(Value::as_str)
            .unwrap_or(STRING_TYPE)
            .to_owned();
        let write = {
            let picked = picked.clone();
            move |definition: Value, value: String| {
                state.edit(
                    session,
                    workspace,
                    vec![FlowEditOp::SetConfiguration {
                        id: picked.clone(),
                        definition,
                        value: Value::String(value),
                    }],
                );
            }
        };
        let renamed = {
            let (definition, held, write) = (definition.clone(), held.clone(), write.clone());
            move |event: FormEvent| {
                let mut next = definition.clone();
                next["ui"]["name"] = Value::String(event.value());
                write(next, held.clone());
            }
        };
        let retyped = {
            let (definition, held, write) = (definition.clone(), held.clone(), write.clone());
            move |chosen: String| {
                let mut next = definition.clone();
                next["def"]["schema"]["type"] = Value::String(chosen);
                write(next, held.clone());
            }
        };
        let revalued = move |event: FormEvent| write(definition.clone(), event.value());
        rsx! {
            label { r#for: "{id}-name", class: LABEL, "Name" }
            input { id: "{id}-name", class: FIELD, value: "{name}", onchange: renamed }
            label { r#for: "{id}-type", class: LABEL, "Type" }
            Select {
                id: format!("{id}-type"),
                label: "Type".to_owned(),
                full: true,
                value: kind,
                choices: CONFIGURATION_TYPES.iter().map(|(kind, label)| Choice::new(*kind, *label)).collect::<Vec<_>>(),
                on_change: retyped,
            }
            label { r#for: "{id}-value", class: LABEL, "Value" }
            input {
                id: "{id}-value",
                class: "{FIELD} font-mono",
                value: "{held}",
                placeholder: "{{{{variable}}}}",
                onchange: revalued,
            }
        }
    });
    rsx! {
        div { class: "flex flex-col gap-1",
            div { class: "flex items-center gap-1.5",
                div { class: "min-w-0 flex-1",
                    Select {
                        id: id.clone(),
                        label: "Configuration".to_owned(),
                        full: true,
                        value: if unset { String::new() } else { value.clone() },
                        choices,
                        on_change: pick,
                    }
                }
                Button { variant: Variant::Neutral, id: format!("{id}-new"), onclick: create, "New" }
            }
            {details}
        }
    }
}

/// The grammar a code field is highlighted in: the option its language field picks, else its own.
fn grammar(lang: &str, picked: Option<&str>) -> CodeLanguage {
    match picked.unwrap_or(lang) {
        "ts" | "typescript" => CodeLanguage::Typescript,
        "fql" => CodeLanguage::Fql,
        "json" => CodeLanguage::Json,
        _ => CodeLanguage::Text,
    }
}

/// A script in the code island. The island keeps the text it is typing; the field hears it when
/// it commits, on blur or after a pause.
#[component]
fn CodeField(
    id: String,
    value: String,
    language: CodeLanguage,
    #[props(default = true)] gutter: bool,
    class: &'static str,
    #[props(default)] label: Option<String>,
    on_change: EventHandler<String>,
) -> Element {
    let appearance = use_context::<AppearanceStore>();
    let variant = use_memo(move || (appearance.preferences)().theme().variant);
    let mut focus = use_signal(|| 0_u32);
    let shown = value.clone();
    rsx! {
        // Focusable, so a press on the card's script lands the caret in it.
        div {
            id: "{id}",
            class,
            tabindex: "-1",
            role: "group",
            "aria-label": label.unwrap_or_default(),
            "data-code-field": "{id}",
            onfocus: move |_| focus += 1,
            CodeEditor {
                doc: shown,
                variant,
                language,
                gutter,
                focus_requests: focus,
                on_event: move |event| {
                    if let EditorEvent::Commit { doc } = event
                        && doc != value
                    {
                        on_change.call(doc);
                    }
                },
                class: "flex flex-col",
            }
        }
    }
}

/// A JSON Schema in the code island, and under it an example to infer one from: the example is
/// the panel's alone and never written to the flow.
#[component]
fn SchemaField(id: String, value: Value, on_change: EventHandler<Value>) -> Element {
    let mut invalid = use_signal(|| None::<String>);
    let mut example = use_signal(String::new);
    let mut failed = use_signal(|| None::<String>);
    let shown = match &value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    };
    // A press asks; the example may still be on its way from the island, committed by the blur
    // the press caused, so an empty one waits for it rather than failing.
    let mut asked = use_signal(|| false);
    let generate = move |json: String| {
        spawn(async move {
            match bridge::engine::<Value>(EngineCall::FlowSchemaFromExample { json }).await {
                Ok(schema) => {
                    failed.set(None);
                    invalid.set(None);
                    on_change.call(schema);
                }
                Err(error) => failed.set(Some(error.message)),
            }
        });
    };
    use_effect(move || {
        let text = example();
        if *asked.peek() && !text.trim().is_empty() {
            asked.set(false);
            generate(text);
        }
    });
    let press = move |_| {
        let text = example.peek().clone();
        if text.trim().is_empty() {
            asked.set(true);
            failed.set(Some(NO_EXAMPLE.to_owned()));
        } else {
            generate(text);
        }
    };
    rsx! {
        div { class: "flex flex-col gap-2",
            CodeField {
                id: id.clone(),
                value: shown,
                language: CodeLanguage::Json,
                class: CODE_AREA,
                on_change: move |text: String| {
                    if text.trim().is_empty() {
                        invalid.set(None);
                        on_change.call(Value::Null);
                        return;
                    }
                    match serde_json::from_str::<Value>(&text) {
                        Ok(parsed) => {
                            invalid.set(None);
                            on_change.call(parsed);
                        }
                        Err(error) => invalid.set(Some(error.to_string())),
                    }
                },
            }
            if let Some(error) = invalid() {
                p { class: "text-2xs text-danger", "{error}" }
            }
            label { r#for: "{id}-example", class: LABEL, "{EXAMPLE_LABEL}" }
            CodeField {
                id: format!("{id}-example"),
                value: example(),
                language: CodeLanguage::Json,
                gutter: false,
                class: EXAMPLE_AREA,
                label: Some(EXAMPLE_LABEL.to_owned()),
                on_change: move |text: String| example.set(text),
            }
            div { class: "flex items-center gap-2",
                Button {
                    variant: Variant::Neutral,
                    // Never disabled: the example commits on the blur this very press causes.
                    id: format!("{id}-generate"),
                    onclick: press,
                    "{GENERATE_SCHEMA}"
                }
                if let Some(error) = failed() {
                    p { class: "min-w-0 truncate text-2xs text-danger", title: "{error}", "{error}" }
                }
            }
        }
    }
}

/// A list of titled expressions, as Condition's cases: each a name, its code and a way out.
#[component]
fn CodeCases(
    id: String,
    value: Value,
    title: String,
    code: String,
    language: CodeLanguage,
    /// One entry, as the field's label names them: `Condition`.
    noun: String,
    on_change: EventHandler<Value>,
) -> Element {
    let items: Vec<Value> = value.as_array().cloned().unwrap_or_default();
    let add_label = format!("Add {}", noun.to_lowercase());
    let add_items = items.clone();
    let (add_title, add_code) = (title.clone(), code.clone());
    rsx! {
        div { id: "{id}", class: "flex flex-col gap-2",
            for (index, item) in items.iter().enumerate() {
                {
                    let row = item.get("id").and_then(Value::as_str).map_or_else(|| index.to_string(), str::to_owned);
                    let name = item.get(title.as_str()).and_then(Value::as_str).unwrap_or_default().to_owned();
                    let expression = item.get(code.as_str()).and_then(Value::as_str).unwrap_or_default().to_owned();
                    let (name_items, code_items, drop_items) = (items.clone(), items.clone(), items.clone());
                    let (title, code) = (title.clone(), code.clone());
                    rsx! {
                        div { key: "{row}", class: "flex flex-col gap-1", "data-entry": "{row}",
                            div { class: "flex items-center gap-1",
                                input {
                                    class: FIELD,
                                    "aria-label": CASE_NAME,
                                    placeholder: CASE_NAME,
                                    value: "{name}",
                                    onchange: move |event| on_change.call(with_item(&name_items, index, &title, Value::String(event.value()))),
                                }
                                {remove_button(on_change, index, drop_items)}
                            }
                            CodeField {
                                id: format!("{id}-{row}"),
                                value: expression,
                                language,
                                gutter: false,
                                class: CASE_AREA,
                                label: Some(name.clone()),
                                on_change: move |text: String| on_change.call(with_item(&code_items, index, &code, Value::String(text))),
                            }
                        }
                    }
                }
            }
            div {
                Button {
                    variant: Variant::Quiet,
                    onclick: move |_| {
                        let mut items = add_items.clone();
                        let taken: Vec<String> = items
                            .iter()
                            .filter_map(|item| item.get("id").and_then(Value::as_str).map(str::to_owned))
                            .collect();
                        let mut entry = Map::new();
                        entry.insert("id".to_owned(), Value::String(item_id(&taken)));
                        // Named as its port will read until it is renamed: `Condition 2`.
                        entry.insert(add_title.clone(), Value::String(format!("{noun} {}", items.len() + 1)));
                        entry.insert(add_code.clone(), Value::String(String::new()));
                        items.push(Value::Object(entry));
                        on_change.call(Value::Array(items));
                    },
                    "{add_label}"
                }
            }
        }
    }
}

/// A list of keyed items, as a kind's `inputs`, `outputs` and `requestVariables` are: each item
/// keeps the fields the page does not know, and a new one gets an id the ports are named after.
#[component]
fn KeyValues(
    id: String,
    value: Value,
    on_change: EventHandler<Value>,
    /// How an entry reads a path or holds its own value, for a list whose kind says so.
    #[props(default)]
    modes: Option<EntryModes>,
) -> Element {
    let items: Vec<Value> = value.as_array().cloned().unwrap_or_default();
    let has_values = modes.is_some() || items.iter().any(|item| item.get("value").is_some());
    let add_items = items.clone();
    let add_modes = modes.clone();
    rsx! {
        div { id: "{id}", class: "flex flex-col gap-1",
            for (index, item) in items.iter().enumerate() {
                {
                    let key = item.get("key").and_then(Value::as_str).unwrap_or_default().to_owned();
                    let shown = item.get("value").map(|value| match value {
                        Value::String(text) => text.clone(),
                        Value::Null => String::new(),
                        other => other.to_string(),
                    });
                    let (key_items, value_items, drop_items) = (items.clone(), items.clone(), items.clone());
                    // An entry keeps its row by its own id, so removing one above does not hand its
                    // half-typed text to the next.
                    let row = item.get("id").and_then(Value::as_str).map_or_else(|| index.to_string(), str::to_owned);
                    let reads = modes.as_ref().map(|modes| {
                        item.get(modes.key.as_ref()).and_then(Value::as_str) == Some(modes.reference.as_ref())
                    });
                    let value_key = modes.as_ref().map_or_else(|| "value".to_owned(), |modes| modes.value.to_string());
                    let switch = modes.clone().map(|modes| {
                        let mode = |reads_path: bool, text: &'static str| {
                            let items = items.clone();
                            let modes = modes.clone();
                            let pressed = reads == Some(reads_path);
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: MODE_BUTTON,
                                    "aria-pressed": "{pressed}",
                                    "data-entry-mode": if reads_path { "reference" } else { "literal" },
                                    onclick: move |_| {
                                        if !pressed {
                                            let mode = if reads_path { &modes.reference } else { &modes.literal };
                                            let switched = with_item(&items, index, &modes.key, Value::from(mode.as_ref()));
                                            let switched = with_item(switched.as_array().map_or(&[][..], Vec::as_slice), index, &modes.value, Value::from(""));
                                            on_change.call(switched);
                                        }
                                    },
                                    "{text}"
                                }
                            }
                        };
                        rsx! {
                            div { class: MODE_SWITCH, role: "group", "aria-label": "Where the value comes from",
                                {mode(false, "Value")}
                                {mode(true, "From input")}
                            }
                        }
                    });
                    let placeholder = if reads == Some(true) { "body.token" } else { "" };
                    rsx! {
                        div { key: "{row}", class: "flex flex-col gap-1", "data-entry": "{row}",
                            div { class: "flex items-center gap-1",
                                input {
                                    class: "{FIELD} font-mono",
                                    "aria-label": "Key",
                                    value: "{key}",
                                    onchange: move |event| on_change.call(with_item(&key_items, index, "key", Value::String(event.value()))),
                                }
                                if has_values {
                                    input {
                                        class: "{FIELD} font-mono",
                                        "aria-label": if reads == Some(true) { "Path" } else { "Value" },
                                        placeholder,
                                        value: "{shown.clone().unwrap_or_default()}",
                                        onchange: move |event| on_change.call(with_item(&value_items, index, &value_key, text_value(event.value()))),
                                    }
                                }
                                {remove_button(on_change, index, drop_items)}
                            }
                            {switch}
                        }
                    }
                }
            }
            div {
                Button {
                    variant: Variant::Quiet,
                    onclick: move |_| {
                        let mut items = add_items.clone();
                        let taken: Vec<String> = items
                            .iter()
                            .filter_map(|item| item.get("id").and_then(Value::as_str).map(str::to_owned))
                            .collect();
                        let mut entry = Map::new();
                        entry.insert("id".to_owned(), Value::String(item_id(&taken)));
                        match &add_modes {
                            // A new variable reads its port: that is what wiring it is for.
                            Some(modes) => {
                                entry.insert("type".to_owned(), Value::from(modes.entry_type.as_ref()));
                                entry.insert(modes.key.to_string(), Value::from(modes.reference.as_ref()));
                                entry.insert(modes.value.to_string(), Value::from(""));
                                entry.insert("key".to_owned(), Value::String(String::new()));
                            }
                            None => {
                                entry.insert("key".to_owned(), Value::String(String::new()));
                                if has_values {
                                    entry.insert("value".to_owned(), Value::String(String::new()));
                                }
                            }
                        }
                        items.push(Value::Object(entry));
                        on_change.call(Value::Array(items));
                    },
                    "Add"
                }
            }
        }
    }
}

fn remove_button(on_change: EventHandler<Value>, index: usize, items: Vec<Value>) -> Element {
    rsx! {
        button {
            r#type: "button",
            class: "flex size-control shrink-0 items-center justify-center rounded-sm text-glyph hover:bg-hover hover:text-ink",
            "aria-label": "Remove",
            title: "Remove",
            onclick: move |_| {
                let mut items = items.clone();
                items.remove(index);
                on_change.call(Value::Array(items));
            },
            {glyph(crate::icons::CLOSE, ICON_SIZE, "")}
        }
    }
}

fn with_item(items: &[Value], index: usize, key: &str, value: Value) -> Value {
    let mut items = items.to_vec();
    if let Some(Value::Object(item)) = items.get_mut(index) {
        item.insert(key.to_owned(), value);
    }
    Value::Array(items)
}

/// An item id as the engine writes them: eight of `[a-z0-9]`, not taken in this list.
fn item_id(taken: &[String]) -> String {
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut seed = (crate::dom::epoch_ms() as u64) ^ ((taken.len() as u64) << 32);
    loop {
        let mut id = String::with_capacity(8);
        for _ in 0..8 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            id.push(char::from(ALPHABET[(seed % ALPHABET.len() as u64) as usize]));
        }
        if !taken.contains(&id) {
            return id;
        }
    }
}

/// What a layered switch says beside itself: its state, and which layer gave it.
fn layered_said(on: bool, from: SettingLayer) -> String {
    let state = if on { "On" } else { "Off" };
    match from {
        SettingLayer::Block => format!("{state}, set on this block"),
        SettingLayer::Default => format!("{state}, {}", from.from_where()),
        layer => format!("{state}, from {}", layer.from_where()),
    }
}

fn layer_name(layer: SettingLayer) -> &'static str {
    match layer {
        SettingLayer::Block => "block",
        SettingLayer::Flow => "flow",
        SettingLayer::Workspace => "workspace",
        SettingLayer::Default => "default",
    }
}

fn text_value(text: String) -> Value {
    if text.is_empty() {
        Value::Null
    } else {
        Value::String(text)
    }
}

fn number_value(text: &str) -> Value {
    if let Ok(whole) = text.trim().parse::<i64>() {
        return Value::from(whole);
    }
    text.trim().parse::<f64>().map_or(Value::Null, Value::from)
}

/// The selected node's firings in the run shown, at the point it is scrubbed to.
#[component]
fn LastRun(node: String, type_id: String) -> Element {
    let state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let runs = session.flow_runs.read();
    let replayed = state.replayed.read();
    let file = state.node_id.read();
    let Some(run) = shown_run(&runs, &replayed, &state.pick.read(), &file) else {
        return hint("No run yet. Run the flow with Cmd+Enter.");
    };
    let fold = match *state.scrub.read() {
        Some(seq) => run.at(seq),
        None => run.fold.clone(),
    };
    let firings: Vec<Firing> = fold.firings_of(&node).cloned().collect();
    if firings.is_empty() {
        return hint("This node did not fire in the run shown.");
    }
    rsx! {
        div { class: "flex flex-col gap-3 p-gutter",
            for firing in firings.iter().rev() {
                {firing_detail(state, run, firing, &type_id)}
            }
        }
    }
}

/// One firing as the inspector and the drawer's detail pane show it.
pub fn firing_detail(state: FlowState, run: &Run, firing: &Firing, type_id: &str) -> Element {
    let (outcome, tone) = firing.outcome();
    let took = protocol::flow::duration(firing.ms);
    let custom = CUSTOM_INSPECTORS
        .iter()
        .find(|(id, _)| *id == type_id)
        .map(|(_, render)| render(firing));
    let lineage = lineage_of(&run.events, firing);
    let mut lit = state.lineage;
    let number = firing.firing;
    let title = |id: &str| title_of(state, id);
    rsx! {
        section { class: "flex flex-col gap-1", "data-firing": "{firing.node}:{number}",
            div { class: "flex items-center gap-2 text-xs",
                span { class: "text-ink", "Firing {number}" }
                span { class: "{log_tone_class(tone)}", "{outcome}" }
                div { class: "flex-1" }
                if firing.status.is_some() {
                    span { class: "font-mono text-2xs text-ink-faint tabular-nums", "{took}" }
                }
            }
            if let Some(error) = firing.error.as_ref() {
                p { class: "text-xs text-danger", "{error}" }
            }
            {custom}
            if !firing.inputs.is_empty() {
                p { class: SECTION, "Inputs" }
                FiringInputs { node: firing.node.clone(), firing: number }
            }
            if !firing.emitted.is_empty() {
                p { class: SECTION, "Outputs" }
                for (port, packet) in firing.emitted.iter() {
                    p { key: "{port}-{packet.id}", class: "font-mono text-2xs text-ink-faint", "{port}" }
                    {packet_block(run, packet)}
                }
            }
            for note in firing.notes.iter() {
                p { class: "text-xs text-ink-dim", "{note}" }
            }
            for (index, write) in firing.writes.iter().enumerate() {
                WrittenValues { key: "{index}", table: write_table(write) }
            }
            if !lineage.chain.is_empty() {
                p { class: SECTION, "Where this came from" }
                ol { class: "flex flex-col",
                    for link in lineage.chain.iter() {
                        li { key: "{link.packet.id}", class: "flex h-row items-center gap-2 text-xs",
                            span { class: "min-w-0 truncate text-ink", {title(&link.node)} }
                            span { class: "shrink-0 text-2xs text-ink-faint", title: "{link.port}", {port_label_of(state, &link.node, &link.port)} }
                            span { class: "min-w-0 flex-1 truncate font-mono text-2xs text-ink-dim", "{link.packet.preview}" }
                        }
                    }
                }
                div {
                    Button {
                        variant: Variant::Quiet,
                        id: "flow-lineage".to_owned(),
                        onclick: move |_| lit.set(Some(lineage.clone())),
                        "Show the path"
                    }
                }
            }
        }
    }
}

/// What a request's scripts set in the environment: saved to its file, or refused and why.
#[component]
fn WrittenValues(table: WriteTable) -> Element {
    let copied = use_signal(|| None::<usize>);
    let tone = if table.refused { "text-warn" } else { "text-ink" };
    let title = table.file.clone().unwrap_or_default();
    // The name is what a reader looks for, so it keeps the widest share; Before is the one to cut.
    let width = if table.before { "w-2/5" } else { "w-1/2" };
    rsx! {
        div { class: "flex flex-col gap-1 pt-2", "data-env-write": if table.refused { "refused" } else { "saved" },
            p { class: "flex items-center gap-1.5 text-xs {tone}", title: "{title}",
                if table.refused {
                    {glyph(icons::WARNING_FILL, MARK_SIZE, "shrink-0")}
                }
                span { class: "min-w-0", "{table.heading}" }
            }
            div { class: WRITE_FRAME,
                table { class: WRITE_TABLE,
                    thead {
                        tr { class: WRITE_HEAD_ROW,
                            th { class: "{WRITE_HEAD_CELL} {width}", "Variable" }
                            if table.before {
                                th { class: "{WRITE_HEAD_CELL} w-1/4", "Before" }
                            }
                            th { class: WRITE_HEAD_CELL, "Value" }
                        }
                    }
                    tbody {
                        for (index, row) in table.rows.iter().enumerate() {
                            tr { key: "{row.key}", class: WRITE_ROW, "data-env-row": "{row.key}",
                                td { class: WRITE_NAME, title: "{row.key}", "{row.key}" }
                                if table.before {
                                    td { class: "{WRITE_VALUE} text-ink-faint", title: row.before.clone().unwrap_or_default(),
                                        onclick: copy_on_click(row.before.clone().unwrap_or_default(), index, copied),
                                        {written(row.before.as_deref(), false)}
                                    }
                                }
                                td {
                                    class: "{WRITE_VALUE} text-ink-dim",
                                    title: "{row.value}",
                                    "data-changed": if row.changed && table.before { "true" } else { "false" },
                                    "data-copied": if copied() == Some(index) { "true" } else { "false" },
                                    onclick: copy_on_click(row.value.clone(), index, copied),
                                    {written(Some(&row.value), row.changed && table.before)}
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A cell's words: the value, `empty` for an empty one, `not set` for a variable the environment
/// did not have.
fn written(value: Option<&str>, changed: bool) -> Element {
    match value {
        None => rsx! { span { class: WRITE_ABSENT, "{NOT_SET}" } },
        Some("") => rsx! { span { class: WRITE_ABSENT, "{EMPTY_VALUE}" } },
        Some(value) if changed => rsx! { span { class: WRITE_CHANGED, "{value}" } },
        Some(value) => rsx! { "{value}" },
    }
}

/// Copies a cell's whole value; the row says so for a moment.
fn copy_on_click(text: String, index: usize, mut copied: Signal<Option<usize>>) -> impl FnMut(MouseEvent) {
    move |_| {
        let text = text.clone();
        spawn(async move {
            if dom::copy_text(&text).await {
                copied.set(Some(index));
                dom::sleep(COPIED_MS).await;
                if copied() == Some(index) {
                    copied.set(None);
                }
            }
        });
    }
}

/// A packet the firing took or gave, read whole the way the card's panel reads it.
fn packet_block(run: &Run, packet: &PacketRef) -> Element {
    let shown = packet_shown(
        consume_context::<SessionStore>(),
        consume_context::<WorkspaceStore>(),
        run,
        packet,
    );
    rsx! {
        div { key: "{packet.id}", class: PACKET, "data-packet": "{packet.id}",
            PacketValue { shown }
        }
    }
}

/// The request node's own section: each request it sent, its status and its tests.
fn request_exchange(firing: &Firing) -> Element {
    rsx! {
        for (index, request) in firing.requests.iter().enumerate() {
            div { key: "{index}", class: "flex flex-col gap-1 text-xs",
                div { class: "flex min-w-0 items-center gap-1.5",
                    if let Some(method) = request.method.as_ref() {
                        span { class: "shrink-0 font-mono text-2xs uppercase {method_class(Some(method))}", "{method}" }
                    }
                    span { class: "min-w-0 flex-1 truncate font-mono text-2xs text-ink-faint", {address(request)} }
                    if let Some(code) = request.status.as_ref() {
                        {status_tag(&code.parse::<u16>().map_or_else(|_| Status::Name(code.clone()), Status::Code))}
                    }
                }
                // The firing's own error already says it when one request ended the node.
                if let Some(failure) = request.failure.as_ref().filter(|failure| firing.error.as_ref() != Some(failure)) {
                    p { class: "text-danger", "{failure}" }
                }
                if let Some((name, message)) = request.first_failed.as_ref() {
                    p { class: "text-ink-dim", "{name}: {message.clone().unwrap_or_default()}" }
                }
            }
        }
    }
}

/// Where a request went, without the verb its target starts with: the verb is drawn beside it.
fn address(request: &RequestDigest) -> String {
    match (request.target.as_deref(), request.method.as_deref()) {
        (Some(target), Some(method)) => target
            .strip_prefix(method)
            .map_or_else(|| target.to_owned(), |rest| rest.trim_start().to_owned()),
        (Some(target), None) => target.to_owned(),
        (None, _) => request.name.clone(),
    }
}

/// A node's title in the flow as drawn, its id when the file no longer has it.
pub fn title_of(state: FlowState, id: &str) -> String {
    state
        .draft
        .peek()
        .as_ref()
        .and_then(|draft| draft.view.as_ref())
        .and_then(|view| view.nodes.iter().find(|node| node.id == id))
        .map_or_else(|| id.to_owned(), |node| node.title.clone())
}

/// A port's label on a node as drawn: the file's port id is a key the reader never sees, so it is
/// said only when the node or its port is gone.
pub fn port_label_of(state: FlowState, node: &str, port: &str) -> String {
    state
        .draft
        .peek()
        .as_ref()
        .and_then(|draft| draft.view.as_ref())
        .and_then(|view| view.nodes.iter().find(|candidate| candidate.id == node))
        .and_then(|node| {
            node.inputs
                .iter()
                .chain(node.outputs.iter())
                .find(|candidate| candidate.id == port)
        })
        .map_or_else(|| port.to_owned(), |port| port.label.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::{collection, folder, request};

    #[test]
    fn given_two_requests_of_one_name_when_offered_then_each_says_where_it_lives() {
        let mut first = request("a/Login", "a", 1.0, 1);
        first.name = "Login".to_owned();
        let mut second = request("a/b/Login", "a/b", 1.0, 2);
        second.name = "Login".to_owned();
        let mut inner = folder("a/b", "a", 2.0, 1);
        inner.name = "b".to_owned();
        let tree = Tree::new(vec![collection("a", 0.0), first, inner, second]);

        let choices = request_choices(&tree);

        let shown: Vec<(&str, Option<&str>)> = choices
            .iter()
            .map(|choice| (choice.label.as_str(), choice.detail.as_deref()))
            .collect();
        assert_eq!(shown, [("Login", Some("GET · a")), ("Login", Some("GET · a / b"))]);
    }
}
