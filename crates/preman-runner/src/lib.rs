//! The runner and the run side of `api/` (`runner.ts`, `api/run.ts`, `api/events.ts`,
//! `api/bodies.ts`): resolve a selection, run it, and report outcomes, warnings and events.
//!
//! The front ends call [`run_selection`] with [`RunSelectionArgs`] and [`RunPorts`]: a
//! [`SelectionPort`] for ambiguity, a [`RunEventSink`] for the live event stream, a
//! [`BodyStore`] that keeps response bodies behind handles, and an [`AbortSignal`] to cancel.
//! Events are `preman-protocol`'s own [`RunEvent`] type, so the desktop engine forwards them as
//! they are.

pub mod bodies;
mod emit;
pub mod events;
mod faker;
mod grpc;
mod http;
pub mod outcome;
pub mod run;
pub mod runner;
mod scripts;

pub use bodies::BodyStore;
pub use events::{RunEvent, RunEventSink};
pub use faker::SharedFaker;
pub use outcome::{
    BailReason, ErrorInfo, GroupRunItem, GroupRunOutcome, GrpcRunOutcome, HttpRunOutcome,
    ItemStatus, RunOutcome, RunReport,
};
pub use preman_api::select::{FAIL_ON_AMBIGUITY, FailOnAmbiguity, SelectionPort};
pub use preman_api::selection::EnvironmentChoice;
pub use preman_http::port::transport::AbortSignal;
pub use run::{RunPorts, RunSelectionArgs, RunSelectionResult, RunThread, run_selection};
