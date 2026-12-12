//! The variable manager: every layer, side by side, with the winner marked. Port of
//! `VariablesPane.tsx`.
//!
//! One column per layer, one row per key, and every value that loses struck through. The
//! precedence is core's: the engine answers with the chain `VariableStore` walks, so nothing here
//! can disagree with what a run does. Only the layers a workspace persists appear: globals, the
//! active tab's collection and the chosen environment.

use dioxus::prelude::*;
use protocol::{
    EngineCall, MutateOp, SnapshotEnvironment, VariableBinding, VariableLayer, VariableView, VariableWrite,
};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::Closure;

use crate::controls::{Banner, BannerPresence, BannerTone, CellField, IconButton, Tone};
use crate::dom;
use crate::icons::{self, ICON_SIZE, glyph};
use crate::menu::{ContextMenu, Entry};
use crate::model::stream::row_window;
use crate::popover::{Align, Anchor};
use crate::session::SessionStore;
use crate::shell::AppearanceStore;
use crate::token_box::{ClickedToken, READ_ONLY_HINT, TokenBox, session_environment};
use crate::workspace::WorkspaceStore;

const OVERSCAN: usize = 12;
const KEY_COLUMN: &str = "minmax(10rem, 1fr)";
const LAYER_COLUMN: &str = "minmax(12rem, 2fr)";
/// The add row's key input: it shares its cell with the plus icon, and a key is not interpolated.
const ADD_KEY_CLASS: &str = "h-row w-full min-w-0 truncate bg-transparent font-mono text-xs text-ink placeholder:text-ink-faint focus:bg-control focus:outline-none";
const HEADER_CELL_CLASS: &str = "px-2 text-2xs font-medium tracking-wide text-ink-faint uppercase";
/// An absent value, rather than an empty one. A blank cell cannot say which of the two it is.
const ABSENT: &str = "—";
const NO_ENVIRONMENT_LABEL: &str = "No environment";
/// What the copy's name starts as, so the dialog opens on a name no environment holds yet.
const COPY_SUFFIX: &str = " copy";
const LOADING_HINT: &str = "Reading variables…";
const NO_VARIABLES_HINT: &str = "This workspace defines no variables yet.";
const HINT_CLASS: &str = "p-gutter text-xs text-ink-faint";
const USE_CLASS: &str = "shrink-0 rounded-sm px-1 text-2xs text-ink-dim hover:bg-hover hover:text-ink";
/// The viewport before the scroll container has reported one: enough rows for a tall window.
const FALLBACK_VIEWPORT_PX: f64 = 1200.0;
const ESCAPE: &str = "Escape";

#[derive(Clone, Copy, PartialEq)]
enum Copy {
    Same,
    Other,
}

/// The naming dialog's title for a copy of `source`, kept shared or personal by `personal`.
fn duplicate_title(source: &SnapshotEnvironment, personal: bool) -> String {
    let home = if personal == source.personal {
        ""
    } else if personal {
        " as personal"
    } else {
        " as shared"
    };
    format!("Duplicate “{}”{home}", source.name)
}

/// Winner, loser, or nothing at all. The one place a scope becomes a tone.
fn tone_for(scope: &str, binding: &VariableBinding, present: bool) -> Tone {
    if !present {
        Tone::Muted
    } else if binding.scope == scope {
        Tone::Normal
    } else {
        Tone::Struck
    }
}

/// New keys go to the environment when there is one: it is the layer that wins.
fn writable_layer(layers: &[VariableLayer]) -> Option<&VariableLayer> {
    layers
        .iter()
        .find(|layer| layer.writable && layer.scope == "environment")
        .or_else(|| layers.iter().find(|layer| layer.writable))
}

fn template(layers: &[VariableLayer]) -> String {
    std::iter::once(KEY_COLUMN)
        .chain(layers.iter().map(|_| LAYER_COLUMN))
        .collect::<Vec<_>>()
        .join(" ")
}

