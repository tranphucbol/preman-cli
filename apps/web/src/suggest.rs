//! The page's one cache of what the completion lists offer (record 121).
//!
//! Asked for on an editor's first focus and never on mount: a window with ten panes open must not
//! read the variables ten times for lists nobody opened. The answer is kept per environment, active
//! request, catalog revision and variable write, the question `variables_pane.rs` asks, so a
//! script's writeback or a switched environment is a new question and anything else is not.
//!
//! Also the list a native input opens, [`InputSuggest`]: the editors' list is the island's own.

use std::rc::Rc;

use dioxus::prelude::*;
use protocol::{EngineCall, VariableView};
use wasm_bindgen::JsCast;

use crate::dom;
use crate::model::suggest::{
    Ask, Offer, Query, Suggestion, VariableNames, accept, query_for, suggestions, variable_names,
};
use crate::popover::{self, Align, Anchor, MENU_PADDING_PX, PROBE_CLASS, Rect};
use crate::session::SessionStore;
use crate::token_box::session_environment;
use crate::workspace::WorkspaceStore;

/// Environment, active request, catalog revision, variable writes.
type NamesKey = (Option<String>, Option<String>, usize, u32);

#[derive(Clone, Copy)]
pub struct SuggestStore {
    names: Signal<Option<VariableNames>>,
    /// The question the held or pending answer is for.
    asked: Signal<Option<NamesKey>>,
    /// The generators never change while the app runs, so they are read once.
    dynamic: Signal<Option<Rc<[String]>>>,
}

impl SuggestStore {
    pub fn new() -> Self {
        Self {
            names: Signal::new(None),
            asked: Signal::new(None),
            dynamic: Signal::new(None),
        }
    }
}

fn names_key(session: SessionStore, workspace: WorkspaceStore) -> NamesKey {
    (
        session_environment(session),
        workspace.tabs.peek().active.clone(),
        Rc::as_ptr(&workspace.tree.peek()) as usize,
        *session.variable_writes.peek(),
    )
}

/// What an editor reads and asks with: take it in render, call [`Suggest::want`] from a handler.
#[derive(Clone, Copy)]
pub struct Suggest {
    store: SuggestStore,
    session: SessionStore,
    workspace: WorkspaceStore,
}

pub fn use_suggest() -> Suggest {
    Suggest {
        store: use_context::<SuggestStore>(),
        session: use_context::<SessionStore>(),
        workspace: use_context::<WorkspaceStore>(),
    }
}

impl Suggest {
    /// The names last read; `None` before the first answer.
    pub fn names(self) -> Option<VariableNames> {
        (self.store.names)()
    }

    /// Read the names unless the held answer is already for this question.
    pub fn want(self) {
        want(self.store, self.session, self.workspace);
    }
}

/// A failed read offers no names and is not reported: a list is a convenience, and the Variables
/// pane is where a broken environment file says so. The names held from an earlier question are
/// dropped rather than offered for this one, and the question is forgotten, so the next focus asks
/// again.
fn want(mut store: SuggestStore, session: SessionStore, workspace: WorkspaceStore) {
    let key = names_key(session, workspace);
    if store.asked.peek().as_ref() == Some(&key) {
        return;
    }
    store.asked.set(Some(key.clone()));
    spawn(async move {
        let cached = store.dynamic.peek().clone();
        let dynamic = match cached {
            Some(dynamic) => dynamic,
            None => match crate::bridge::engine::<Vec<String>>(EngineCall::DynamicVariables).await {
                Ok(read) => {
                    let dynamic: Rc<[String]> = Rc::from(read);
                    store.dynamic.set(Some(dynamic.clone()));
                    dynamic
                }
                // Not kept, so the next question reads them again; until then `{{$` offers nothing
                // while the persisted names still work.
                Err(_) => Rc::from(Vec::new()),
            },
        };
        let (environment, at, _, _) = key.clone();
        let answer = crate::bridge::engine::<VariableView>(EngineCall::Variables { environment, at }).await;
        // A newer question may have been asked while this one was in flight.
        if store.asked.peek().as_ref() != Some(&key) {
            return;
        }
        match answer {
            Ok(view) => store.names.set(Some(variable_names(&view, dynamic))),
            Err(_) => {
                store.names.set(Some(VariableNames {
                    entries: Rc::from([]),
                    dynamic,
                }));
                store.asked.set(None);
            }
        }
    });
}

