//! Workspace search, in the sidebar rather than over the editor: `stores/search.ts` and
//! `panes/SearchPane.tsx`. The tree and this pane swap; nothing is stacked. Search runs on Enter,
//! not per keystroke: the engine parses every request file to answer.

use appearance::density::search_row_height;
use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use protocol::{EngineCall, GrepMatch, GrepResult, MatchPlace};

use crate::bridge;
use crate::dom;
use crate::model::search::{describe_field_path, section_for, summary};
use crate::session::open_node;
use crate::shell::AppearanceStore;
use crate::workspace::WorkspaceStore;

const SEARCH_FIELD: &str = "h-control-lg w-full min-w-0 rounded-sm border border-line-strong bg-control px-2 text-xs text-ink placeholder:text-ink-faint outline-none focus:border-accent";
const RESULT_ROW: &str =
    "flex w-full shrink-0 flex-col justify-center gap-0.5 px-2 text-left hover:bg-hover focus-visible:bg-hover";

/// `useSearchStore`: whether the sidebar shows results, the committed query and its answer.
#[derive(Clone, Copy)]
pub struct SearchStore {
    pub showing: Signal<bool>,
    pub query: Signal<String>,
    pub search_text: Signal<String>,
    pub running: Signal<bool>,
    pub result: Signal<GrepResult>,
    pub error: Signal<Option<String>>,
    /// Once a search has answered, so an empty list can be told from an empty box.
    pub answered: Signal<bool>,
    /// Bumped by Cmd+Shift+F: the box focuses and selects its text.
    pub focus: Signal<u32>,
    /// Which answer is the latest, so a slow one never overwrites the next.
    serial: Signal<u32>,
}

impl SearchStore {
    pub fn new() -> Self {
        Self {
            showing: Signal::new(false),
            query: Signal::new(String::new()),
            search_text: Signal::new(String::new()),
            running: Signal::new(false),
            result: Signal::new(GrepResult::default()),
            error: Signal::new(None),
            answered: Signal::new(false),
            focus: Signal::new(0),
            serial: Signal::new(0),
        }
    }

    pub fn toggle(mut self) {
        self.showing.toggle();
    }

    pub fn dismiss(mut self) {
        self.showing.set(false);
    }

    /// Another workspace: node ids are workspace-relative, so the old results point nowhere.
    pub fn clear(mut self) {
        self.showing.set(false);
        self.query.set(String::new());
        self.search_text.set(String::new());
        self.running.set(false);
        self.result.set(GrepResult::default());
        self.error.set(None);
        self.answered.set(false);
    }

    /// `goToWorkspaceSearch`: show the pane and move to its box, without searching again.
    pub fn go_to(mut self) {
        self.showing.set(true);
        self.focus += 1;
    }

    /// `runWorkspaceSearch`: Enter in either box commits a search.
    pub fn run(mut self, query: String) {
        self.query.set(query.clone());
        self.search_text.set(query.clone());
        self.showing.set(true);
        self.serial += 1;
        let serial = *self.serial.peek();
        if query.trim().is_empty() {
            self.settle(Ok(GrepResult::default()));
            return;
        }
        self.running.set(true);
        self.error.set(None);
        spawn_forever(async move {
            let answer = bridge::engine::<GrepResult>(EngineCall::Grep { query, limit: None }).await;
            if *self.serial.peek() == serial {
                self.settle(answer.map_err(|error| error.message));
            }
        });
    }

    fn settle(mut self, answer: Result<GrepResult, String>) {
        self.running.set(false);
        self.answered.set(true);
        match answer {
            Ok(result) => {
                self.result.set(result);
                self.error.set(None);
            }
            Err(message) => {
                self.result.set(GrepResult::default());
                self.error.set(Some(message));
            }
        }
    }
}

/// `openMatch`: the file the hit is in, on the section it is in.
fn open_match(workspace: WorkspaceStore, hit: &GrepMatch) {
    if workspace.tree.peek().get(&hit.node_id).is_none() {
        return;
    }
    open_node(workspace, &hit.node_id);
    if let Some(section) = section_for(&hit.field_path) {
        let mut tabs = workspace.tabs;
        tabs.write().set_sub_tab(&hit.node_id, section);
    }
}