fn value_text(layer: &VariableLayer, key: &str) -> Option<String> {
    layer.values.get(key).map(|value| match value {
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    })
}

/// `useEscapeToDismiss`: every cell commits on blur, so Escape saves a half-typed value the way
/// the close button does.
pub(crate) fn use_escape(on_dismiss: EventHandler<()>) {
    let listener = use_hook(|| {
        let key = Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(move |event: web_sys::KeyboardEvent| {
            if event.key() == ESCAPE && !event.default_prevented() {
                on_dismiss.call(());
            }
        });
        if let Some(document) = web_sys::window().and_then(|window| window.document()) {
            let _ = document.add_event_listener_with_callback("keydown", key.as_ref().unchecked_ref());
        }
        std::rc::Rc::new(key)
    });
    use_drop(move || {
        if let Some(document) = web_sys::window().and_then(|window| window.document()) {
            let _ = document.remove_event_listener_with_callback("keydown", listener.as_ref().as_ref().unchecked_ref());
        }
    });
}

#[component]
pub fn VariablesPane(environment: Option<String>, on_dismiss: EventHandler<()>) -> Element {
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let environments = workspace.environments.read().clone();
    // A row's environment renamed or deleted while its table is up: the table goes back to the
    // one the window sends with rather than asking the engine for a name it no longer has.
    let environment = environment
        .filter(|named| environments.iter().any(|candidate| &candidate.name == named))
        .or_else(|| session_environment(session));
    let source = environments
        .iter()
        .find(|candidate| Some(&candidate.name) == environment.as_ref())
        .cloned();
    let at = workspace.tabs.read().active.clone();
    // A catalog push is how a script's writeback reaches this table.
    let revision = std::rc::Rc::as_ptr(&workspace.tree.read()) as usize;
    let writes = (session.variable_writes)();
    let mut view = use_signal(|| None::<VariableView>);
    let mut failure = use_signal(|| None::<(String, Vec<String>)>);
    let mut nonce = use_signal(|| 0_u32);
    let mut asked = use_signal(|| 0_u32);
    let mut menu = use_signal(|| None::<Anchor>);
    use_escape(on_dismiss);

    let question = (environment.clone(), at.clone(), revision, writes, nonce());
    use_effect(use_reactive!(|question| {
        let (environment, at, _, _, _) = question;
        asked += 1;
        let mine = *asked.peek();
        spawn(async move {
            let answer = crate::bridge::engine::<VariableView>(EngineCall::Variables { environment, at }).await;
            // The environment or the active tab can change while a read is in flight, and the
            // older answer must not be the one that lands.
            if *asked.peek() != mine {
                return;
            }
            match answer {
                Ok(answer) => {
                    view.set(Some(answer));
                    failure.set(None);
                }
                Err(error) => failure.set(Some((error.message, error.details))),
            }
        });
    }));

    let commit = {
        let environment = environment.clone();
        let at = at.clone();
        move |(layer, key, value): (VariableLayer, String, String)| {
            let scope = match layer.scope.as_str() {
                "collection" => protocol::VariableScope::Collection,
                "globals" => protocol::VariableScope::Globals,
                _ => protocol::VariableScope::Environment,
            };
            let write = VariableWrite {
                scope,
                environment: match scope {
                    protocol::VariableScope::Environment => Some(layer.label.clone()),
                    protocol::VariableScope::Collection | protocol::VariableScope::Globals => environment.clone(),
                },
                at: at.clone(),
                key,
                value,
            };
            spawn(async move {
                match crate::bridge::engine::<VariableView>(EngineCall::WriteVariable { write }).await {
                    Ok(answer) => {
                        view.set(Some(answer));
                        failure.set(None);
                        let mut writes = session.variable_writes;
                        writes += 1;
                    }
                    Err(error) => failure.set(Some((error.message, error.details))),
                }
            });
        }
    };

    let entries = source
        .as_ref()
        .map(|source| {
            vec![
                Entry::item(
                    format!("Duplicate “{}”…", source.name),
                    glyph(icons::DUPLICATE, ICON_SIZE, ""),
                    Copy::Same,
                ),
                Entry::item(
                    format!("Duplicate as {}…", if source.personal { "shared" } else { "personal" }),
                    glyph(icons::DUPLICATE, ICON_SIZE, ""),
                    Copy::Other,
                ),
            ]
        })
        .unwrap_or_default();
    let label = view
        .read()
        .as_ref()
        .and_then(|view| view.environment.clone())
        .unwrap_or_else(|| NO_ENVIRONMENT_LABEL.to_owned());
    // Shown from its sidebar row, the table need not be the environment requests are sent with.
    let unused = source
        .as_ref()
        .filter(|_| environment != session_environment(session))
        .map(|source| source.name.clone());

    rsx! {
        div { id: "variables-pane", class: "flex min-h-0 flex-1 flex-col",
            div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-gutter",
                span { class: "text-xs font-medium text-ink", "Variables" }
                span { id: "variables-environment", class: "truncate text-2xs text-ink-faint", "{label}" }
                if let Some(name) = unused {
                    button {
                        r#type: "button",
                        id: "variables-use",
                        class: USE_CLASS,
                        title: "Send requests with {name}",
                        onclick: move |_| session.choose_environment(Some(name.clone())),
                        "Use"
                    }
                }
                div { class: "flex-1" }
                if source.is_some() {
                    // Measured off the button itself: a wrapper with `display: contents` has no box,
                    // and its rect is the window's corner.
                    IconButton {
                        id: "variables-duplicate",
                        label: "Duplicate environment",
                        onclick: move |_| menu.set(Anchor::below_element("#variables-duplicate", Align::End)),
                        {glyph(icons::DUPLICATE, ICON_SIZE, "")}
                    }
                }
                IconButton { id: "variables-reload", label: "Reload", onclick: move |_| nonce += 1, {glyph(icons::REFRESH, ICON_SIZE, "")} }
                IconButton { id: "variables-close", label: "Close variables", onclick: move |_| on_dismiss.call(()), {glyph(icons::CLOSE, ICON_SIZE, "")} }
            }
            if let (Some(anchor), Some(source)) = (menu(), source.clone()) {
                ContextMenu {
                    anchor,
                    entries,
                    on_pick: move |copy: Copy| {
                        let personal = match copy {
                            Copy::Same => source.personal,
                            Copy::Other => !source.personal,
                        };
                        let target_id = source.id.clone();
                        session.ask_checked_name(
                            duplicate_title(&source, personal),
                            "Duplicate",
                            format!("{}{COPY_SUFFIX}", source.name),
                            std::rc::Rc::new(move |name: String| {
                                let op = MutateOp::DuplicateEnvironment { target_id: target_id.clone(), name, personal };
                                Box::pin(session.make_environment(workspace, op))
                            }),
                        );
                    },
                    on_dismiss: move |_| {
                        menu.set(None);
                        dom::focus("#variables-duplicate");
                    },
                }
            }
            BannerPresence {
                shown: failure(),
                render: move |(message, details): (String, Vec<String>)| rsx! { Banner { tone: BannerTone::Danger, message, details } },
            }
            match view() {
                None => rsx! { p { class: HINT_CLASS, "{LOADING_HINT}" } },
                Some(view) => rsx! { Table { view, on_commit: commit } },
            }
        }
    }
}

