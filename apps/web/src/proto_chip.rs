//! The request's `.proto`, worn in the method bar: which file `schema.location` names and
//! whether it loads, without opening Settings to find out. Its popover says the rest and is the
//! one place to point the request at a different file (record 088).
//!
//! The engine reads the file (`describe-schema`), as it does for Send: the page only ever holds
//! the answer, so a chip can never disagree with what Send would do.

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use protocol::{DialogAsk, EngineCall, MethodChoices, RunArgs, SchemaDescription, SchemaHealth};
use serde_json::Value;

use crate::bridge;
use crate::controls::{Button, Tier, Variant};
use crate::icons::{self, CARET_SIZE, glyph};
use crate::model::command::draft_of;
use crate::model::protos::{ChipTone, OpenAt, chip_face, chip_heading, failure_place, file_name};
use crate::model::reflection::{
    ASK_AGAIN_LABEL, REFLECTION_CHIP, REFLECTION_HEADING, Reflected, answered_note, failed_reflection,
    reflection_authority, reflection_failure, reflection_tone,
};
use crate::model::request::{REFLECTION_SOURCE, edit, field, has_descriptor, read_text, steps, uses_reflection};
use crate::open_file::OpenFileButton;
use crate::popover;
use crate::request_editor::apply;
use crate::session::{Overlay, SessionStore};
use crate::token_box::{CONTENT_CLASS, NOTE_CLASS, use_dismiss};
use crate::workspace::WorkspaceStore;

/// A field's height and fill, so the chip reads as the start of the method field it sits against.
const CHIP_CLASS: &str = "flex h-control-lg max-w-48 shrink-0 items-center gap-1.5 rounded-sm border border-line-strong bg-control px-2 font-mono text-xs text-ink transition-[color,background-color] duration-(--duration-press) ease-out hover:bg-hover aria-expanded:bg-hover";
const DOT_CLASS: &str = "size-1.5 shrink-0 rounded-full";
const LOADING_CLASS: &str = "text-ink-faint";
const HEADING_CLASS: &str = "font-mono text-xs font-medium text-ink";
const PATH_CLASS: &str = "font-mono text-2xs break-all text-ink-dim";
const DETAIL_CLASS: &str = "font-mono text-2xs break-all text-ink-faint";
const ACTIONS_CLASS: &str = "flex flex-col items-stretch gap-1 border-t border-line pt-2";
const CHIP_LABEL: &str = "The request's .proto file";
const LOADS: &str = "Loads.";
const LOADING: &str = "Reading the proto…";
const DESCRIPTOR_NOTE: &str =
    "No schema.location. Send builds the call from the methodDescriptor embedded in the request.";
const NONE_NOTE: &str = "This request names no .proto file and embeds no descriptor, so it cannot be sent yet.";
const FALLBACK_NOTE: &str = "Send falls back to the methodDescriptor embedded in the request.";
const UNDECLARED_NOTE: &str =
    "Not declared in .postman/resources.yaml. The method picker offers its methods to this request only.";
const CHOOSE_LABEL: &str = "Choose a .proto file…";
/// Opens the Protos pane on this request's proto, its row unfolded.
const SHOW_LABEL: &str = "Manage protos";
const DECLARE_LABEL: &str = "Declare in Protos";
const REFLECT_LABEL: &str = "Use server reflection";
const ASKING: &str = "Asking the server…";
/// `data-health` before the server has been asked: nothing is known about it.
const UNKNOWN_HEALTH: &str = "unknown";
const UNKNOWN_DOT: &str = "bg-line-strong";

/// What the request's server answered reflection, shared by the proto chip and the method picker.
pub type Reflection = Signal<Option<Reflected>>;

/// The answer `reflection` holds for `node_id`, if it holds one for that request.
pub fn reflected_for(reflection: Reflection, node_id: &str) -> Option<MethodChoices> {
    reflection
        .read()
        .as_ref()
        .filter(|held| held.node_id == node_id)
        .map(|held| held.choices.clone())
}

