//! The Rust port of `packages/core/src/auth/` (`core::auth` in the glossary): [`credentials`]
//! renders a resolved `auth` block into the header or query param a request carries.
//!
//! `cases.jsonl` holds the original's recorded results; `tests/golden.rs` replays them.

pub mod credentials;
