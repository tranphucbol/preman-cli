//! The plain Rust entry the runner (wave 5) calls: a resolved call sent over an injectable
//! channel cache ([`crate::client`] holds the client itself).

use std::sync::Arc;

use crate::client::{
    ChannelCache, FreshChannels, GrpcStreamSink, InvokeOptions, InvokeResult, StreamOptions,
    StreamResult, invoke_stream, invoke_unary,
};
use preman_http::transport::AbortSignal;
use preman_tls::certs::TlsCertOptions;

use super::call::ResolvedGrpcCall;

/// Sends resolved calls; clones share the cache.
#[derive(Clone)]
pub struct GrpcEngine {
    channels: Arc<dyn ChannelCache>,
}

impl Default for GrpcEngine {
    fn default() -> Self {
        Self::new(Arc::new(FreshChannels))
    }
}

impl GrpcEngine {
    pub fn new(channels: Arc<dyn ChannelCache>) -> Self {
        Self { channels }
    }

    /// `invokeUnary`.
    pub async fn invoke_unary(&self, options: InvokeOptions<'_>) -> Result<InvokeResult, String> {
        invoke_unary(options, self.channels.as_ref()).await
    }

    /// A streaming call over the same channels.
    pub async fn invoke_stream(
        &self,
        options: StreamOptions<'_>,
        sink: &mut dyn GrpcStreamSink,
    ) -> Result<StreamResult, String> {
        invoke_stream(options, sink, self.channels.as_ref()).await
    }

    /// A call `resolve_grpc_call` resolved, sent as the runner sends it.
    pub async fn send(
        &self,
        call: &ResolvedGrpcCall,
        timeout_ms: u64,
        tls_certs: &TlsCertOptions,
        signal: Option<&AbortSignal>,
    ) -> Result<InvokeResult, String> {
        self.invoke_unary(InvokeOptions {
            authority: &call.target.authority,
            tls: call.target.tls,
            method: &call.method.definition,
            message: &call.message,
            metadata: &call.metadata,
            timeout_ms,
            tls_certs,
            signal,
        })
        .await
    }
}