/// Asks the server of the request `node_id` for its methods, through the engine's cache unless
/// `fresh`, with the request as the tab has it and the toolbar's environment, as Send would reach
/// it. A failed call is kept as the server's failure: the picker and the popover say why.
pub fn ask_reflection(
    workspace: WorkspaceStore,
    session: SessionStore,
    mut reflection: Reflection,
    node_id: String,
    fresh: bool,
) {
    let mut args = RunArgs::new(node_id.clone());
    args.environment = session.environment.peek().clone();
    args.draft = workspace.tabs.peek().get(&node_id).and_then(draft_of);
    if fresh && reflection.peek().as_ref().is_some_and(|held| held.node_id == node_id) {
        reflection.set(None);
    }
    // The popover or the picker that asked may be gone by the time the server answers; the
    // answer is the method bar's, so a dropped bar is the one owner that cannot take it.
    spawn_forever(async move {
        let choices = match bridge::engine::<MethodChoices>(EngineCall::ReflectMethods { args, fresh }).await {
            Ok(choices) => choices,
            Err(error) => failed_reflection(error),
        };
        if let Ok(mut held) = reflection.try_write() {
            *held = Some(Reflected { node_id, choices });
        }
    });
}

/// Points the request at a `.proto` from a file sheet (record 084): the location to write is
/// the engine's, an undeclared file is put up for declaring, and a method the new file lacks
/// opens the picker. A `reflected` request reads the file instead from now on.
pub fn choose_proto(
    workspace: WorkspaceStore,
    session: SessionStore,
    node_id: String,
    start_in: Option<String>,
    method_path: String,
    reflected: bool,
    mut picking: Signal<bool>,
) {
    // The sheet answers after whatever offered it is gone, so the task cannot be its.
    spawn_forever(async move {
        let picked = match bridge::dialog(&DialogAsk::ProtoFile { start_in }).await {
            Ok(paths) => paths.into_iter().next(),
            Err(error) => {
                session.fail_on(&node_id, error);
                return;
            }
        };
        let Some(proto) = picked else { return };
        let draft = workspace.tabs.peek().get(&node_id).and_then(draft_of);
        let call = EngineCall::DescribeSchema {
            node_id: node_id.clone(),
            draft,
            proto: Some(proto),
        };
        let chosen = match bridge::engine::<SchemaDescription>(call).await {
            Ok(chosen) => chosen,
            Err(error) => {
                session.fail_on(&node_id, error);
                return;
            }
        };
        let Some(location) = chosen.location.clone() else {
            return;
        };
        let mut edits = vec![edit(steps(field::SCHEMA_LOCATION), Some(Value::String(location)))];
        if reflected {
            edits.push(edit(steps(field::SCHEMA_SOURCE), None));
        }
        apply(workspace, &node_id, edits);
        // Record 084: an undeclared file sends as it is, and declaring it is put up for
        // review rather than written behind the user's back.
        if !chosen.declared {
            if let Some(file) = chosen.file {
                let mut overlay = session.overlay;
                overlay.set(Some(Overlay::Protos {
                    declare: vec![file],
                    focus: None,
                }));
            }
        } else if chosen.health == SchemaHealth::Ok && !chosen.methods.contains(&method_path) {
            // The method named is not in the new file: the next thing to do is pick one.
            picking.set(true);
        }
    });
}

/// The chip's dot, or the glyph that says there is no file to be healthy.
fn tone_mark(tone: ChipTone) -> Element {
    let fill = match tone {
        ChipTone::Ok => "bg-ok",
        ChipTone::Warn => "bg-warn",
        ChipTone::Danger => "bg-danger",
        ChipTone::Unset => return glyph(icons::IMPORT, CARET_SIZE, "shrink-0 text-glyph"),
    };
    rsx! { span { class: "{DOT_CLASS} {fill}", "aria-hidden": "true" } }
}

/// What the chip is asked about: a change to any is a different answer, and nothing else in the
/// request is.
fn schema_key(data: &Value) -> (String, bool, bool) {
    (
        read_text(data, field::SCHEMA_LOCATION),
        has_descriptor(data),
        uses_reflection(data),
    )
}

