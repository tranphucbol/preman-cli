//! The gRPC client half of the `packages/core/src/grpc/` port: `invokeUnary` (invoke.ts) and the
//! grpc-js 1.14.4 behaviour it leans on (status mapping, metadata rules, the HTTP/2 exchange, the
//! proxy and TLS connection). [`crate::call`] resolves a request and [`crate::engine`] calls this.

pub mod cache;
pub mod invoke;
pub mod status;
pub mod transport;

pub use cache::{ChannelCache, FreshChannels, SharedChannels};
pub use invoke::{InvokeOptions, InvokeResult, invoke_unary};
