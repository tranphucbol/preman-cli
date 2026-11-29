//! The Rust port of `packages/core/src/http/` (`core::http` in the glossary).
//!
//! [`request`] builds a request from a parsed `http-request`, [`invoke`] sends it (one exchange,
//! redirects included, over [`transport`] and the keep-alive [`pool`]), and [`engine`] lends both
//! to `pm.sendRequest` and `pm.cookies`. The rest are the TypeScript modules they call: [`auth`],
//! [`body`], [`cookies`], [`headers`], [`query`], [`sse`] and [`target`].
//!
//! `cases.jsonl` holds the original's recorded results; `tests/golden.rs` replays them.

pub mod auth;
pub mod body;
pub mod cookies;
pub mod date;
pub mod engine;
pub mod headers;
pub mod invoke;
pub mod js;
pub mod json;
pub mod pool;
pub mod query;
pub mod request;
pub mod sse;
pub mod target;
pub mod transport;
