//! The Rust port of `packages/core/src/postman/` (`core::postman` in the glossary): migrating a
//! Postman cloud workspace into files.
//!
//! [`fetch`] reads a cloud workspace through [`proxy`] with the token [`session`] harvests from
//! the Postman Desktop data [`app_data`] locates, [`convert`] plans the files and [`write`] puts
//! them on disk. [`progress`] reports each phase; [`web`] and [`ws`] are the HTTP and WebSocket
//! clients underneath.

pub mod app_data;
pub mod convert;
pub mod fetch;
pub mod model;
pub mod progress;
pub mod proxy;
pub mod session;
pub mod web;
pub mod write;
pub mod ws;
