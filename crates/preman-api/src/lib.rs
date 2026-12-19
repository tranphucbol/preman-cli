//! The read side of `packages/core/src/api/` and the desktop engine host built on it.
//!
//! - [`catalog`]: the tree as the sidebar renders it, built whole or refreshed from a batch.
//! - [`mutate`]: field edits, raw text, and every tree change, spliced and validated.
//! - [`variables`]: the scope chain behind a token, its two writes, and the preview.
//! - [`grep`], [`git`], [`watch`]: search, the git overlay, and external changes.
//! - [`lint`], [`specs`], [`inspect`], [`environments`]: what the CLI `lint`, `protos`, `list`
//!   and `env` commands read and write.
//! - [`include_dirs`]: the import roots a workspace declares in `.postman/preman.yaml`.
//! - [`spec_check`]: `preman protos --check`, every declared proto compiled the way Send would.
//! - [`protos`]: the method index and request skeletons over the declared specs.
//! - [`import`]: a pasted `curl` or `grpcurl`, planned as a request file, then written.
//! - [`command`]: a request copied back out as a `curl` or `grpcurl` command, scripts unrun.
//! - [`migrate`]: a Postman cloud workspace fetched through Desktop's proxy and written out.
//! - [`mock`]: the mock server's routes from a workspace's saved examples.
//! - [`code_mocks`]: Postman 12's code mocks, which one a name means, and what needs Node.
//! - [`code_mock_files`]: the writes a person asks of a code mock: a script, a mock, a scenario.
//! - [`select`], [`selection`]: the [`select::SelectionPort`] and picking the request and
//!   environment a run or a copy needs.
//! - [`host`]: one workspace's engine, answering the window and pushing what it must follow.

pub mod catalog;
pub mod code_mock_files;
pub mod code_mocks;
pub mod command;
pub mod connections;
pub mod environments;
pub mod flow_file;
pub mod flow_settings;
pub mod flow_tree;
mod fs;
pub mod git;
pub mod grep;
pub mod host;
pub mod import;
pub mod include_dirs;
pub mod inspect;
pub mod lint;
pub mod migrate;
pub mod mock;
pub mod mutate;
pub mod proto_health;
pub mod protos;
pub mod select;
pub mod selection;
pub mod spec_check;
pub mod specs;
pub mod sql;
pub mod text_check;
pub mod variables;
pub mod watch;

pub use preman_errors::PremanError;
pub use preman_yaml::Value;
pub use preman_yaml::edit_in::Step;
pub use text_check::{TextFinding, TextKind, check_text};