#[component]
fn Table(view: VariableView, on_commit: EventHandler<(VariableLayer, String, String)>) -> Element {
    let appearance = use_context::<AppearanceStore>();
    let row = appearance.preferences.read().density.tokens().row;
    let mut scroll_top = use_signal(|| 0.0_f64);
    let mut viewport = use_signal(|| FALLBACK_VIEWPORT_PX);
    let mut clicked = use_signal(|| None::<ClickedToken>);
    let template = template(&view.layers);
    let heights = vec![row; view.bindings.len()];
    let window = row_window(&heights, scroll_top(), viewport(), OVERSCAN);
    let writable = writable_layer(&view.layers).cloned();
    let columns = view.layers.len();
    let layers = view.layers.clone();

    rsx! {
        div { class: "flex min-h-0 flex-1 flex-col",
            div { class: "grid h-row shrink-0 items-center border-b border-line", style: "grid-template-columns: {template}",
                span { class: HEADER_CELL_CLASS, "Key" }
                for layer in view.layers.iter() {
                    span { key: "{layer.scope}", class: HEADER_CELL_CLASS, title: "{layer.file}",
                        "{layer.label}"
                        if !layer.writable {
                            span { class: "ml-1 text-ink-faint normal-case", "read-only" }
                        }
                    }
                }
            }
            div {
                id: "variables-table",
                class: "min-h-0 flex-1 overflow-auto",
                onscroll: move |event| scroll_top.set(event.data().scroll_top()),
                onresize: move |event| {
                    if let Ok(size) = event.data().get_content_box_size() {
                        viewport.set(size.height);
                    }
                },
                if view.bindings.is_empty() {
                    p { class: HINT_CLASS, "{NO_VARIABLES_HINT}" }
                } else {
                    div { class: "relative w-full", style: "height: {window.total}px",
                        for index in window.first..window.last {
                            Row {
                                key: "{view.bindings[index].key}",
                                binding: view.bindings[index].clone(),
                                layers: layers.clone(),
                                template: template.clone(),
                                top: window.tops[index],
                                on_token: move |token| clicked.set(Some(token)),
                                on_commit,
                            }
                        }
                    }
                }
            }
            match writable {
                None => rsx! {
                    p { class: "shrink-0 border-t border-line px-gutter py-1.5 text-2xs text-ink-faint", "{READ_ONLY_HINT}" }
                },
                Some(layer) => rsx! {
                    AddRow { layer, template: template.clone(), columns, on_commit }
                },
            }
            for token in clicked().into_iter() {
                TokenBox { key: "{token.name}", clicked: token, on_dismiss: move |_| clicked.set(None) }
            }
        }
    }
}

