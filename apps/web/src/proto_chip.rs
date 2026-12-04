//! The request's `.proto`, worn in the method bar: which file `schema.location` names and
//! whether it loads, without opening Settings to find out. Its popover says the rest and is the
//! one place to point the request at a different file (record 088).
//!
//! The engine reads the file (`describe-schema`), as it does for Send: the page only ever holds
//! the answer, so a chip can never disagree with what Send would do.

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use protocol::{DialogAsk, EngineCall, SchemaDescription, SchemaHealth};
use serde_json::Value;

use crate::bridge;
use crate::controls::{Button, Tier, Variant};
use crate::icons::{self, CARET_SIZE, glyph};
use crate::model::command::draft_of;
use crate::model::protos::{ChipTone, OpenAt, chip_face, chip_heading, failure_place, file_name};
use crate::model::request::{edit, field, has_descriptor, read_text, steps};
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

/// What the chip is asked about: a change to either is a different answer, and nothing else in
/// the request is.
fn schema_key(data: &Value) -> (String, bool) {
    (read_text(data, field::SCHEMA_LOCATION), has_descriptor(data))
}

#[component]
pub fn ProtoChip(node_id: String, data: Value, picking: Signal<bool>) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let mut described = use_signal(|| None::<SchemaDescription>);
    let mut open = use_signal(|| false);
    // Bumped to ask again with nothing in the request changed: the file may have.
    let mut asked = use_signal(|| 0_u32);
    let mut trigger = use_signal(|| None::<web_sys::Element>);

    let question = (node_id.clone(), schema_key(&data), asked());
    use_effect(use_reactive!(|question| {
        let (node_id, _, _) = question;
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
    let face = shown.as_ref().map(chip_face);
    let fallback = file_name(&read_text(&data, field::SCHEMA_LOCATION)).to_owned();
    let (text, health) = match &face {
        Some(face) => (face.text.clone(), face.tone.name()),
        None => (fallback, "loading"),
    };
    let title = shown
        .as_ref()
        .and_then(|description| description.label.clone())
        .unwrap_or_else(|| CHIP_LABEL.to_owned());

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
                        asked += 1;
                    }
                    open.set(next);
                },
                match face {
                    Some(face) => tone_mark(face.tone),
                    None => rsx! { span { class: "{DOT_CLASS} bg-line-strong", "aria-hidden": "true" } },
                }
                span { class: if shown.is_none() { "truncate {LOADING_CLASS}" } else { "truncate" }, "{text}" }
            }
            if open() {
                ProtoPopover {
                    node_id: node_id.clone(),
                    described: shown.clone(),
                    method_path: read_text(&data, field::METHOD_PATH),
                    trigger: trigger(),
                    picking,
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
    on_dismiss: EventHandler<()>,
) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let mut picking = picking;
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
        let start_in = described
            .as_ref()
            .and_then(|description| description.file.as_deref())
            .map(|file| {
                file.rsplit_once(['/', '\\'])
                    .map_or(file, |(folder, _)| folder)
                    .to_owned()
            });
        move |_| {
            on_dismiss.call(());
            let node_id = node_id.clone();
            let start_in = start_in.clone();
            let method_path = method_path.clone();
            // The popover is gone by the time the sheet answers, so the task cannot be its.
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
                apply(
                    workspace,
                    &node_id,
                    vec![edit(steps(field::SCHEMA_LOCATION), Some(Value::String(location)))],
                );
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
    };
    let undeclared = described.as_ref().is_some_and(|description| {
        description.file.is_some() && !description.declared && description.health != SchemaHealth::Missing
    });
    let open_at = described
        .as_ref()
        .and_then(|description| description.failure.as_ref())
        .and_then(|failure| failure.location.as_ref())
        .map(OpenAt::at);
    let show = {
        let file = described.as_ref().and_then(|description| description.file.clone());
        move |_| {
            on_dismiss.call(());
            let declare = file.clone().filter(|_| undeclared).into_iter().collect();
            let focus = file.clone().filter(|_| !undeclared);
            let mut overlay = session.overlay;
            overlay.set(Some(Overlay::Protos { declare, focus }));
        }
    };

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
            match described {
                None => rsx! { p { class: NOTE_CLASS, "{LOADING}" } },
                Some(description) => rsx! { Described { description, undeclared } },
            }
            div { class: ACTIONS_CLASS,
                if let Some(open) = open_at {
                    OpenFileButton { id: "proto-open-file", open, before: on_dismiss }
                }
                Button {
                    id: "proto-choose",
                    variant: Variant::Neutral,
                    tier: Tier::Chrome,
                    onclick: choose,
                    "{CHOOSE_LABEL}"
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
