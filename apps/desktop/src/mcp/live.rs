//! The calls agents are making and have just made, kept in memory for the window's chip and its
//! Agents section (record 098). The history keeps the long record (record 095); this is what the
//! window shows now, so it holds no more than a screen's worth and is gone when the app quits.

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

use protocol::mcp::{McpCall, McpOutcome};

/// Finished calls kept: more than the Agents section shows for a handful of agents.
pub const KEPT_CALLS: usize = 200;

#[derive(Default)]
pub struct Live {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    next: u64,
    running: Vec<McpCall>,
    finished: VecDeque<McpCall>,
}

impl Live {
    /// A call starts; answers its id for [`Live::end`].
    pub fn begin(
        &self,
        client: Option<String>,
        tool: &str,
        root: Option<String>,
        target: Option<String>,
        at: u64,
    ) -> u64 {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.next += 1;
        let id = inner.next;
        inner.running.push(McpCall {
            id,
            client,
            tool: tool.to_owned(),
            root,
            target,
            at,
            outcome: None,
            duration_ms: None,
        });
        id
    }

    pub fn end(&self, id: u64, outcome: McpOutcome, duration_ms: u64) {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(index) = inner.running.iter().position(|call| call.id == id) else {
            return;
        };
        let mut call = inner.running.remove(index);
        call.outcome = Some(outcome);
        call.duration_ms = Some(duration_ms);
        inner.finished.push_front(call);
        inner.finished.truncate(KEPT_CALLS);
    }

    /// Running calls first, newest first, then the finished ones, newest first.
    pub fn calls(&self) -> Vec<McpCall> {
        let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner
            .running
            .iter()
            .rev()
            .chain(inner.finished.iter())
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_a_call_when_begun_and_ended_then_it_moves_from_running_to_finished() {
        let live = Live::default();
        let id = live.begin(
            Some("claude-code".into()),
            "run",
            Some("/ws".into()),
            Some("Echo".into()),
            1,
        );
        let calls = live.calls();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].running());
        live.end(id, McpOutcome::Ok, 12);
        let calls = live.calls();
        assert_eq!(calls[0].outcome, Some(McpOutcome::Ok));
        assert_eq!(calls[0].duration_ms, Some(12));
    }

    #[test]
    fn given_more_finished_calls_than_kept_when_listed_then_the_oldest_are_dropped() {
        let live = Live::default();
        for at in 0..(KEPT_CALLS as u64 + 5) {
            let id = live.begin(None, "read_request", None, None, at);
            live.end(id, McpOutcome::Ok, 0);
        }
        let calls = live.calls();
        assert_eq!(calls.len(), KEPT_CALLS);
        assert_eq!(calls[0].at, KEPT_CALLS as u64 + 4);
    }

    #[test]
    fn given_a_running_and_a_finished_call_when_listed_then_the_running_one_is_first() {
        let live = Live::default();
        let first = live.begin(None, "run", None, None, 1);
        live.end(first, McpOutcome::Refused, 3);
        live.begin(None, "wait_run", None, None, 2);
        let calls = live.calls();
        assert_eq!(calls[0].tool, "wait_run");
        assert_eq!(calls[1].tool, "run");
    }
}