/// One key across every layer. The winner is plain ink; a value that is there but loses is struck
/// through; absent is an em-dash rather than a blank.
#[component]
fn Row(
    binding: VariableBinding,
    layers: Vec<VariableLayer>,
    template: String,
    top: f64,
    on_token: EventHandler<ClickedToken>,
    on_commit: EventHandler<(VariableLayer, String, String)>,
) -> Element {
    rsx! {
        div {
            class: "absolute inset-x-0 grid h-row items-center border-b border-line hover:bg-hover",
            style: "top: {top}px; grid-template-columns: {template}",
            role: "row",
            "data-variable": "{binding.key}",
            span { class: "truncate px-2 font-mono text-xs text-ink", title: "{binding.key}", "{binding.key}" }
            for layer in layers.into_iter() {
                Cell { key: "{layer.scope}", layer, binding: binding.clone(), on_token, on_commit }
            }
        }
    }
}

#[component]
fn Cell(
    layer: VariableLayer,
    binding: VariableBinding,
    on_token: EventHandler<ClickedToken>,
    on_commit: EventHandler<(VariableLayer, String, String)>,
) -> Element {
    let value = value_text(&layer, &binding.key);
    let tone = tone_for(&layer.scope, &binding, value.is_some());
    if !layer.writable {
        let shown = value.clone().unwrap_or_else(|| ABSENT.to_owned());
        let title = value.unwrap_or_default();
        return rsx! {
            span { class: "truncate px-2 font-mono text-xs {tone.class()}", title: "{title}", "{shown}" }
        };
    }
    let label = format!("{} in {}", binding.key, layer.label);
    let key = binding.key.clone();
    // Committed on blur or Enter, never on a debounce: every commit writes a YAML file.
    rsx! {
        CellField {
            value: value.clone().unwrap_or_default(),
            label,
            placeholder: ABSENT.to_owned(),
            tone,
            on_token,
            on_commit: move |next: String| {
                if Some(&next) != value.as_ref() {
                    on_commit.call((layer.clone(), key.clone(), next));
                }
            },
        }
    }
}

