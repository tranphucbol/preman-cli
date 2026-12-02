//! protobufjs 7 and `@grpc/proto-loader` as preman's gRPC calls use them, on protox
//! descriptors: loading, the plain-object conversion both ways, and the JSON text around it.

#![forbid(unsafe_code)]

pub mod base64;
pub mod decode;
pub mod encode;
pub mod json;
pub mod jsval;
pub mod load_error;
pub mod long;
pub mod lookup;
pub mod schema;

pub use decode::deserialize;
pub use encode::serialize;
pub use load_error::ProtoLoadError;
pub use schema::{Method, Schema, load_descriptor_set, load_proto_file};
