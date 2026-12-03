//! `panes/BodyViewer.tsx`: a response body, read in windows from the engine's body store.
//!
//! The pane holds at most `VIEWER_RETAINED_BYTES` of a large body: scrolling near the bottom asks
//! for the next window, the strip under it moves to the start, back, next or end, and find runs on
//! the engine over the whole body when the editor does not hold all of it.
//!
//! A body kept in request history is read, searched and formatted the same way, by the shell from
//! its history file instead of by the engine.

use dioxus::prelude::*;
use futures_util::FutureExt;
use protocol::{BodyMatch, BodyWindow, EngineCall, EngineError, ResponseBody};

use crate::bridge;
use crate::controls::{Button, CopyButton, IconButton, Variant, hint};
use crate::editor::{CodeEditor, EditorEvent, FindReply, FindTotals, Reveal, ScrollEdge};
use crate::icons::{self, ICON_SIZE, glyph};
use crate::model::body::{
    BodyMove, CodeLanguage, CopySource, FindSource, REMOTE_FIND_CAP, char_range, copy_source, extend_view, find_source,
    format_availability, format_bytes, is_whole, offset_for_match, request_offset, seed_view, utf8_length, view_end,
    view_start, view_text, viewer_language,
};
use crate::shell::AppearanceStore;

const NO_BODY_HINT: &str = "This request returned no body.";
const SEARCH_HINT: &str = "Find (⌘F)";
const FORMAT_HINT: &str = "Pretty-print";
const RAW_HINT: &str = "Show the raw body";
const COPY_HINT: &str = "Copy response body";
const MOVES: [(BodyMove, &str); 4] = [
    (BodyMove::Start, "Start"),
    (BodyMove::Previous, "Back"),
    (BodyMove::Next, "Next"),
    (BodyMove::End, "End"),
];

/// A match the find bar stepped to: where it is in bytes, and the serial that reveals it once.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Target {
    offset: u64,
    length: u64,
    serial: u32,
}

/// One window of a body: from the engine's body store, or from the history entry `history` names.
async fn read_window(
    handle: String,
    history: Option<i64>,
    offset: u64,
    length: Option<u64>,
) -> Result<BodyWindow, EngineError> {
    match history {
        Some(id) => bridge::history_body(id, offset, length).await,
        None => bridge::engine::<BodyWindow>(EngineCall::BodyWindow { handle, offset, length }).await,
    }
}

/// The whole body pretty-printed.
async fn format_body(handle: String, history: Option<i64>) -> Result<String, EngineError> {
    match history {
        Some(id) => bridge::history_body_format(id).await,
        None => bridge::engine::<String>(EngineCall::BodyFormat { handle }).await,
    }
}

/// Where `query` occurs over the whole body.
async fn search_body(
    handle: String,
    history: Option<i64>,
    query: String,
    limit: Option<u64>,
) -> Result<Vec<BodyMatch>, EngineError> {
    match history {
        Some(id) => bridge::history_body_search(id, query, limit).await,
        None => bridge::engine::<Vec<BodyMatch>>(EngineCall::BodySearch { handle, query, limit }).await,
    }
}

