//! `{{token}}` pills behind a plain input, and the box a clicked one opens. Port of
//! `TokenOverlay.tsx` and `TokenBox.tsx`.
//!
//! The pills: the only way to paint behind part of an `<input>`'s text is to make the input
//! transparent and put a copy of the text behind it, aligned character for character. The copy's
//! own text is transparent and only the pill rectangles show, so a truncated value never bleeds a
//! second copy past its ellipsis.
//!
//! The box never takes focus: the click that opened it still placed the caret, so typing simply
//! carries on. It never decides which layer wins either: the engine answers `variables` and
//! `write-variable` with the resolved view (ADR 025), and every value on screen came from it.

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use protocol::{EngineCall, VariableScope, VariableView, VariableWrite};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::Closure;

use crate::controls::{Field, Tier, Variant, button_class};
use crate::icons::{self, glyph};
use crate::model::tokens::{Slot, Target, TokenState, could_have_tokens, find_tokens, slots, token_at, token_state};
use crate::popover;
use crate::session::{Overlay, SessionStore};
use crate::workspace::WorkspaceStore;

/// `Menu.tsx`'s surface: there is one kind of floating panel in this app.
pub(crate) const CONTENT_CLASS: &str = "surface-enter fixed z-menu flex w-72 flex-col gap-2 rounded-popover border border-line-strong bg-panel p-2.5 shadow-popover";
pub(crate) const NOTE_CLASS: &str = "text-2xs leading-snug text-ink-faint";
const LABEL_CLASS: &str = "text-2xs text-ink-dim";
/// The gap between the token and the box, matching every other floating surface here.
const SIDE_OFFSET: f64 = 6.0;
const LOADING: &str = "Reading the environment…";
/// Said once for the whole app; the variables overlay says it too.
pub const READ_ONLY_HINT: &str = "preman does not write this layer. Edit the file and this pane follows.";
const DYNAMIC_NOTE: &str = "A dynamic variable. preman generates one at send time, so there is no value to store.";
const NOT_DEFINED: &str = "Not defined";
const ADD_PLACEHOLDER: &str = "Enter value";
const ADD_TO: &str = "Add to";
const VARIABLES_IN_REQUEST: &str = "Variables in request";
const NO_ENVIRONMENT_SELECTED: &str = "No environment selected.";
const NO_ENVIRONMENTS: &str = "No environments yet.";
const DEFINED_ALREADY: &str = "Variable defined already?";
const SWITCH_ENVIRONMENT: &str = "Switch environment";
const SELECT: &str = "Select";
const CREATE_ONE: &str = "Create one";
const GLOBALS_NAME: &str = "Globals";
/// `flow_panels.rs`'s link: an action inside a sentence reads as one.
const LINK_CLASS: &str = "text-accent underline-offset-2 hover:underline focus:outline-none focus-visible:underline";
const ROW_CLASS: &str = "flex h-control w-full min-w-0 items-center gap-2 rounded-sm px-1.5 text-left text-xs text-ink outline-none hover:bg-hover focus-visible:bg-hover";
/// A layer's initial, as Postman marks its Add to rows; the tone step is the one a chip takes.
const MARK_CLASS: &str =
    "inline-flex size-4 shrink-0 items-center justify-center rounded-sm bg-control text-2xs font-medium text-ink-dim";
const LIST_CLASS: &str = "-mx-1 flex flex-col gap-px";
/// The label that is also the layer picker: a line of text until hovered, as small as the label.
const PICKER_CLASS: &str = "-mx-1 inline-flex min-w-0 items-center gap-0.5 rounded-sm px-1 text-2xs text-ink-dim outline-none hover:bg-hover hover:text-ink focus-visible:bg-hover";
const LAYERS: &str = "Layers";
const NOT_SET: &str = "not set";
const MOVE_TO: &str = "Move to";
const REPLACE_IN: &str = "Replace in";
const MOVED: &str = "Moved";

