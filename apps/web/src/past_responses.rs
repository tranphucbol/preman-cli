//! A request's earlier responses in its response pane, read from request history: a chip in the
//! section row names the one showing and lists the others. An older one stands in for the live
//! response until the reader goes back, the request is sent again, or the entry is gone.

use dioxus::prelude::*;
use protocol::history::{HistoryEntry, HistoryQuery, HistoryRow};

use crate::bridge;
use crate::controls::{Button, Tier, Variant};
use crate::history_pane::{HistoryFeed, clock, row_tag};
use crate::icons::{self, CARET_SIZE, ICON_SIZE, glyph};
use crate::menu::{ContextMenu, Entry};
use crate::model::history::{
    chip_row, pick_clocks, pick_heading, pick_position, row_sender, sender_label, senders_mixed,
};
use crate::model::response::format_duration;
use crate::popover::{Align, Anchor};
use crate::session::{Overlay, SessionStore};
use crate::workspace::WorkspaceStore;

const CHIP_ID: &str = "response-history";
const CHIP_SELECTOR: &str = "#response-history";
/// The field's metrics, as `ProtoChip` wears them, so it reads as a control and not as a fact.
const CHIP_CLASS: &str = "flex h-control shrink-0 items-center gap-1 rounded-sm border border-line-strong bg-control px-1.5 font-mono text-2xs text-ink hover:bg-hover";
const CHIP_TIME_CLASS: &str = "tabular-nums";
const CHIP_PICKED_TIME_CLASS: &str = "tabular-nums text-accent";
const PICK_TIME_CLASS: &str = "shrink-0 font-mono text-2xs tabular-nums text-ink-dim";
const PICK_TAG_CLASS: &str = "flex w-32 shrink-0";
const PICK_DURATION_CLASS: &str = "w-14 shrink-0 text-right text-2xs tabular-nums text-ink-faint";
const OPEN_IN_HISTORY: &str = "Open in History";
const BACK_TO_LATEST: &str = "Back to latest";

/// An older response the reader picked, and what it stands in for: the request it belongs to and
/// the live run showing when it was picked, so a new send or another request shows live again.
#[derive(Clone, PartialEq)]
struct Picked {
    node_id: String,
    over: Option<String>,
    entry: HistoryEntry,
}

#[derive(Clone, PartialEq)]
enum Pick {
    Entry(i64),
    Open,
}

/// The past responses of the request a response pane shows, and the one picked among them.
#[derive(Clone, Copy, PartialEq)]
pub struct PastResponses {
    rows: Signal<(String, Vec<HistoryRow>)>,
    picked: Signal<Option<Picked>>,
}

impl PastResponses {
    fn rows_for(&self, node_id: &str) -> Vec<HistoryRow> {
        let rows = self.rows.read();
        if rows.0 == node_id { rows.1.clone() } else { Vec::new() }
    }

    /// The older entry to show in place of the live run `live`, if one is picked and still kept.
    pub fn shown(&self, node_id: &str, live: Option<&str>) -> Option<HistoryEntry> {
        let picked = self.picked.read();
        let picked = picked
            .as_ref()
            .filter(|picked| picked.node_id == node_id && picked.over.as_deref() == live)?;
        let kept = self.rows_for(node_id).iter().any(|row| row.id == picked.entry.row.id);
        kept.then(|| picked.entry.clone())
    }

    pub fn any(&self, node_id: &str) -> bool {
        let rows = self.rows.read();
        rows.0 == node_id && !rows.1.is_empty()
    }
}

/// The request's past responses, read again whenever its history changes.
pub fn use_past_responses(node_id: &str) -> PastResponses {
    let workspace = use_context::<WorkspaceStore>();
    let feed = use_context::<HistoryFeed>();
    let mut rows = use_signal(|| (String::new(), Vec::new()));
    let picked = use_signal(|| None::<Picked>);
    let mut asked = use_signal(|| 0_u32);
    let node_id = node_id.to_owned();
    use_effect(use_reactive!(|node_id| {
        let root = workspace.root.read().clone();
        let _changes = (feed.changes)();
        let Some(root) = root else {
            rows.set((node_id, Vec::new()));
            return;
        };
        let mine = *asked.peek() + 1;
        asked.set(mine);
        spawn(async move {
            let query = HistoryQuery {
                root,
                node_id: Some(node_id.clone()),
                requests_only: true,
                ..HistoryQuery::default()
            };
            let answer = bridge::history_list(&query).await;
            if *asked.peek() != mine {
                return;
            }
            match answer {
                Ok(list) => rows.set((node_id, list)),
                Err(error) => {
                    web_sys::console::warn_1(&format!("past responses not read: {}", error.message).into());
                    rows.set((node_id, Vec::new()));
                }
            }
        });
    }));
    PastResponses { rows, picked }
}

