//! The Rust port of `packages/core/src/tls/`: the `--ssl-*` certificate options from where the
//! user spelled them to the TLS stack.
//!
//! - [`resolve`] is the recorded half of `certs.ts` over JS-shaped values: the layering, the blame
//!   messages, and OpenSSL's accept/reject rules for PEM material, parsed with the RustCrypto
//!   crates.
//! - [`certs`] is its typed API: what the workspace, the runner and the transports hold.
//! - [`config`] turns resolved material into the one rustls client config the HTTP and gRPC
//!   transports share (`secureContextOptions`, `httpsRequestOptions`, ADR-011).

pub mod certs;
pub mod config;
mod js;
pub mod resolve;