const OVERLAY_CLASS: &str = "pointer-events-none absolute inset-0 flex select-none items-center overflow-hidden";
/// The editor's token colour, at the weight a background can carry.
const PILL_STYLE: &str = "background-color: color-mix(in oklab, var(--syntax-template) 22%, transparent)";
const PILL_CLASS: &str = "rounded-sm";

/// `{{name}}` in a sentence, painted the way a field paints it.
pub fn token_pill(name: &str) -> Element {
    rsx! {
        span { class: "{PILL_CLASS} px-0.5 font-mono text-ink", style: PILL_STYLE, "{{{{{name}}}}}" }
    }
}
/// What ties a painted pill back to the offset it was painted for; `TokenOverlay` writes it.
const PILL_OFFSET_ATTR: &str = "data-token-from";
const ESCAPE: &str = "Escape";
/// The field commits on Enter or on leaving it, and has no button to say so: while what is typed
/// differs from the file, the line above it says how to keep it.
const UNSAVED_HINT: &str = "Enter to save";
const SAVING: &str = "Saving…";
const SAVED: &str = "Saved";
/// How long "Saved" stays, as long as Settings' own.
const SAVED_FOR_MS: u32 = 2000;
const STATUS_CLASS: &str = "flex shrink-0 items-center gap-1 text-2xs";
const STATUS_ICON_SIZE: u32 = 12;

/// Where the last write stands. `Saved` carries the write it was for, so the timer that clears it
/// never clears a later one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Status {
    #[default]
    Idle,
    Saving,
    Saved(u64),
    Moved(u64),
}

/// One write the box sends: a value into a layer and, for a move, the layer the key leaves.
#[derive(Clone, Debug, PartialEq)]
struct Commit {
    scope: VariableScope,
    label: String,
    value: String,
    from: Option<VariableScope>,
}

/// Where to hang a box, in viewport pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Anchor {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

impl Anchor {
    fn of(rect: &web_sys::DomRect) -> Self {
        Self {
            left: rect.left(),
            top: rect.top(),
            width: rect.width(),
            height: rect.height(),
        }
    }
}

/// The token a pane's box is open on. One at a time per pane: two open boxes is two carets.
#[derive(Clone, Debug, PartialEq)]
pub struct ClickedToken {
    pub name: String,
    pub at: Anchor,
}

/// The pills, and nothing else: `aria-hidden`, never hit, positioned over the input by the caller.
#[component]
pub fn TokenOverlay(value: String, class: String) -> Element {
    let spans = find_tokens(&value);
    if spans.is_empty() {
        return rsx! {};
    }
    let units: Vec<u16> = value.encode_utf16().collect();
    let slice = |from: usize, to: usize| String::from_utf16_lossy(&units[from..to]);
    let mut parts: Vec<(Option<usize>, String)> = Vec::new();
    let mut cut = 0;
    for span in &spans {
        if span.from > cut {
            parts.push((None, slice(cut, span.from)));
        }
        parts.push((Some(span.from), slice(span.from, span.to)));
        cut = span.to;
    }
    if cut < units.len() {
        parts.push((None, slice(cut, units.len())));
    }
    rsx! {
        span { "aria-hidden": "true", class: "{OVERLAY_CLASS} {class}",
            // `pre`, so the spaces typed keep their width; `shrink-0`, so the copy overflows and
            // scrolls with the input rather than being squeezed.
            span { class: "shrink-0 whitespace-pre text-transparent",
                for (at , (from , text)) in parts.into_iter().enumerate() {
                    if let Some(from) = from {
                        span {
                            key: "{at}",
                            class: PILL_CLASS,
                            style: PILL_STYLE,
                            "data-token-from": "{from}",
                            "{text}"
                        }
                    } else {
                        span { key: "{at}", "{text}" }
                    }
                }
            }
        }
    }
}

/// The backdrop scrolls with the input rather than being re-rendered by it. It is always the
/// input's previous sibling.
pub fn follow(input: &web_sys::HtmlInputElement) {
    if let Some(backdrop) = input.previous_element_sibling() {
        backdrop.set_scroll_left(input.scroll_left());
    }
}

