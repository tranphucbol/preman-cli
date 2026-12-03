//! Request history (record 095): every request preman sent, from the app's window, an agent's MCP
//! call or the command line, kept with what came back in one SQLite file in the profile.
//!
//! `model` is what a front end reads and is always built; `store` is the file and the recorder
//! that fills it from a run's events, so no engine crate knows history exists.

pub mod model;
#[cfg(feature = "store")]
pub mod store;

pub use model::*;
#[cfg(feature = "store")]
pub use store::{HISTORY_FILE, History, Origin, Ports, profile_dir};