/// The rows a native input's list may grow to before it scrolls, as the island's list.
const LIST_ROWS: u32 = 10;
/// The list's `p-1` above and below its rows.
const LIST_PADDING_PX: u32 = 8;
const LIST_CLASS: &str = "surface-enter fixed z-menu w-max min-w-44 overflow-y-auto rounded-popover border border-line-strong bg-panel p-1 shadow-popover outline-none";
const ROW_CLASS: &str = "flex h-control cursor-default select-none items-center gap-3 rounded-sm px-2 text-xs text-ink outline-none data-highlighted:bg-hover";
const LABEL_CLASS: &str = "font-mono";
const DETAIL_CLASS: &str = "ml-auto text-2xs text-ink-faint";
/// Ctrl and this key open the list, as Ctrl+Space opens the island's.
const OPEN_KEY: &str = " ";
const MAX_HEIGHT: &str = "max-height";
const COMBOBOX_ROLE: &str = "combobox";
const AUTOCOMPLETE_LIST: &str = "list";
const ARIA_TRUE: &str = "true";
const ARIA_FALSE: &str = "false";

thread_local! {
    static LISTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// The list a native input opens after `{{` (record 121): the island's list for a field the
/// island does not own. The input keeps the focus and the keys; the list only shows the rows and
/// takes a click. A header's cells also list names and values (see [`Offer`]).
#[derive(Clone, Copy)]
pub struct InputSuggest {
    suggest: Suggest,
    /// Not a signal: what a cell offers follows its props, so the render that brings new props
    /// stores it before [`Self::rows`] reads it in that same render, and writing a signal there
    /// would render again. A list open when the offer changes keeps its query until the next key
    /// or the blur that closes it; its rows already follow the new offer.
    offer: CopyValue<Offer>,
    query: Signal<Option<Query>>,
    highlighted: Signal<usize>,
    id: u32,
    on_accept: Callback<String>,
}

/// `on_accept` gets the input's text after an accept, which is already in the input: the field
/// runs it down the path a typed character takes (the pills, the debounce, the commit on blur).
pub fn use_input_suggest(offer: Offer, on_accept: Callback<String>) -> InputSuggest {
    let mut held = use_hook(|| CopyValue::new(offer.clone()));
    if *held.peek() != offer {
        held.set(offer);
    }
    InputSuggest {
        on_accept,
        offer: held,
        suggest: use_suggest(),
        query: use_signal(|| None),
        highlighted: use_signal(|| 0),
        id: use_hook(|| {
            LISTS.with(|lists| {
                lists.set(lists.get() + 1);
                lists.get()
            })
        }),
    }
}

/// The highlighted row, kept inside the rows there are.
fn highlighted_in(at: usize, count: usize) -> usize {
    at.min(count.saturating_sub(1))
}

/// What an input that lists says to a screen reader: the WAI-ARIA combobox pattern.
#[derive(Default)]
pub struct ListAria {
    pub role: Option<&'static str>,
    pub autocomplete: Option<&'static str>,
    pub expanded: Option<&'static str>,
    pub controls: Option<String>,
    pub active: Option<String>,
}

fn caret(input: &web_sys::HtmlInputElement) -> Option<usize> {
    input.selection_start().ok().flatten().map(|at| at as usize)
}

impl InputSuggest {
    pub fn list_id(self) -> String {
        format!("suggest-list-{}", self.id)
    }

    fn option_id(self, index: usize) -> String {
        format!("suggest-list-{}-{index}", self.id)
    }

    /// The rows for the open query: empty while shut or before the names arrive. Read once per
    /// render and handed to [`Self::aria`] and [`Self::render`], so a keystroke ranks once.
    pub fn rows(self) -> Vec<Suggestion> {
        let query = self.query.read();
        let Some(query) = query.as_ref() else {
            return Vec::new();
        };
        let names = if query.whole { None } else { self.suggest.names() };
        suggestions(&self.offer.peek(), names.as_ref(), query)
    }

    /// The combobox attributes of an input that lists, `None` throughout on one that does not.
    pub fn aria(self, listing: bool, rows: &[Suggestion]) -> ListAria {
        if !listing {
            return ListAria::default();
        }
        let open = !rows.is_empty();
        ListAria {
            role: Some(COMBOBOX_ROLE),
            autocomplete: Some(AUTOCOMPLETE_LIST),
            expanded: Some(if open { ARIA_TRUE } else { ARIA_FALSE }),
            controls: open.then(|| self.list_id()),
            active: open.then(|| self.option_id(highlighted_in(*self.highlighted.read(), rows.len()))),
        }
    }

    /// Re-reads the query at the caret; `true` when there is one. Each change of what was typed
    /// puts the highlight back on the first row: the rows it pointed into are gone.
    fn ask(mut self, input: &web_sys::HtmlInputElement, ask: Ask) -> bool {
        let offer = self.offer.peek().clone();
        let query = caret(input).and_then(|caret| query_for(&offer, &input.value(), caret, ask));
        let open = query.is_some();
        if query.as_ref().is_some_and(|query| !query.whole) {
            self.suggest.want();
        }
        if *self.query.peek() != query {
            if *self.highlighted.peek() != 0 {
                self.highlighted.set(0);
            }
            self.query.set(query);
        }
        open
    }

    /// After every keystroke that changed the text.
    pub fn on_input(self, input: &web_sys::HtmlInputElement) {
        self.ask(input, Ask::Typed);
    }

    /// A value cell with a short list shows it on focus, before a key is pressed; the model
    /// decides which cells do ([`query_for`]).
    pub fn on_focus(self, input: &web_sys::HtmlInputElement) {
        self.ask(input, Ask::Focus);
    }

    /// After a key that may have moved the caret out of the token. A whole-text list does not
    /// hang on the caret, and asking again would shut the one a focus opened.
    pub fn on_keyup(self, input: &web_sys::HtmlInputElement) {
        let again = self
            .query
            .peek()
            .as_ref()
            .filter(|query| !query.whole)
            .map(|query| if query.explicit { Ask::Explicit } else { Ask::Typed });
        if let Some(ask) = again {
            self.ask(input, ask);
        }
    }

    pub fn close(mut self) {
        if self.query.peek().is_some() {
            self.query.set(None);
        }
    }

    /// The keys the list takes while it shows rows, and Ctrl+Space, which opens it. `true` when
    /// the key was the list's, so the field's own Enter (commit by blurring) does not also run.
    pub fn on_keydown(mut self, event: &KeyboardEvent, input: &web_sys::HtmlInputElement) -> bool {
        if event.key() == Key::Character(OPEN_KEY.to_owned()) && event.modifiers().ctrl() {
            if !self.ask(input, Ask::Explicit) {
                return false;
            }
            event.prevent_default();
            return true;
        }
        let count = self.rows().len();
        if count == 0 {
            return false;
        }
        let at = highlighted_in(*self.highlighted.peek(), count);
        match event.key() {
            Key::ArrowDown => self.highlighted.set((at + 1) % count),
            Key::ArrowUp => self.highlighted.set((at + count - 1) % count),
            Key::Enter => self.accept(input, at),
            Key::Escape => {
                event.stop_propagation();
                self.close();
            }
            _ => return false,
        }
        event.prevent_default();
        true
    }

    /// Writes the row into the input and hands the text to the field, rather than raising an
    /// `input` event: the field's draft then does not hang on how the renderer treats an event the
    /// page raised itself, which in a controlled cell left the draft on what was typed.
    fn accept(self, input: &web_sys::HtmlInputElement, index: usize) {
        let rows = self.rows();
        let query = self.query.peek().clone();
        let (Some(row), Some(query)) = (rows.get(index), query) else {
            return;
        };
        let (text, caret) = accept(&input.value(), &query, &row.label);
        input.set_value(&text);
        let caret = u32::try_from(caret).unwrap_or(u32::MAX);
        let _ = input.set_selection_range(caret, caret);
        self.close();
        self.on_accept.call(text);
    }

    /// The list under `input`, or nothing while it has no rows.
    pub fn render(self, rows: Vec<Suggestion>, input: Option<web_sys::HtmlInputElement>) -> Element {
        let Some(input) = input.filter(|_| !rows.is_empty()) else {
            return VNode::empty();
        };
        let mut highlighted = self.highlighted;
        let at = highlighted_in(highlighted(), rows.len());
        let anchor = input.clone();
        rsx! {
            SuggestList {
                id: self.list_id(),
                option_ids: (0..rows.len()).map(|index| self.option_id(index)).collect::<Vec<_>>(),
                rows,
                highlighted: at,
                input: anchor,
                on_hover: move |index| highlighted.set(index),
                on_pick: move |index| self.accept(&input, index),
            }
        }
    }
}

#[component]
fn SuggestList(
    id: String,
    option_ids: Vec<String>,
    rows: Vec<Suggestion>,
    highlighted: usize,
    input: web_sys::HtmlInputElement,
    on_hover: EventHandler<usize>,
    on_pick: EventHandler<usize>,
) -> Element {
    let following = use_hook(popover::Following::default);
    let mut surface = use_signal(|| None::<web_sys::Element>);
    // The highlight stays inside the list's own scroll, so the arrows are navigation.
    let highlighted_id = option_ids.get(highlighted).cloned().unwrap_or_default();
    use_effect(use_reactive((&highlighted_id,), move |(highlighted_id,)| {
        let row = surface
            .peek()
            .as_ref()
            .and_then(|list| list.query_selector(&format!("[id='{highlighted_id}']")).ok().flatten());
        if let Some(row) = row {
            let options = web_sys::ScrollIntoViewOptions::new();
            options.set_block(web_sys::ScrollLogicalPosition::Nearest);
            row.scroll_into_view_with_scroll_into_view_options(&options);
        }
    }));
    rsx! {
        div { class: PROBE_CLASS, "aria-hidden": "true" }
        div {
            id,
            class: LIST_CLASS,
            role: "listbox",
            onmounted: move |event| {
                let Some(element) = dom::element_of(&event.data()) else {
                    return;
                };
                surface.set(Some(element.clone()));
                let anchor = Anchor::below(Rect::of(&input), Align::Start);
                following.set(popover::follow_trigger(&element, &input, anchor, MENU_PADDING_PX, |list, placement| {
                    if let Some(list) = list.dyn_ref::<web_sys::HtmlElement>() {
                        let _ = list.style().set_property(
                            MAX_HEIGHT,
                            &format!(
                                "min(calc(var(--spacing-control) * {LIST_ROWS} + {LIST_PADDING_PX}px), {}px)",
                                placement.available_height
                            ),
                        );
                    }
                }));
            },
            for (index , row) in rows.into_iter().enumerate() {
                div {
                    key: "{row.label}",
                    id: "{option_ids[index]}",
                    class: ROW_CLASS,
                    role: "option",
                    "aria-selected": index == highlighted,
                    "data-highlighted": (index == highlighted).then_some(""),
                    // The input keeps the focus: a blur would commit the field before the insert.
                    onmousedown: move |event| event.prevent_default(),
                    onpointermove: move |_| {
                        if index != highlighted {
                            on_hover.call(index);
                        }
                    },
                    onclick: move |_| on_pick.call(index),
                    span { class: LABEL_CLASS, "{row.label}" }
                    span { class: DETAIL_CLASS, "{row.detail}" }
                }
            }
        }
    }
}