/// The token a mouseup landed on: `selectionStart` already says which character the pointer hit.
/// Anchored horizontally to the painted pill and vertically to the field, clamped to the field so
/// a token scrolled out of sight points the way it went.
pub fn clicked_token(input: &web_sys::HtmlInputElement) -> Option<ClickedToken> {
    let caret = input.selection_start().ok()??;
    let token = token_at(&input.value(), usize::try_from(caret).ok()?)?;
    let field = input.get_bounding_client_rect();
    let pill = input
        .previous_element_sibling()
        .and_then(|backdrop| {
            backdrop
                .query_selector(&format!("[{PILL_OFFSET_ATTR}=\"{}\"]", token.from))
                .ok()
                .flatten()
        })
        .map(|pill| pill.get_bounding_client_rect());
    let at = match pill {
        Some(painted) => {
            let left = painted.left().clamp(field.left(), field.right());
            let right = painted.right().clamp(field.left(), field.right());
            Anchor {
                left,
                top: field.top(),
                width: right - left,
                height: field.height(),
            }
        }
        None => Anchor::of(&field),
    };
    Some(ClickedToken { name: token.name, at })
}

/// Whether a keystroke can change a pill: text with no brace in it cannot have one.
pub fn pills_changed(before: &str, after: &str) -> bool {
    could_have_tokens(before) || could_have_tokens(after)
}

/// Dismisses on a pointer press outside the box or on Escape, Radix's non-modal popover: the
/// press still lands where it was aimed.
pub(crate) fn use_dismiss(on_dismiss: EventHandler<()>) -> Signal<Option<web_sys::Element>> {
    let content = use_signal(|| None::<web_sys::Element>);
    let listeners = use_hook(|| {
        let press = Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
            let inside = event
                .target()
                .and_then(|target| target.dyn_into::<web_sys::Node>().ok())
                .zip(content.peek().clone())
                .is_some_and(|(target, content)| content.contains(Some(&target)));
            if !inside {
                on_dismiss.call(());
            }
        });
        let key = Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(move |event: web_sys::KeyboardEvent| {
            if event.key() == ESCAPE {
                on_dismiss.call(());
            }
        });
        if let Some(document) = web_sys::window().and_then(|window| window.document()) {
            let _ =
                document.add_event_listener_with_callback_and_bool("pointerdown", press.as_ref().unchecked_ref(), true);
            let _ = document.add_event_listener_with_callback("keydown", key.as_ref().unchecked_ref());
        }
        std::rc::Rc::new((press, key))
    });
    use_drop(move || {
        if let Some(document) = web_sys::window().and_then(|window| window.document()) {
            let _ = document.remove_event_listener_with_callback_and_bool(
                "pointerdown",
                listeners.0.as_ref().unchecked_ref(),
                true,
            );
            let _ = document.remove_event_listener_with_callback("keydown", listeners.1.as_ref().unchecked_ref());
        }
    });
    content
}

/// The environment the session would run with, as `variables` and `preview` want it: no choice and
/// "No environment" are the same question there.
pub fn session_environment(session: SessionStore) -> Option<String> {
    session.environment.read().clone().flatten()
}

