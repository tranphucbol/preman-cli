//! Request history (record 095) as the window reads it. `preman-history` owns the types, so the
//! command line writes the same entries the shell does; the engine knows nothing of either.

pub use preman_history::model::*;

/// The shell's word to the window that a workspace's history changed; the payload is its root.
pub const HISTORY_EVENT: &str = "history-changed";