/// A dedicated add row, matching the request grid: a blank last row that is sometimes real is the
/// thing people accidentally save.
#[component]
fn AddRow(
    layer: VariableLayer,
    template: String,
    columns: usize,
    on_commit: EventHandler<(VariableLayer, String, String)>,
) -> Element {
    let mut key = use_signal(String::new);
    let label = format!("New key in {}", layer.label);
    let mut submit = move || {
        let trimmed = key.peek().trim().to_owned();
        if trimmed.is_empty() {
            return;
        }
        key.set(String::new());
        on_commit.call((layer.clone(), trimmed, String::new()));
    };
    let mut on_enter = submit.clone();
    rsx! {
        div { class: "grid shrink-0 items-center border-t border-line", style: "grid-template-columns: {template}",
            div { class: "flex h-row items-center gap-1 px-2 text-glyph",
                {glyph(icons::ADD, ICON_SIZE, "")}
                input {
                    id: "variables-add-key",
                    value: "{key}",
                    spellcheck: false,
                    placeholder: "{label}",
                    aria_label: "{label}",
                    class: ADD_KEY_CLASS,
                    oninput: move |event| key.set(event.value()),
                    onblur: move |_| submit(),
                    onkeydown: move |event| {
                        if event.key() == Key::Enter {
                            on_enter();
                        }
                    },
                }
            }
            for index in 0..columns {
                span { key: "{index}" }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(scope: &str, writable: bool) -> VariableLayer {
        VariableLayer {
            scope: scope.to_owned(),
            label: scope.to_uppercase(),
            file: String::new(),
            writable,
            values: serde_json::Map::new(),
        }
    }

    #[test]
    fn given_layers_when_choosing_where_a_key_goes_then_the_environment_wins() {
        let layers = [
            layer("globals", false),
            layer("collection", true),
            layer("environment", true),
        ];
        assert_eq!(
            writable_layer(&layers).map(|layer| layer.scope.as_str()),
            Some("environment")
        );
        assert_eq!(
            writable_layer(&layers[..2]).map(|layer| layer.scope.as_str()),
            Some("collection")
        );
        assert!(writable_layer(&layers[..1]).is_none());
        assert_eq!(
            template(&layers[..2]),
            "minmax(10rem, 1fr) minmax(12rem, 2fr) minmax(12rem, 2fr)"
        );
    }

    #[test]
    fn given_a_binding_when_toning_then_winner_loser_and_absent_differ() {
        let binding = VariableBinding {
            key: "k".to_owned(),
            value: "v".to_owned(),
            scope: "environment".to_owned(),
            shadowed: Vec::new(),
        };
        assert_eq!(tone_for("environment", &binding, true), Tone::Normal);
        assert_eq!(tone_for("globals", &binding, true), Tone::Struck);
        assert_eq!(tone_for("globals", &binding, false), Tone::Muted);
    }

    #[test]
    fn given_a_source_when_titling_a_copy_then_the_home_is_named_only_when_it_changes() {
        let source = SnapshotEnvironment {
            id: "e".to_owned(),
            name: "LOCAL".to_owned(),
            file: String::new(),
            keys: Vec::new(),
            personal: false,
        };
        assert_eq!(duplicate_title(&source, false), "Duplicate “LOCAL”");
        assert_eq!(duplicate_title(&source, true), "Duplicate “LOCAL” as personal");
    }
}
