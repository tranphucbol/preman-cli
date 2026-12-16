//! The mock recorder (record 122): a front end hands it each call its listener captured, as it
//! hands [`History::observe`] a run's events, so `preman-mock` never knows history exists. A call
//! is written whole as it arrives; there is nothing to assemble.
//!
//! A code mock's `pm.state` changes come the same way and are written behind the call that made
//! them (record 125). They follow history's switch: with history off, a mock's state lives only
//! while it runs.

use preman_mock::CapturedCall;

use super::{History, Job, mock_db};
use crate::model::{MockCallQuery, MockCallRecord, MockCallRow, MockStateChange, MockStateRow};

impl History {
    /// One call the listener run `session` captured in `root`.
    pub fn observe_mock(&self, root: &str, session: &str, call: &CapturedCall) {
        if self.enabled() {
            self.send(Job::Mock {
                root: root.to_owned(),
                session: session.to_owned(),
                via: self.origin.via,
                call: Box::new(call.clone()),
            });
        }
    }

    pub fn mock_calls(&self, query: &MockCallQuery) -> Result<Vec<MockCallRow>, String> {
        self.read(|connection| mock_db::list(connection, query))
    }

    pub fn mock_call(&self, id: i64) -> Result<Option<MockCallRecord>, String> {
        self.read(|connection| mock_db::record(connection, id))
    }

    /// Answers how many calls went.
    pub fn clear_mock_calls(&self, root: &str) -> Result<usize, String> {
        self.read(|connection| mock_db::clear(connection, Some(root)))
    }

    /// One change a code mock in `root` made to its state.
    pub fn observe_mock_state(&self, root: &str, change: &MockStateChange) {
        if self.enabled() {
            self.send(Job::MockState {
                root: root.to_owned(),
                change: Box::new(change.clone()),
            });
        }
    }

    /// The state a code mock left, every session's or one's; what it starts from next time.
    pub fn mock_state(
        &self,
        root: &str,
        mock: &str,
        session: Option<&str>,
    ) -> Result<Vec<MockStateRow>, String> {
        self.read(|connection| mock_db::state(connection, root, mock, session))
    }

    /// Removes one key, a session's keys, or all of a mock's state; answers how many went.
    pub fn delete_mock_state(
        &self,
        root: &str,
        mock: &str,
        session: Option<&str>,
        key: Option<&str>,
    ) -> Result<usize, String> {
        self.read(|connection| mock_db::delete_state(connection, root, mock, session, key))
    }
}
