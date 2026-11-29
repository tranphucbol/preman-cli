//! The Rust port of `packages/core/src/import/` (`core::import` in the glossary): [`shell`]
//! splits a pasted command line into words, and [`curl`] and [`grpcurl`] read those words as the
//! fields of a request, naming what they drop as a [`plan::DroppedFlag`].
//!
//! `cases.jsonl` holds the original's recorded results; `tests/golden.rs` replays them, and
//! `tests/errors.rs` the failures' details and exit codes.

pub mod curl;
pub mod grpcurl;
pub mod plan;
pub mod shell;
pub mod text;