#[component]
pub fn TokenBox(
    clicked: ClickedToken,
    on_dismiss: EventHandler<()>,
    /// For a caller drawing the token itself: the body editor drops the underline a write fixed.
    #[props(default)]
    on_write: Option<EventHandler<String>>,
) -> Element {
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let environment = session_environment(session);
    let active = workspace.tabs.read().active.clone();
    let mut view = use_signal(|| None::<VariableView>);
    let mut failure = use_signal(|| None::<String>);
    let mut content = use_dismiss(on_dismiss);

    let read = (environment.clone(), active.clone());
    use_effect(use_reactive!(|read| {
        let (environment, at) = read;
        spawn(async move {
            match crate::bridge::engine::<VariableView>(EngineCall::Variables { environment, at }).await {
                Ok(answer) => {
                    view.set(Some(answer));
                    failure.set(None);
                }
                Err(error) => failure.set(Some(error.message)),
            }
        });
    }));

    let mut status = use_signal(Status::default);
    let mut dirty = use_signal(|| false);
    let mut written = use_signal(|| 0_u64);
    // The layer the field writes when it is not the winner's; `None` follows whichever layer wins.
    let mut editing = use_signal(|| None::<VariableScope>);

    let name = clicked.name.clone();
    let commit = {
        let name = name.clone();
        EventHandler::new(move |commit: Commit| {
            let Commit {
                scope,
                label,
                value,
                from,
            } = commit;
            let write = VariableWrite {
                scope,
                environment: match scope {
                    VariableScope::Collection | VariableScope::Globals => environment.clone(),
                    VariableScope::Environment => Some(label),
                },
                at: active.clone(),
                key: name.clone(),
                value,
            };
            let key = write.key.clone();
            dirty.set(false);
            status.set(Status::Saving);
            written += 1;
            let mine = *written.peek();
            let (call, done) = match from {
                Some(from) => (EngineCall::MoveVariable { write, from }, Status::Moved(mine)),
                None => (EngineCall::WriteVariable { write }, Status::Saved(mine)),
            };
            // Leaving the field commits it, and so does the click outside that closes the box: the
            // write must outlive the box, and what it would have said lands in the window instead.
            spawn_forever(async move {
                match crate::bridge::engine::<VariableView>(call).await {
                    Ok(answer) => {
                        let mut writes = session.variable_writes;
                        writes += 1;
                        if let Ok(mut shown) = view.try_write() {
                            *shown = Some(answer);
                        } else {
                            return;
                        }
                        let _ = failure.try_write().map(|mut shown| *shown = None);
                        let _ = status.try_write().map(|mut shown| *shown = done);
                        // A moved value wins wherever it went, so the field follows it there.
                        if matches!(done, Status::Moved(_)) {
                            let _ = editing.try_write().map(|mut shown| *shown = None);
                        }
                        if let Some(on_write) = on_write {
                            on_write.call(key);
                        }
                        crate::dom::sleep(SAVED_FOR_MS).await;
                        if let Ok(mut shown) = status.try_write()
                            && *shown == done
                        {
                            *shown = Status::Idle;
                        }
                    }
                    Err(error) => match failure.try_write() {
                        Ok(mut shown) => {
                            *shown = Some(error.message);
                            let _ = status.try_write().map(|mut shown| *shown = Status::Idle);
                        }
                        Err(_) => session.fail(error),
                    },
                }
            });
        })
    };

    // `side="bottom" align="start"` with Radix's collision handling, placed again whenever the
    // box changes size: it opens on a loading line and grows when the answer lands.
    let at = clicked.at;
    let anchor = popover::Anchor {
        rect: popover::Rect {
            left: at.left,
            top: at.top,
            width: at.width,
            height: at.height,
        },
        side: popover::Side::Bottom,
        align: popover::Align::Start,
        offset: SIDE_OFFSET,
    };
    let state = view
        .read()
        .as_ref()
        .map(|view| (token_state(view, &name), slots(view, &name)));
    let following = use_hook(popover::Following::default);
    rsx! {
        div { class: popover::PROBE_CLASS, "aria-hidden": "true" }
        div {
            id: "token-box",
            class: CONTENT_CLASS,
            style: "left: {at.left}px; top: {at.top + at.height + SIDE_OFFSET}px",
            "data-token": "{name}",
            onmounted: move |event| {
                let element = crate::dom::element_of(&event.data());
                if let Some(element) = element.as_ref() {
                    following.set(popover::follow(element, anchor, popover::MENU_PADDING_PX, |_, _| {}));
                }
                content.set(element);
            },
            p { class: "font-mono text-xs text-ink", "{{{{{name}}}}}" }
            if let Some(message) = failure() {
                p { class: "text-2xs text-danger", "{message}" }
            }
            match state {
                None => rsx! { p { class: NOTE_CLASS, "{LOADING}" } },
                Some((state, slots)) => rsx! {
                    TokenBody {
                        name: name.clone(),
                        state,
                        slots,
                        editing: editing(),
                        status: status(),
                        dirty: dirty(),
                        on_edit: move |changed| dirty.set(changed),
                        on_pick: move |scope| {
                            dirty.set(false);
                            editing.set(scope);
                        },
                        on_commit: commit,
                        on_dismiss,
                    }
                },
            }
        }
    }
}

