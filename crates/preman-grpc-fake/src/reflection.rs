//! Server reflection over the fixture's descriptors, in the versions [`Reflection`] asks for.

use std::sync::Arc;
use std::task::{Context, Poll};

use preman_protobuf::Schema;
use prost_reflect::DescriptorPool;
use prost_types::FileDescriptorSet;
use tonic::codegen::{Service, http};
use tonic::server::NamedService;
use tonic_reflection::server::Builder;
use tonic_reflection::server::v1::{ServerReflection as V1, ServerReflectionServer as V1Server};
use tonic_reflection::server::v1alpha::{
    ServerReflection as V1Alpha, ServerReflectionServer as V1AlphaServer,
};

use crate::{Reflection, Shared};

/// Every file the schemas pulled in, once each.
pub(crate) fn descriptor_set(schemas: &[&Schema]) -> std::io::Result<FileDescriptorSet> {
    let mut pool = DescriptorPool::new();
    for schema in schemas {
        pool.add_file_descriptor_protos(schema.pool().file_descriptor_protos().cloned())
            .map_err(|error| std::io::Error::other(error.to_string()))?;
    }
    Ok(FileDescriptorSet {
        file: pool.file_descriptor_protos().cloned().collect(),
    })
}

/// A reflection service whose calls the fake records, so a test sees the metadata a client
/// asked with.
#[derive(Clone)]
pub(crate) struct Recorded<S> {
    inner: S,
    shared: Arc<Shared>,
}

impl<S: NamedService> NamedService for Recorded<S> {
    const NAME: &'static str = S::NAME;
}

impl<S> Service<http::Request<tonic::body::Body>> for Recorded<S>
where
    S: Service<http::Request<tonic::body::Body>>,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = S::Future;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), S::Error>> {
        self.inner.poll_ready(context)
    }

    fn call(&mut self, request: http::Request<tonic::body::Body>) -> S::Future {
        self.shared.record(&request);
        self.inner.call(request)
    }
}

/// The v1 and v1alpha services `reflection` asks for; `None` is a version left off.
pub(crate) struct Services<A, B> {
    pub(crate) v1: Option<Recorded<V1Server<A>>>,
    pub(crate) v1alpha: Option<Recorded<V1AlphaServer<B>>>,
}

pub(crate) fn services(
    reflection: Reflection,
    descriptors: &FileDescriptorSet,
    shared: &Arc<Shared>,
) -> std::io::Result<Services<impl V1 + use<>, impl V1Alpha + use<>>> {
    let builder = || Builder::configure().register_file_descriptor_set(descriptors.clone());
    let failed = |error: tonic_reflection::server::Error| std::io::Error::other(error.to_string());
    let v1 = match reflection {
        Reflection::V1 => Some(Recorded {
            inner: builder().build_v1().map_err(failed)?,
            shared: Arc::clone(shared),
        }),
        Reflection::V1Alpha | Reflection::Off => None,
    };
    let v1alpha = match reflection {
        Reflection::V1 | Reflection::V1Alpha => Some(Recorded {
            inner: builder().build_v1alpha().map_err(failed)?,
            shared: Arc::clone(shared),
        }),
        Reflection::Off => None,
    };
    Ok(Services { v1, v1alpha })
}