/// The folder of the request's `.proto`, where the file sheet starts.
fn folder_of(described: Option<&SchemaDescription>) -> Option<String> {
    let file = described?.file.as_deref()?;
    Some(
        file.rsplit_once(['/', '\\'])
            .map_or(file, |(folder, _)| folder)
            .to_owned(),
    )
}

#[component]
pub fn ProtoChip(node_id: String, data: Value, picking: Signal<bool>, reflection: Reflection) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let mut described = use_signal(|| None::<SchemaDescription>);
    let mut open = use_signal(|| false);
    // Bumped to ask again with nothing in the request changed: the file may have.
    let mut asked = use_signal(|| 0_u32);
    let mut trigger = use_signal(|| None::<web_sys::Element>);
    let reflects = uses_reflection(&data);

    let question = (node_id.clone(), schema_key(&data), asked());
    use_effect(use_reactive!(|question| {
        let (node_id, (_, _, reflects), _) = question;
        // The server is asked only when the popover or the picker is opened: opening a tab does
        // not reach out to a server, and there is no file to read.
        if reflects {
            return;
        }
        let at = node_id.clone();
        // The draft, so a location typed or picked but not saved is what the chip describes.
        let draft = workspace.tabs.peek().get(&node_id).and_then(draft_of);
        spawn(async move {
            let call = EngineCall::DescribeSchema {
                node_id,
                draft,
                proto: None,
            };
            match bridge::engine::<SchemaDescription>(call).await {
                Ok(answer) => described.set(Some(answer)),
                Err(error) => {
                    described.set(None);
                    session.fail_on(&at, error);
                }
            }
        });
    }));

    let shown = described();
    let answer = reflected_for(reflection, &node_id);
    let (text, health, mark, loading) = if reflects {
        let tone = reflection_tone(answer.as_ref());
        let mark = match tone {
            Some(tone) => tone_mark(tone),
            None => rsx! { span { class: "{DOT_CLASS} {UNKNOWN_DOT}", "aria-hidden": "true" } },
        };
        (
            REFLECTION_CHIP.to_owned(),
            tone.map_or(UNKNOWN_HEALTH, ChipTone::name),
            mark,
            false,
        )
    } else {
        match shown.as_ref().map(chip_face) {
            Some(face) => (face.text, face.tone.name(), tone_mark(face.tone), false),
            None => (
                file_name(&read_text(&data, field::SCHEMA_LOCATION)).to_owned(),
                "loading",
                rsx! { span { class: "{DOT_CLASS} {UNKNOWN_DOT}", "aria-hidden": "true" } },
                true,
            ),
        }
    };
    let title = if reflects {
        answer
            .as_ref()
            .and_then(reflection_authority)
            .map_or_else(|| REFLECTION_HEADING.to_owned(), str::to_owned)
    } else {
        shown
            .as_ref()
            .and_then(|description| description.label.clone())
            .unwrap_or_else(|| CHIP_LABEL.to_owned())
    };
    let ask_id = node_id.clone();

    rsx! {
        div { class: "contents",
            button {
                id: "request-proto",
                r#type: "button",
                class: CHIP_CLASS,
                "aria-label": CHIP_LABEL,
                "aria-haspopup": "dialog",
                "aria-expanded": "{open()}",
                "data-health": health,
                title: "{title}",
                onmounted: move |event| trigger.set(crate::dom::element_of(&event.data())),
                onclick: move |_| {
                    let next = !open();
                    if next {
                        if reflects {
                            ask_reflection(workspace, session, reflection, ask_id.clone(), false);
                        } else {
                            asked += 1;
                        }
                    }
                    open.set(next);
                },
                {mark}
                span { class: if loading { "truncate {LOADING_CLASS}" } else { "truncate" }, "{text}" }
            }
            if open() {
                ProtoPopover {
                    node_id: node_id.clone(),
                    described: shown.clone(),
                    method_path: read_text(&data, field::METHOD_PATH),
                    trigger: trigger(),
                    picking,
                    reflects,
                    reflection,
                    on_dismiss: move |()| open.set(false),
                }
            }
        }
    }
}

