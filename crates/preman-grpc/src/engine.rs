//! The plain Rust entry the runner (wave 5) calls: a resolved call sent over an injectable
//! channel cache ([`crate::client`] holds the client itself).

use std::sync::Arc;

use crate::client::{
    ChannelCache, FreshChannels, GrpcStreamSink, InvokeOptions, InvokeResult, StreamOptions,
    StreamResult, invoke_stream, invoke_unary,
};
use preman_http::transport::AbortSignal;
use preman_protobuf::Schema;
use preman_tls::certs::TlsCertOptions;

use super::call::ResolvedGrpcCall;
use super::reflection::{ReflectError, ReflectOptions, ReflectionCache, list_services};

/// Sends resolved calls; clones share the caches.
#[derive(Clone)]
pub struct GrpcEngine {
    channels: Arc<dyn ChannelCache>,
    reflections: Arc<ReflectionCache>,
}

impl Default for GrpcEngine {
    fn default() -> Self {
        Self::new(Arc::new(FreshChannels))
    }
}

impl GrpcEngine {
    pub fn new(channels: Arc<dyn ChannelCache>) -> Self {
        Self {
            channels,
            reflections: Arc::default(),
        }
    }

    /// The same engine keeping reflected schemas in `reflections`, shared with whoever else
    /// holds it.
    #[must_use]
    pub fn with_reflections(mut self, reflections: Arc<ReflectionCache>) -> Self {
        self.reflections = reflections;
        self
    }

    /// The schema of `service` as the server reflects it, asked once per target and metadata.
    pub async fn reflect(
        &self,
        options: ReflectOptions<'_>,
        service: &str,
    ) -> Result<Arc<Schema>, ReflectError> {
        self.reflections
            .reflect(options, service, self.channels.as_ref())
            .await
    }

    /// Every service the server reflects; always asked, never cached.
    pub async fn list_services(
        &self,
        options: ReflectOptions<'_>,
    ) -> Result<Vec<String>, ReflectError> {
        list_services(options, self.channels.as_ref()).await
    }

    /// Every service the server reflects, kept with the schemas until the authority is forgotten.
    pub async fn served(
        &self,
        options: ReflectOptions<'_>,
    ) -> Result<Arc<Vec<String>>, ReflectError> {
        self.reflections
            .services(options, self.channels.as_ref())
            .await
    }

    /// Forgets what `authority` reflected, so the next question asks it again.
    pub fn forget_reflection(&self, authority: &str) {
        self.reflections.forget(authority);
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