#[component]
pub fn BodyViewer(body: ResponseBody, #[props(default)] history: Option<i64>) -> Element {
    let store = use_context::<AppearanceStore>();
    let variant = use_memo(move || (store.preferences)().theme().variant);
    let handle = body.handle.clone();
    let mut view = use_signal(|| seed_view(&body));
    let mut formatted = use_signal(|| None::<String>);
    let mut failure = use_signal(|| None::<String>);
    let mut busy = use_signal(|| false);
    let mut find_requests = use_signal(|| 0_u32);
    let mut hits = use_signal(Vec::<BodyMatch>::new);
    let mut query_length = use_signal(|| 0_u64);
    let mut target = use_signal(|| None::<Target>);
    let mut find_reply = use_signal(|| None::<FindReply>);

    // One window at a time, and only into the view it was asked for.
    let load = {
        let handle = handle.clone();
        move |offset: u64| {
            if *busy.peek() {
                return;
            }
            busy.set(true);
            let handle = handle.clone();
            spawn(async move {
                let answer = read_window(handle.clone(), history, offset, None).await;
                busy.set(false);
                match answer {
                    Ok(window) if view.peek().handle == handle => {
                        let next = extend_view(view.peek().clone(), window);
                        view.set(next);
                    }
                    Ok(_) => {}
                    Err(error) => failure.set(Some(error.message)),
                }
            });
        }
    };

    let text = use_memo(move || view_text(&view.read()));
    let availability = use_memo(move || format_availability(&view.read(), &text.read()));

    // A preview the engine sent empty, and a body that is worth pretty-printing, are both settled
    // once, as the pane opens.
    use_hook({
        let mut load = load.clone();
        let handle = handle.clone();
        move || {
            if crate::model::body::is_empty(&view.peek()) && view.peek().byte_length > 0 {
                load(0);
            }
            if availability.peek().allowed {
                spawn(async move {
                    if let Ok(pretty) = format_body(handle, history).await {
                        formatted.set(Some(pretty));
                    }
                });
            }
        }
    });

    if body.byte_length == 0 {
        return hint(NO_BODY_HINT);
    }

    let pretty = formatted().is_some();
    let whole = is_whole(&view.read());
    let source = find_source(&view.read(), pretty);
    let doc = formatted().unwrap_or_else(&*text);
    let language = if pretty {
        CodeLanguage::Json
    } else {
        viewer_language(&view.read(), &text.read())
    };
    let reveal = match (source, target()) {
        (FindSource::Remote, Some(found)) => char_range(&view.read(), found.offset, found.length).map(|range| Reveal {
            from: u32::try_from(range.from).unwrap_or(u32::MAX),
            to: u32::try_from(range.to).unwrap_or(u32::MAX),
            serial: found.serial,
        }),
        _ => None,
    };
    let allowed = availability().allowed;
    let format_label = if pretty {
        RAW_HINT.to_owned()
    } else if allowed {
        FORMAT_HINT.to_owned()
    } else {
        availability().reason
    };
    let toggle_handle = handle.clone();
    let copy_handle = handle.clone();
    let on_event = {
        let mut load = load.clone();
        let handle = handle.clone();
        move |event: EditorEvent| match event {
            EditorEvent::Edge {
                edge: ScrollEdge::Bottom,
            } => {
                if let Some(offset) = request_offset(&view.peek(), BodyMove::Next) {
                    load(offset);
                }
            }
            EditorEvent::FindSearch { serial, query } => {
                let handle = handle.clone();
                query_length.set(utf8_length(&query));
                spawn(async move {
                    let found = search_body(handle, history, query, Some(REMOTE_FIND_CAP + 1)).await;
                    let result = found.ok().map(|mut found| {
                        let capped = found.len() as u64 > REMOTE_FIND_CAP;
                        found.truncate(usize::try_from(REMOTE_FIND_CAP).unwrap_or(usize::MAX));
                        let total = u32::try_from(found.len()).unwrap_or(u32::MAX);
                        hits.set(found);
                        FindTotals { total, capped }
                    });
                    find_reply.set(Some(FindReply { serial, result }));
                });
            }
            EditorEvent::FindStep { index } => {
                let Some(found) = hits.peek().get(index as usize).cloned() else {
                    return;
                };
                let serial = target.peek().map_or(1, |previous| previous.serial + 1);
                target.set(Some(Target {
                    offset: found.offset,
                    length: *query_length.peek(),
                    serial,
                }));
                let shown = view.peek();
                if found.offset < view_start(&shown) || found.offset >= view_end(&shown) {
                    drop(shown);
                    load(offset_for_match(&found));
                }
            }
            _ => {}
        }
    };
    let content_type = body
        .content_type
        .clone()
        .unwrap_or_else(|| "no content type".to_owned());
    let read: crate::controls::CopyRead = Callback::new(move |()| {
        let handle = copy_handle.clone();
        let source = copy_source(&view.peek(), formatted.peek().as_deref());
        async move {
            match source {
                CopySource::Held { text } => Some(text),
                CopySource::Fetch { length } => read_window(handle, history, 0, Some(length))
                    .await
                    .ok()
                    .map(|window| window.text),
                CopySource::Refused { .. } => None,
            }
        }
        .boxed_local()
    });
    let refusal = match copy_source(&view.read(), formatted.read().as_deref()) {
        CopySource::Refused { reason } => Some(reason),
        _ => None,
    };
    let (start, end, total) = {
        let shown = view.read();
        (view_start(&shown), view_end(&shown), shown.byte_length)
    };

    rsx! {
        div { id: "body-viewer", class: "flex min-h-0 flex-1 flex-col",
            div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-2",
                span { class: "truncate font-mono text-2xs text-ink-dim", "{content_type}" }
                span { class: "text-2xs text-ink-faint", "{format_bytes(body.byte_length)}" }
                div { class: "flex-1" }
                IconButton {
                    id: "body-pretty",
                    label: format_label,
                    active: pretty,
                    disabled: !allowed && !pretty,
                    onclick: move |_| {
                        if formatted.peek().is_some() {
                            formatted.set(None);
                            return;
                        }
                        let handle = toggle_handle.clone();
                        spawn(async move {
                            match format_body(handle, history).await {
                                Ok(pretty) => formatted.set(Some(pretty)),
                                Err(error) => failure.set(Some(error.message)),
                            }
                        });
                    },
                    {glyph(icons::FORMAT, ICON_SIZE, "")}
                }
                IconButton { label: SEARCH_HINT, onclick: move |_| find_requests += 1,
                    {glyph(icons::SEARCH, ICON_SIZE, "")}
                }
                CopyButton { label: COPY_HINT, read, refusal }
            }
            if let Some(message) = failure() {
                p { class: "shrink-0 border-b border-line px-2 py-1.5 text-2xs text-danger", "{message}" }
            }
            CodeEditor {
                doc,
                variant,
                language,
                read_only: true,
                gutter: whole || pretty,
                edges: !pretty,
                remote_find: source == FindSource::Remote,
                find_requests,
                reveal,
                find_reply,
                on_event,
                class: "flex flex-col",
            }
            if !whole && !pretty {
                div {
                    id: "body-range",
                    class: "flex h-tab shrink-0 items-center gap-2 border-t border-line px-2",
                    span { class: "font-mono text-2xs text-ink-dim",
                        "{format_bytes(start)} – {format_bytes(end)} of {format_bytes(total)}"
                    }
                    div { class: "flex-1" }
                    for (step , label) in MOVES {
                        Button {
                            key: "{label}",
                            variant: Variant::Quiet,
                            disabled: request_offset(&view.read(), step).is_none(),
                            onclick: {
                                let mut load = load.clone();
                                move |_| {
                                    if let Some(offset) = request_offset(&view.peek(), step) {
                                        load(offset);
                                    }
                                }
                            },
                            "{label}"
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn moves_are_labelled_as_electron_labels_them() {
        let labels: Vec<&str> = super::MOVES.iter().map(|(_, label)| *label).collect();
        assert_eq!(labels, ["Start", "Back", "Next", "End"]);
    }
}