/// One arm per state, and every arm says which one it is: a box that offers no field says why.
#[component]
fn TokenBody(
    name: String,
    state: TokenState,
    slots: Vec<Slot>,
    editing: Option<VariableScope>,
    status: Status,
    dirty: bool,
    /// Whether what is typed now differs from the stored value.
    on_edit: EventHandler<bool>,
    on_pick: EventHandler<Option<VariableScope>>,
    on_commit: EventHandler<Commit>,
    on_dismiss: EventHandler<()>,
) -> Element {
    match state {
        TokenState::Dynamic => rsx! { p { class: NOTE_CLASS, "{DYNAMIC_NOTE}" } },
        TokenState::ReadOnly { value, file } => rsx! {
            p { class: "font-mono text-xs break-all text-ink-dim", "{value}" }
            p { class: NOTE_CLASS, "{READ_ONLY_HINT}" }
            p { class: "font-mono text-2xs break-all text-ink-faint", "{file}" }
        },
        TokenState::Writable {
            value,
            scope,
            label,
            shadows,
        } => rsx! {
            Edit {
                winner: Target { scope, label },
                value,
                shadows,
                slots,
                editing,
                status,
                dirty,
                on_edit,
                on_pick,
                on_commit,
            }
        },
        TokenState::Absent { targets } => rsx! {
            Define {
                name,
                targets,
                status,
                on_commit: move |(scope, label, value)| on_commit.call(Commit { scope, label, value, from: None }),
                on_dismiss,
            }
        },
    }
}

