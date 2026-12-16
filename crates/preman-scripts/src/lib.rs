//! Rust port of `packages/core/src/scripts/`: the pm script sandbox on rquickjs (ADR-009).
//!
//! - [`sandbox`]: `runScript` as [`Sandbox::run`], with the pm shim of `js/pm.ts`.
//! - [`live`]: `PropertyList`, `Url`, `LiveBody` and the live request a script edits.
//! - [`send`]: `pm.sendRequest` up to the wire, and the [`send::HttpPort`] seam `http/` fills.
//! - [`mock`]: a code mock's long-lived realm, with the Node facade of `js/mock.ts` (record 125).
//! - [`modules`]: what `require` may load, bundled by `js/build.ts`.
//! - [`chain`]: `resolveScriptChain`, which declared scripts a request runs.
//! - [`tests`]: `TestResult` and `countTests`.
//! - [`faker`]: `{{$random...}}` values from the bundled faker, as a `DynamicSource`.

pub mod chain;
pub mod expression;
pub mod faker;
pub mod live;
pub mod mock;
pub mod modules;
pub mod sandbox;
pub mod send;
pub mod tests;

pub use chain::{GroupKind, ScriptLevel, ScriptOrigin};
pub use sandbox::{
    ConsoleLine, DEFAULT_TIMEOUT_MS, ReadCounts, Sandbox, ScriptObserver, ScriptOutcome,
    ScriptResponse, ScriptRun, SideRequestRecord,
};
pub use tests::{TestResult, TestStatus};