#[component]
pub fn SearchPane() -> Element {
    let mut search = use_context::<SearchStore>();
    let mut input = use_signal(|| None::<web_sys::HtmlInputElement>);
    let mut seen = use_signal(|| *search.focus.peek());
    use_effect(move || {
        let requests = (search.focus)();
        if requests != *seen.peek() {
            seen.set(requests);
            if let Some(field) = input.peek().as_ref() {
                let _ = field.focus();
                field.select();
            }
        }
    });
    rsx! {
        div {
            id: "search-pane",
            class: "flex min-h-0 flex-1 flex-col",
            // Escape anywhere in the pane, not at the window: an Escape meant for the editor must
            // not take the results away.
            onkeydown: move |event| {
                if event.key() == Key::Escape {
                    event.prevent_default();
                    event.stop_propagation();
                    search.dismiss();
                }
            },
            div { class: "shrink-0 border-b border-line p-2",
                input {
                    id: "workspace-search",
                    class: SEARCH_FIELD,
                    r#type: "text",
                    spellcheck: "false",
                    autocomplete: "off",
                    autofocus: true,
                    placeholder: "Search requests, then Enter",
                    aria_label: "Search the workspace",
                    value: "{search.search_text}",
                    onmounted: move |event| {
                        let field: Option<web_sys::HtmlInputElement> =
                            dom::element_of(&event.data()).and_then(|element| wasm_bindgen::JsCast::dyn_into(element).ok());
                        if let Some(field) = &field {
                            let _ = field.focus();
                            field.select();
                        }
                        input.set(field);
                    },
                    oninput: move |event| search.search_text.set(event.value()),
                    onkeydown: move |event| {
                        if event.key() == Key::Enter {
                            // Bound first: a peek guard held across `run` would meet its own write.
                            let query = search.search_text.peek().clone();
                            search.run(query);
                        }
                    },
                }
            }
            Summary {}
            Results {}
        }
    }
}

#[component]
fn Summary() -> Element {
    let search = use_context::<SearchStore>();
    if (search.running)() {
        return rsx! { p { id: "search-summary", class: "shrink-0 px-2 py-1 text-2xs text-ink-faint", "Searching." } };
    }
    if let Some(error) = (search.error)() {
        return rsx! { p { id: "search-summary", class: "shrink-0 px-2 py-1 text-2xs text-danger", "{error}" } };
    }
    if !(search.answered)() {
        return rsx! {};
    }
    let result = search.result.read();
    let line = summary(result.matches.len(), result.truncated);
    let warnings = result.warnings.clone();
    rsx! {
        div { class: "shrink-0 px-2 py-1",
            p { id: "search-summary", class: "text-2xs text-ink-faint", "{line}" }
            for warning in warnings {
                p { key: "{warning}", class: "text-2xs text-warn", "{warning}" }
            }
        }
    }
}

/// Not virtualised, unlike Electron's: the engine stops at two hundred matches, which a plain
/// list paints in one frame.
#[component]
fn Results() -> Element {
    let search = use_context::<SearchStore>();
    let workspace = use_context::<WorkspaceStore>();
    let appearance = use_context::<AppearanceStore>();
    let height = search_row_height(&appearance.preferences.read().density.tokens());
    let matches = search.result.read().matches.clone();
    let tree = workspace.tree.read().clone();
    rsx! {
        div { id: "search-results", class: "flex min-h-0 flex-1 flex-col overflow-x-hidden overflow-y-auto overscroll-contain",
            for hit in matches {
                {
                    let path = describe_field_path(&hit.field_path);
                    // Read from the catalog so a rename while the results are up shows the new name.
                    let name = tree.get(&hit.node_id).map_or_else(|| hit.node_id.clone(), |node| node.name.clone());
                    let key = format!("{}:{}:{path}:{}", hit.node_id, hit.line, hit.offset);
                    let opened = hit.clone();
                    rsx! {
                        button {
                            key: "{key}",
                            class: RESULT_ROW,
                            style: "height: {height}px",
                            r#type: "button",
                            "data-node-id": "{hit.node_id}",
                            onclick: move |_| open_match(workspace, &opened),
                            span { class: "flex min-w-0 items-baseline gap-1.5",
                                span { class: "truncate text-xs text-ink", "{name}" }
                                span { class: "shrink-0 font-mono text-2xs text-ink-faint", "{path}" }
                                if hit.place == MatchPlace::Key {
                                    span { class: "shrink-0 text-2xs text-ink-faint", "key" }
                                }
                            }
                            span { class: "w-full truncate font-mono text-2xs text-ink-dim", "{hit.preview}" }
                        }
                    }
                }
            }
        }
    }
}
