//! What preman asks of the `yaml` package and of zod, for the Rust ports (ADR-013).
//!
//! - [`parse`]: a document as `toJS()` gives it, with each node's place in the source.
//! - [`edit`]: an edit spliced into the source, the rest left byte for byte.
//! - [`emit`]: values written as `stringify(value, { lineWidth: 0 })` writes them.
//! - [`check`]: zod's checks and messages for the schemas preman declares.

#![forbid(unsafe_code)]

pub mod check;
pub mod edit;
pub mod edit_in;
pub mod emit;
pub mod parse;
pub mod value;

pub use value::{Map, Other, Value};
