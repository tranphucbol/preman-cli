//! The runner and the run side of `api/` (`runner.ts`, `api/run.ts`, `api/events.ts`,
//! `api/bodies.ts`): resolve a selection, run it, and report outcomes, warnings and events.
//!
//! The front ends call [`run_selection`] with [`RunSelectionArgs`] and [`RunPorts`]: a
//! [`SelectionPort`] for ambiguity, a [`RunEventSink`] for the live event stream, a
//! [`BodyStore`] that keeps response bodies behind handles, and an [`AbortSignal`] to cancel.
//! Events are [`wire::RunEvent`], the type `preman-protocol` re-exports, so the desktop engine
//! forwards them as they are and the engine depends on no front end.
//!
//! Only [`wire`] builds without the default `engine` feature: the event types alone, for the page.

#[cfg(feature = "engine")]
pub mod bodies;
#[cfg(feature = "engine")]
mod emit;
#[cfg(feature = "engine")]
pub mod events;
#[cfg(feature = "engine")]
mod faker;
#[cfg(feature = "engine")]
mod grpc;
#[cfg(feature = "engine")]
mod grpc_stream;
#[cfg(feature = "engine")]
mod http;
#[cfg(feature = "engine")]
mod kafka;
#[cfg(feature = "engine")]
mod kafka_read;
#[cfg(feature = "engine")]
pub mod outcome;
#[cfg(feature = "engine")]
pub mod run;
#[cfg(feature = "engine")]
pub mod runner;
#[cfg(feature = "engine")]
pub mod schema_override;
#[cfg(feature = "engine")]
mod scripts;
#[cfg(feature = "engine")]
mod sql;
pub mod wire;

#[cfg(feature = "engine")]
pub use bodies::{BodyStore, KAFKA_ROWS_PAGE};
#[cfg(feature = "engine")]
pub use events::{RunEvent, RunEventSink};
#[cfg(feature = "engine")]
pub use faker::SharedFaker;
#[cfg(feature = "engine")]
pub use grpc_stream::{StreamMessage, StreamPort};
#[cfg(feature = "engine")]
pub use outcome::{
    BailReason, ErrorInfo, GroupRunItem, GroupRunOutcome, GrpcCallHeading, GrpcRunOutcome,
    GrpcStreamOutcome, HttpRunOutcome, ItemStatus, RunOutcome, RunReport, SqlRunOutcome,
};
#[cfg(feature = "engine")]
pub use preman_api::select::{FAIL_ON_AMBIGUITY, FailOnAmbiguity, SelectionPort};
#[cfg(feature = "engine")]
pub use preman_api::selection::EnvironmentChoice;
#[cfg(feature = "engine")]
pub use preman_grpc::client::StreamDeadline;
#[cfg(feature = "engine")]
pub use preman_grpc::reflection::ReflectionCache;
#[cfg(feature = "engine")]
pub use preman_http::transport::AbortSignal;
#[cfg(feature = "engine")]
pub use run::{
    RunDraft, RunPorts, RunSelectionArgs, RunSelectionResult, RunThread, ServerReflection,
    SqlWrites, kafka_topics, reflect_methods, reflected_message_shape, reflected_message_skeleton,
    run_selection,
};
#[cfg(feature = "engine")]
pub use schema_override::SchemaOverride;
