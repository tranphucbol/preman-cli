//! The window's side of the window tools (record 099): a tool's request goes to the page on
//! [`MCP_UI_EVENT`] with an id, and the page's answer comes back through `mcp_ui_answer`. A page
//! that does not answer in time is a refusal, never a hung tool call.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError, mpsc};
use std::time::Duration;

use protocol::mcp::{MCP_UI_EVENT, McpUiAnswer, McpUiCall, McpUiRequest};
use tauri::{AppHandle, Emitter};

/// How long a tool waits for the page. A reveal or a tab switch takes a frame; a save takes a
/// disk write. Five seconds is a page that is gone, not a slow one.
pub const UI_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct UiReplies {
    next: AtomicU64,
    pending: Mutex<HashMap<u64, mpsc::SyncSender<McpUiAnswer>>>,
}

impl UiReplies {
    /// Sends `request` to the page and waits for its answer; `None` when it did not answer in
    /// time. Blocks: called from a tool's blocking task.
    pub fn ask(&self, app: &AppHandle, request: McpUiRequest) -> Option<McpUiAnswer> {
        let request_id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let (sender, receiver) = mpsc::sync_channel(1);
        self.lock().insert(request_id, sender);
        let sent = app.emit(MCP_UI_EVENT, McpUiCall { request_id, request }).is_ok();
        let answer = if sent {
            receiver.recv_timeout(UI_TIMEOUT).ok()
        } else {
            None
        };
        self.lock().remove(&request_id);
        answer
    }

    /// The page's answer; one for a request no longer waited on is dropped.
    pub fn answer(&self, request_id: u64, answer: McpUiAnswer) {
        if let Some(sender) = self.lock().remove(&request_id) {
            let _ = sender.try_send(answer);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<u64, mpsc::SyncSender<McpUiAnswer>>> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
