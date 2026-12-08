//! A packet's whole value, read once for every panel that shows it: from the body store while it
//! holds the packet, else from the run's history, else the preview with a note. A body handle is
//! only ever a key to read by.

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use protocol::flow::PacketRef;
use protocol::{BodyWindow, EngineCall};

use crate::bridge;
use crate::flow_canvas::{JsonNode, UsedField};
use crate::model::flow::packet::{Kept, Shown, shown, wanted};
use crate::model::flow::run::Run;
use crate::session::SessionStore;
use crate::workspace::WorkspaceStore;

/// The most of one packet the page reads: a JSON tree shows a few hundred keys a level, so more
/// than this would only be held, never seen.
const READ_LIMIT: u64 = 4 * 1024 * 1024;

/// `packet` of `run` as far as the page has it, asking for the rest the first time. Reading
/// subscribes the caller, so it repaints when the rest comes.
pub fn packet_shown(session: SessionStore, workspace: WorkspaceStore, run: &Run, packet: &PacketRef) -> Shown {
    if !wanted(packet) {
        return shown(packet, None);
    }
    if let Some(kept) = run.kept.get(&packet.id) {
        return shown(packet, Some(&Kept::of(kept)));
    }
    let key = (run.id.clone(), packet.id);
    let kept = session.flow_packets.read().get(&key).cloned();
    if kept.is_none() {
        ask(session, workspace, run, packet);
    }
    shown(packet, kept.as_ref())
}

/// Reads the rest of `packet` in a task: painting may not write the cache, and a panel that asks
/// can be gone before the answer comes. Two asks before the first task runs make one read: the
/// first marks it loading, the second finds the mark.
fn ask(mut session: SessionStore, workspace: WorkspaceStore, run: &Run, packet: &PacketRef) {
    let key = (run.id.clone(), packet.id);
    // A run read from history names handles of a launch long gone: only its history has it.
    let handle = run.history.is_none().then(|| packet.body_handle.clone()).flatten();
    let reference = run.history.map_or_else(|| run.id.clone(), |id| id.to_string());
    let root = workspace.root.peek().clone().unwrap_or_default();
    let (id, bytes) = (packet.id, packet.bytes);
    spawn_forever(async move {
        let Ok(mut cache) = session.flow_packets.try_write() else {
            return;
        };
        if cache.contains_key(&key) {
            return;
        }
        cache.insert(key.clone(), Kept::Loading);
        drop(cache);
        let kept = read(handle, bytes, &root, &reference, id).await;
        if let Ok(mut cache) = session.flow_packets.try_write() {
            cache.insert(key, kept);
        }
    });
}

async fn read(handle: Option<String>, bytes: u64, root: &str, reference: &str, id: u64) -> Kept {
    if let Some(handle) = handle {
        let call = EngineCall::BodyWindow {
            handle,
            offset: 0,
            length: Some(bytes.min(READ_LIMIT)),
        };
        if let Ok(window) = bridge::engine::<BodyWindow>(call).await {
            return Kept::read(window.text, !window.eof);
        }
    }
    match bridge::flow_run_packet(root, reference, id).await {
        Ok(Some(packet)) => Kept::of(&packet),
        _ => Kept::Gone,
    }
}

/// A packet as a JSON tree, or as the text it is when that is all the page has, with a line
/// under it when what shows is not all of it. Its text selects and copies: the page's body
/// selects nothing unless asked, and a value is what a reader most wants to take away.
#[component]
pub fn PacketValue(
    shown: Shown,
    /// When set, every field of the tree offers itself to other blocks.
    #[props(default)]
    on_use: Option<EventHandler<UsedField>>,
) -> Element {
    let value = shown.json();
    rsx! {
        div { class: "select-text", "data-packet-value": "true",
            if shown.value.is_some() {
                JsonNode { name: None, value, depth: 0, on_use }
            } else {
                pre { class: "font-mono text-2xs break-words whitespace-pre-wrap text-ink-dim", "data-packet-text": "true",
                    "{shown.text}"
                }
            }
            if let Some(note) = shown.note.as_ref() {
                p { class: "pt-1 text-2xs text-ink-faint", "data-packet-note": "true", "{note}" }
            }
        }
    }
}
