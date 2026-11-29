//! The read side of `packages/core/src/api/` and the desktop engine host built on it.
//!
//! - [`catalog`]: the tree as the sidebar renders it, built whole or refreshed from a batch.
//! - [`mutate`]: field edits, raw text, and every tree change, spliced and validated.
//! - [`variables`]: the scope chain behind a token, its two writes, and the preview.
//! - [`grep`], [`git`], [`watch`]: search, the git overlay, and external changes.
//! - [`lint`], [`specs`], [`inspect`], [`environments`]: what the CLI `lint`, `protos`, `list`
//!   and `env` commands read and write.
//! - [`protos`]: the method index and request skeletons over the declared specs.
//! - [`import`]: a pasted `curl` or `grpcurl`, planned as a request file, then written.
//! - [`command`]: a request copied back out as a `curl` or `grpcurl` command, scripts unrun.
//! - [`migrate`]: a Postman cloud workspace fetched through Desktop's proxy and written out.
//! - [`select`], [`selection`]: the [`select::SelectionPort`] and picking the request and
//!   environment a run or a copy needs.
//! - [`host`]: one workspace's engine, answering the window and pushing what it must follow.

pub mod catalog;
pub mod command;
pub mod environments;
mod fs;
pub mod git;
pub mod grep;
pub mod host;
pub mod import;
pub mod inspect;
pub mod lint;
pub mod migrate;
pub mod mutate;
pub mod protos;
pub mod select;
pub mod selection;
pub mod specs;
pub mod variables;
pub mod watch;

pub use core_errors_rs::PremanError;
pub use core_yaml_rs::Value;
pub use core_yaml_rs::edit_in::Step;
