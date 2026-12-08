//! Flows: Postman's `.flow` files, read, edited and run by preman (plan 034).
//!
//! Without the default `engine` feature this is only the data a front end shows: the kind
//! descriptors ([`kind`]) and the run's events ([`wire`]), which `preman-protocol` carries to the
//! page.

pub mod kind;
pub mod log;
pub mod wire;

#[cfg(feature = "engine")]
pub mod edit;
#[cfg(feature = "engine")]
pub mod engine;
#[cfg(feature = "engine")]
pub mod file;
#[cfg(feature = "engine")]
pub mod nodes;
#[cfg(feature = "engine")]
pub mod path;
#[cfg(feature = "engine")]
pub mod splice;

#[cfg(feature = "engine")]
pub use edit::apply_edits;
#[cfg(feature = "engine")]
pub use engine::{
    Compiled, FlowEventSink, FlowOutcome, FlowPorts, FlowRunArgs, NodeCtx, NodeError, Resource,
    compile, flow_defaults, inspect, run_flow, scripts_write,
};
#[cfg(feature = "engine")]
pub use file::{RawFlow, read_flow};
#[cfg(feature = "engine")]
pub use nodes::validate::schema_from_example;
#[cfg(feature = "engine")]
pub use nodes::{KINDS, kinds};
