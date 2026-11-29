//! What `tls/certs.ts` hands a transport, for the Rust transports: [`certs`] resolves the
//! `--ssl-*` layers into typed options through core-tls-rs's recorded `resolve`, and [`config`]
//! turns them into one rustls client config (`secureContextOptions`, `httpsRequestOptions`, and the
//! builder `grpcChannelCredentials` will use).
//!
//! A plain crate (ADR-028): it ports no bridged function of its own, so its proof is cargo tests
//! here and the TLS integration tests in core-http-rs.

pub mod certs;
pub mod config;