#[component]
fn ProtoPopover(
    node_id: String,
    described: Option<SchemaDescription>,
    method_path: String,
    trigger: Option<web_sys::Element>,
    picking: Signal<bool>,
    reflects: bool,
    reflection: Reflection,
    on_dismiss: EventHandler<()>,
) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let mut content = use_dismiss(on_dismiss);
    let following = use_hook(popover::Following::default);
    let anchor = trigger
        .as_ref()
        .map(|trigger| popover::Anchor::below(popover::Rect::of(trigger), popover::Align::Start));
    let (left, top) = anchor.map_or((0.0, 0.0), |anchor| {
        (anchor.rect.left, anchor.rect.top + anchor.rect.height + anchor.offset)
    });

    let choose = {
        let node_id = node_id.clone();
        let start_in = folder_of(described.as_ref());
        move |_| {
            on_dismiss.call(());
            choose_proto(
                workspace,
                session,
                node_id.clone(),
                start_in.clone(),
                method_path.clone(),
                reflects,
                picking,
            );
        }
    };
    // D18: the request names where its schema comes from, and nothing of what the server says
    // is written into it; a location or a descriptor it had stays for the day it goes back.
    let reflect = {
        let node_id = node_id.clone();
        move |_| {
            on_dismiss.call(());
            let source = Value::String(REFLECTION_SOURCE.to_owned());
            apply(
                workspace,
                &node_id,
                vec![edit(steps(field::SCHEMA_SOURCE), Some(source))],
            );
            ask_reflection(workspace, session, reflection, node_id.clone(), false);
        }
    };
    let ask_again = {
        let node_id = node_id.clone();
        move |_| ask_reflection(workspace, session, reflection, node_id.clone(), true)
    };
    let undeclared = !reflects
        && described.as_ref().is_some_and(|description| {
            description.file.is_some() && !description.declared && description.health != SchemaHealth::Missing
        });
    let open_at = described
        .as_ref()
        .filter(|_| !reflects)
        .and_then(|description| description.failure.as_ref())
        .and_then(|failure| failure.location.as_ref())
        .map(OpenAt::at);
    let show = {
        let file = described
            .as_ref()
            .filter(|_| !reflects)
            .and_then(|description| description.file.clone());
        move |_| {
            on_dismiss.call(());
            let declare = file.clone().filter(|_| undeclared).into_iter().collect();
            let focus = file.clone().filter(|_| !undeclared);
            let mut overlay = session.overlay;
            overlay.set(Some(Overlay::Protos { declare, focus }));
        }
    };
    let answer = reflected_for(reflection, &node_id);

    rsx! {
        div { class: popover::PROBE_CLASS, "aria-hidden": "true" }
        div {
            id: "proto-popover",
            role: "dialog",
            "aria-label": CHIP_LABEL,
            class: CONTENT_CLASS,
            style: "left: {left}px; top: {top}px",
            onmounted: move |event| {
                let element = crate::dom::element_of(&event.data());
                if let (Some(element), Some(anchor)) = (element.as_ref(), anchor) {
                    following.set(popover::follow(element, anchor, popover::MENU_PADDING_PX, |_, _| {}));
                }
                // The chip counts as inside: pressing it again closes rather than reopens.
                content.set(element.and_then(|element| element.parent_element()));
            },
            if reflects {
                ServerAnswer { answer }
            } else {
                match described {
                    None => rsx! { p { class: NOTE_CLASS, "{LOADING}" } },
                    Some(description) => rsx! { Described { description, undeclared } },
                }
            }
            div { class: ACTIONS_CLASS,
                if let Some(open) = open_at {
                    OpenFileButton { id: "proto-open-file", open, before: on_dismiss }
                }
                if reflects {
                    Button {
                        id: "proto-reflect-again",
                        variant: Variant::Neutral,
                        tier: Tier::Chrome,
                        onclick: ask_again,
                        "{ASK_AGAIN_LABEL}"
                    }
                }
                Button {
                    id: "proto-choose",
                    variant: Variant::Neutral,
                    tier: Tier::Chrome,
                    onclick: choose,
                    "{CHOOSE_LABEL}"
                }
                if !reflects {
                    Button {
                        id: "proto-reflect",
                        variant: Variant::Neutral,
                        tier: Tier::Chrome,
                        onclick: reflect,
                        "{REFLECT_LABEL}"
                    }
                }
                Button {
                    id: "proto-show",
                    variant: Variant::Quiet,
                    tier: Tier::Chrome,
                    onclick: show,
                    if undeclared { "{DECLARE_LABEL}" } else { "{SHOW_LABEL}" }
                }
            }
        }
    }
}