/// A defined name's field, under a label that is also the layer picker. The field writes the
/// winning layer unless a layer beneath it was picked; moving takes the winner's value to another
/// layer and out of its own, the one way to change which layer holds a name without the overlay.
#[component]
fn Edit(
    winner: Target,
    value: String,
    shadows: Vec<String>,
    slots: Vec<Slot>,
    editing: Option<VariableScope>,
    status: Status,
    dirty: bool,
    on_edit: EventHandler<bool>,
    on_pick: EventHandler<Option<VariableScope>>,
    on_commit: EventHandler<Commit>,
) -> Element {
    let mut open = use_signal(|| false);
    let picked = editing
        .filter(|scope| *scope != winner.scope)
        .and_then(|scope| slots.iter().find(|slot| slot.target.scope == scope).cloned());
    let (target, stored) = match &picked {
        Some(slot) => (slot.target.clone(), slot.value.clone().unwrap_or_default()),
        None => (winner.clone(), value.clone()),
    };
    let field_label = format!("Value in {}", layer_name(target.scope, &target.label));
    let winner_name = layer_name(winner.scope, &winner.label);
    let others: Vec<Slot> = slots
        .iter()
        .filter(|slot| slot.target.scope != winner.scope)
        .cloned()
        .collect();
    let typed_against = stored.clone();
    let from = winner.scope;
    rsx! {
        div { class: "flex min-w-0 items-center justify-between gap-2",
            button {
                id: "token-layer",
                r#type: "button",
                class: PICKER_CLASS,
                "aria-expanded": "{open()}",
                "aria-controls": "token-layers",
                onclick: move |_| open.toggle(),
                span { class: "min-w-0 truncate", "{field_label}" }
                {glyph(icons::PICKER, icons::CARET_SIZE, "shrink-0")}
            }
            SaveStatus { status, dirty }
        }
        // Keyed by the layer, so picking another one never carries text typed for the last.
        for edited in [target.clone()] {
            Field {
                key: "{edited.scope:?}",
                id: "token-value",
                value: stored.clone(),
                label: field_label.clone(),
                mono: true,
                on_edit: {
                    let typed_against = typed_against.clone();
                    move |typed: String| on_edit.call(typed != typed_against)
                },
                on_commit: move |next: String| {
                    on_commit
                        .call(Commit {
                            scope: edited.scope,
                            label: edited.label.clone(),
                            value: next,
                            from: None,
                        })
                },
            }
        }
        if picked.is_some() {
            p { class: NOTE_CLASS, "{winner_name} overrides this." }
        } else if !shadows.is_empty() {
            p { class: NOTE_CLASS, "Overrides {shadows.join(\", \")}." }
        }
        if open() {
            div { id: "token-layers", role: "group", "aria-label": "{LAYERS}", class: LIST_CLASS,
                for slot in slots.iter().cloned() {
                    LayerRow {
                        key: "{slot.target.scope:?}",
                        current: slot.target.scope == target.scope,
                        slot,
                        on_pick: move |scope: VariableScope| {
                            open.set(false);
                            on_pick.call((scope != from).then_some(scope));
                        },
                    }
                }
            }
            if !others.is_empty() {
                div { class: "flex flex-col gap-1.5 border-t border-line pt-2",
                    span { class: LABEL_CLASS, "{MOVE_TO}" }
                    div { class: "flex flex-wrap gap-1.5",
                    for slot in others {
                        {
                            let (_, kind) = layer_kind(slot.target.scope);
                            let text = if slot.value.is_some() { format!("{REPLACE_IN} {kind}") } else { kind.to_owned() };
                            let moving = value.clone();
                            rsx! {
                                button {
                                    key: "{kind}",
                                    id: "token-move-{kind.to_lowercase()}",
                                    r#type: "button",
                                    class: button_class(Variant::Neutral, Some(Tier::Chrome)),
                                    onclick: move |_| {
                                        open.set(false);
                                        on_commit
                                            .call(Commit {
                                                scope: slot.target.scope,
                                                label: slot.target.label.clone(),
                                                value: moving.clone(),
                                                from: Some(from),
                                            });
                                    },
                                    "{text}"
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

/// One layer in the picker: its initial, its name, what it holds for the name, and a check on the
/// one the field writes.
#[component]
fn LayerRow(slot: Slot, current: bool, on_pick: EventHandler<VariableScope>) -> Element {
    let (initial, kind) = layer_kind(slot.target.scope);
    let shown = layer_name(slot.target.scope, &slot.target.label);
    let scope = slot.target.scope;
    rsx! {
        button {
            id: "token-layer-{kind.to_lowercase()}",
            r#type: "button",
            class: ROW_CLASS,
            "aria-pressed": "{current}",
            onclick: move |_| on_pick.call(scope),
            span { class: MARK_CLASS, "aria-hidden": "true", "{initial}" }
            span { class: "min-w-0 shrink truncate", "{shown}" }
            match slot.value {
                Some(value) => rsx! {
                    span { class: "ml-auto min-w-0 max-w-[50%] truncate font-mono text-2xs text-ink-faint", "{value}" }
                },
                None => rsx! {
                    span { class: "ml-auto shrink-0 text-2xs text-ink-faint", "{NOT_SET}" }
                },
            }
            span { class: "flex w-3 shrink-0 justify-end text-ink-dim",
                if current {
                    {glyph(icons::CHECK, STATUS_ICON_SIZE, "")}
                }
            }
        }
    }
}

/// What a layer is called in the box: an environment or a collection by its own name, globals by
/// the name Postman gives them.
fn layer_name(scope: VariableScope, label: &str) -> String {
    match scope {
        VariableScope::Globals => GLOBALS_NAME.to_owned(),
        VariableScope::Environment | VariableScope::Collection => label.to_owned(),
    }
}

/// The initial Postman marks a layer with, and the word for it.
fn layer_kind(scope: VariableScope) -> (&'static str, &'static str) {
    match scope {
        VariableScope::Environment => ("E", "Environment"),
        VariableScope::Collection => ("C", "Collection"),
        VariableScope::Globals => ("G", "Globals"),
    }
}

/// Which list under the field is open. Choosing an environment from inside Add to goes back to
/// Add to, where the environment is now a row; from the footer it closes the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opened {
    Nothing,
    Targets,
    Environments { adding: bool },
}

/// The field's state in one word, on the label's line: typed and not kept, being written, or
/// written. A write that is under way outranks newer typing; newer typing outranks a past write.
/// The slot is always there, so a word appearing never moves the field.
#[component]
fn SaveStatus(status: Status, dirty: bool) -> Element {
    let shown = match (status, dirty) {
        (Status::Saving, _) => Some(("text-ink-faint", false, SAVING)),
        (_, true) => Some(("text-ink-faint", false, UNSAVED_HINT)),
        (Status::Saved(_), false) => Some(("text-ok", true, SAVED)),
        (Status::Moved(_), false) => Some(("text-ok", true, MOVED)),
        (Status::Idle, false) => None,
    };
    rsx! {
        span { id: "token-status", role: "status", class: STATUS_CLASS,
            if let Some((tone, check, text)) = shown {
                span { class: "flex items-center gap-1 {tone}", "data-status": "{text}",
                    if check {
                        {glyph(icons::CHECK, STATUS_ICON_SIZE, "")}
                    }
                    "{text}"
                }
            }
        }
    }
}

/// Postman's box for a name defined nowhere: a value, then the layer to add it to. Adding takes a
/// press and not a blur: an empty string is a legal value, and adding a key to a file other
/// requests read is an explicit act. `Enter` adds it to the first layer, the one that would win.
#[component]
fn Define(
    name: String,
    targets: Vec<Target>,
    status: Status,
    on_commit: EventHandler<(VariableScope, String, String)>,
    on_dismiss: EventHandler<()>,
) -> Element {
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let mut draft = use_signal(String::new);
    let mut opened = use_signal(|| Opened::Nothing);
    let chosen = session_environment(session);
    let environments: Vec<String> = workspace
        .environments
        .read()
        .iter()
        .map(|environment| environment.name.clone())
        .collect();
    let no_environment = !targets.iter().any(|target| target.scope == VariableScope::Environment);
    let winner = targets.first().cloned();
    let add = move |target: Target| on_commit.call((target.scope, target.label, draft.peek().clone()));
    // The name dialog is a surface of its own, and a press on it would close the box anyway.
    let create = move |_| {
        on_dismiss.call(());
        crate::shell::ask_create_environment(workspace, session, false);
    };
    let show_variables = move |_| {
        on_dismiss.call(());
        let mut overlay = session.overlay;
        overlay.set(Some(Overlay::Variables { environment: None }));
    };
    let mut toggle = move |next: Opened| opened.set(if opened() == next { Opened::Nothing } else { next });
    let adding_open = opened() == Opened::Targets;
    let switching = matches!(opened(), Opened::Environments { .. });
    rsx! {
        div { class: "flex min-w-0 items-baseline justify-between gap-2",
            span { class: LABEL_CLASS, "{NOT_DEFINED}" }
            SaveStatus { status, dirty: false }
        }
        input {
            id: "token-define-value",
            class: "h-control-lg w-full min-w-0 rounded-sm border border-line-strong bg-control px-2 font-mono text-xs text-ink placeholder:text-ink-faint",
            r#type: "text",
            spellcheck: "false",
            autocomplete: "off",
            placeholder: ADD_PLACEHOLDER,
            "aria-label": "Value for {name}",
            oninput: move |event| draft.set(event.value()),
            onkeydown: move |event: KeyboardEvent| {
                if event.key() == Key::Enter
                    && let Some(target) = winner.clone()
                {
                    add(target);
                }
            },
        }
        div { class: "flex min-w-0 items-center justify-between gap-2",
            button {
                id: "token-add-to",
                r#type: "button",
                class: "{button_class(Variant::Neutral, Some(Tier::Chrome))} inline-flex items-center gap-1",
                "aria-expanded": "{adding_open}",
                "aria-controls": "token-targets",
                onclick: move |_| toggle(Opened::Targets),
                "{ADD_TO}"
                {glyph(icons::PICKER, icons::CARET_SIZE, "")}
            }
            button {
                id: "token-variables",
                r#type: "button",
                class: "inline-flex items-center gap-0.5 text-2xs {LINK_CLASS}",
                onclick: show_variables,
                "{VARIABLES_IN_REQUEST}"
                {glyph(icons::CARET_RIGHT, icons::CARET_SIZE, "")}
            }
        }
        match opened() {
            Opened::Nothing => rsx! {},
            Opened::Targets => rsx! {
                div { id: "token-targets", role: "group", "aria-label": "{ADD_TO}", class: LIST_CLASS,
                    if no_environment {
                        p { class: "px-1.5 py-1 {NOTE_CLASS}",
                            "{NO_ENVIRONMENT_SELECTED} "
                            button {
                                id: "token-select-environment",
                                r#type: "button",
                                class: LINK_CLASS,
                                onclick: move |_| opened.set(Opened::Environments { adding: true }),
                                "{SELECT}"
                            }
                            " or "
                            button {
                                id: "token-create-environment",
                                r#type: "button",
                                class: LINK_CLASS,
                                onclick: create,
                                "{CREATE_ONE}"
                            }
                        }
                    }
                    for target in targets.iter().cloned() {
                        TargetRow { key: "{target.label}", target, on_pick: add }
                    }
                }
            },
            Opened::Environments { adding } => rsx! {
                div { id: "token-environments", role: "group", "aria-label": "{SWITCH_ENVIRONMENT}", class: LIST_CLASS,
                    if environments.is_empty() {
                        p { class: "px-1.5 py-1 {NOTE_CLASS}",
                            "{NO_ENVIRONMENTS} "
                            button { r#type: "button", class: LINK_CLASS, onclick: create, "{CREATE_ONE}" }
                        }
                    }
                    for environment in environments {
                        {
                            let current = chosen.as_deref() == Some(environment.as_str());
                            rsx! {
                        button {
                            key: "{environment}",
                            r#type: "button",
                            class: ROW_CLASS,
                            "data-environment": "{environment}",
                            "aria-pressed": "{current}",
                            onclick: {
                                let environment = environment.clone();
                                move |_| {
                                    session.choose_environment(Some(environment.clone()));
                                    opened.set(if adding { Opened::Targets } else { Opened::Nothing });
                                }
                            },
                            span { class: "min-w-0 truncate", "{environment}" }
                            if current {
                                span { class: "ml-auto text-ink-dim", {glyph(icons::CHECK, STATUS_ICON_SIZE, "")} }
                            }
                        }
                            }
                        }
                    }
                }
            },
        }
        p { class: NOTE_CLASS,
            "{DEFINED_ALREADY} "
            button {
                id: "token-switch-environment",
                r#type: "button",
                class: LINK_CLASS,
                "aria-expanded": "{switching}",
                onclick: move |_| toggle(Opened::Environments { adding: false }),
                "{SWITCH_ENVIRONMENT}"
            }
        }
    }
}

/// One layer under Add to: its initial, its name, and what kind of layer it is.
#[component]
fn TargetRow(target: Target, on_pick: EventHandler<Target>) -> Element {
    let (initial, kind) = layer_kind(target.scope);
    let shown = layer_name(target.scope, &target.label);
    rsx! {
        button {
            id: "token-add-{kind.to_lowercase()}",
            r#type: "button",
            class: ROW_CLASS,
            onclick: {
                let target = target.clone();
                move |_| on_pick.call(target.clone())
            },
            span { class: MARK_CLASS, "aria-hidden": "true", "{initial}" }
            span { class: "min-w-0 truncate", "{shown}" }
            if shown != kind {
                span { class: "ml-auto shrink-0 text-2xs text-ink-faint", "{kind}" }
            }
        }
    }
}