/// The chip naming the response showing, its list of the others, and the way back to the live one
/// while an older one shows.
#[component]
pub fn PastPicker(node_id: String, live: Option<String>, past: PastResponses) -> Element {
    let mut session = use_context::<SessionStore>();
    let mut menu = use_signal(|| None::<Anchor>);
    let rows = past.rows_for(&node_id);
    let shown = past.shown(&node_id, live.as_deref()).map(|entry| entry.row.id);
    let Some((named, position)) = chip_row(&rows, shown) else {
        return VNode::empty();
    };
    let time = clock(named.at);
    let count = pick_position(position, rows.len());
    let time_class = if shown.is_some() {
        CHIP_PICKED_TIME_CLASS
    } else {
        CHIP_TIME_CLASS
    };
    let named_id = named.id;
    let mixed = senders_mixed(&rows);
    let clocks = pick_clocks(&rows, clock);
    let mut entries: Vec<Entry<Pick>> = vec![Entry::label(pick_heading(&named.name, rows.len()))];
    entries.extend(rows.iter().zip(clocks).map(|(row, time)| {
        let duration = row.duration_ms.map(format_duration).unwrap_or_default();
        let icon = rsx! {
            span { class: PICK_TIME_CLASS, "{time}" }
            span { class: PICK_TAG_CLASS, {row_tag(row)} }
            span { class: PICK_DURATION_CLASS, "{duration}" }
        };
        let who = if mixed {
            sender_label(&row_sender(row))
        } else {
            String::new()
        };
        Entry::item(who, icon, Pick::Entry(row.id)).checked(row.id == named_id)
    }));
    entries.push(Entry::Separator);
    entries.push(Entry::item(
        OPEN_IN_HISTORY,
        glyph(icons::HISTORY, ICON_SIZE, "text-glyph"),
        Pick::Open,
    ));
    let mut picked = past.picked;
    rsx! {
        if shown.is_some() {
            Button {
                id: "response-latest",
                variant: Variant::Quiet,
                tier: Tier::Chrome,
                onclick: move |_| picked.set(None),
                "{BACK_TO_LATEST}"
            }
        }
        button {
            id: CHIP_ID,
            class: CHIP_CLASS,
            r#type: "button",
            title: "Earlier responses",
            aria_haspopup: "menu",
            "aria-expanded": "{menu.read().is_some()}",
            onclick: move |_| menu.set(Anchor::below_element(CHIP_SELECTOR, Align::End)),
            {glyph(icons::HISTORY, ICON_SIZE, "text-glyph")}
            span { class: time_class, "{time}" }
            span { class: "text-ink-dim", "· {count}" }
            {glyph(icons::PICKER, CARET_SIZE, "text-glyph")}
        }
        // A list, so each opening mounts afresh and takes focus.
        for anchor in menu() {
            ContextMenu {
                key: "{anchor.rect.left}-{anchor.rect.top}",
                anchor,
                entries: entries.clone(),
                on_pick: {
                    let node_id = node_id.clone();
                    let live = live.clone();
                    move |pick: Pick| match pick {
                        Pick::Entry(id) => {
                            let node_id = node_id.clone();
                            let over = live.clone();
                            spawn(async move {
                                match bridge::history_entry(id).await {
                                    Ok(Some(entry)) => picked.set(Some(Picked { node_id, over, entry })),
                                    Ok(None) => {}
                                    Err(error) => session.fail(error),
                                }
                            });
                        }
                        Pick::Open => session.overlay.set(Some(Overlay::History { focus: Some(named_id) })),
                    }
                },
                on_dismiss: move |()| menu.set(None),
            }
        }
    }
}
