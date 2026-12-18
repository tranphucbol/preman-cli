//! The Rust port of `packages/core/src/grpc/` (`core::grpc` in the glossary).
//!
//! [`call`] resolves a request (its [`target`], [`schema`] method, [`message`] body and
//! [`auth`] metadata), and [`engine`] sends it over an injectable channel cache through
//! [`client`], `invokeUnary` and the grpc-js behaviour it relies on. The protobufjs half (loading
//! `.proto` files and descriptors, JSON conversion both ways) is preman-protobuf.
//!
//! `cases.jsonl` holds the original's recorded results; `tests/golden.rs` replays them.

pub mod auth;
pub mod call;
pub mod client;
pub mod engine;
pub mod message;
pub mod reflection;
pub mod schema;
pub mod target;
