//! The mock recorder (record 122): a front end hands it each call its listener captured, as it
//! hands [`History::observe`] a run's events, so `preman-mock` never knows history exists. A call
//! is written whole as it arrives; there is nothing to assemble.

use preman_mock::CapturedCall;

use super::{History, Job, mock_db};
use crate::model::{MockCallQuery, MockCallRecord, MockCallRow};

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
}