/// The server that was asked and what it answered: the counts, or its failure with the hint.
#[component]
fn ServerAnswer(answer: Option<MethodChoices>) -> Element {
    let authority = answer.as_ref().and_then(reflection_authority).map(str::to_owned);
    let failure = answer.as_ref().and_then(reflection_failure).cloned();
    rsx! {
        p { id: "proto-heading", class: HEADING_CLASS, "{REFLECTION_HEADING}" }
        if let Some(authority) = authority {
            p { id: "proto-path", class: PATH_CLASS, "{authority}" }
        }
        match (answer.as_ref(), failure) {
            (None, _) => rsx! { p { id: "proto-health", class: NOTE_CLASS, "{ASKING}" } },
            (Some(_), Some(failure)) => rsx! {
                div { id: "proto-health", class: "flex flex-col gap-0.5",
                    p { class: "text-2xs break-words text-danger", {failure.message.clone()} }
                    for detail in failure.details.iter() {
                        p { class: DETAIL_CLASS, "{detail}" }
                    }
                }
            },
            (Some(answer), None) => rsx! { p { id: "proto-health", class: "text-2xs text-ok", {answered_note(answer)} } },
        }
    }
}

/// The heading, the file and how it stands: one line each, the failure with the place it points.
#[component]
fn Described(description: SchemaDescription, undeclared: bool) -> Element {
    let heading = chip_heading(&description);
    let place = description.failure.as_ref().and_then(failure_place);
    rsx! {
        p { id: "proto-heading", class: HEADING_CLASS, "{heading}" }
        if let Some(label) = description.label.as_ref() {
            p { id: "proto-path", class: PATH_CLASS, "{label}" }
        }
        match description.health {
            SchemaHealth::Ok => rsx! { p { id: "proto-health", class: "text-2xs text-ok", "{LOADS}" } },
            SchemaHealth::Descriptor => rsx! { p { id: "proto-health", class: NOTE_CLASS, "{DESCRIPTOR_NOTE}" } },
            SchemaHealth::None => rsx! { p { id: "proto-health", class: NOTE_CLASS, "{NONE_NOTE}" } },
            SchemaHealth::Missing | SchemaHealth::Broken => rsx! {
                div { id: "proto-health", class: "flex flex-col gap-0.5",
                    if let Some(failure) = description.failure.as_ref() {
                        p { class: "text-2xs break-words text-danger", {failure.message.clone()} }
                        if let Some(place) = place {
                            p { id: "proto-place", class: DETAIL_CLASS, "{place}" }
                        }
                        for detail in failure.details.iter() {
                            p { class: DETAIL_CLASS, "{detail}" }
                        }
                        if let Some(suggestion) = failure.suggestion.as_ref() {
                            p { class: NOTE_CLASS, "{suggestion}" }
                        }
                    }
                    if description.fallback {
                        p { class: NOTE_CLASS, "{FALLBACK_NOTE}" }
                    }
                }
            },
        }
        if undeclared {
            p { id: "proto-undeclared", class: NOTE_CLASS, "{UNDECLARED_NOTE}" }
        }
    }
}
