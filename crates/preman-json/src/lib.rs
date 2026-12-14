//! The Rust port of `packages/core/src/json/`: removing comments from a document that is about to
//! be parsed as JSON, and pointing at the line a parse error names.
//!
//! The comments are masked, not deleted (decisions 023 and 047), so an offset into the masked text
//! is an offset into the author's text. [`utf16`] holds the JavaScript string indexing the walk
//! needs.

pub mod comments;
pub mod position;
pub mod templates;
pub mod utf16;

pub use comments::{comment_spans, mask_comments, offending_line};
pub use position::{TextPosition, position_at};
pub use templates::{TemplateMask, mask_templates};
