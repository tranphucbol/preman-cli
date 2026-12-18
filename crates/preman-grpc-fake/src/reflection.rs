//! Server reflection over the fixture's descriptors, in the versions [`Reflection`] asks for.

use preman_protobuf::Schema;
use prost_reflect::DescriptorPool;
use prost_types::FileDescriptorSet;
use tonic_reflection::server::Builder;
use tonic_reflection::server::v1::{ServerReflection as V1, ServerReflectionServer as V1Server};
use tonic_reflection::server::v1alpha::{
    ServerReflection as V1Alpha, ServerReflectionServer as V1AlphaServer,
};

use crate::Reflection;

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

/// The v1 and v1alpha services `reflection` asks for; `None` is a version left off.
pub(crate) fn services(
    reflection: Reflection,
    descriptors: &FileDescriptorSet,
) -> std::io::Result<(
    Option<V1Server<impl V1 + use<>>>,
    Option<V1AlphaServer<impl V1Alpha + use<>>>,
)> {
    let builder = || Builder::configure().register_file_descriptor_set(descriptors.clone());
    let failed = |error: tonic_reflection::server::Error| std::io::Error::other(error.to_string());
    let v1 = match reflection {
        Reflection::V1 => Some(builder().build_v1().map_err(failed)?),
        Reflection::V1Alpha | Reflection::Off => None,
    };
    let v1alpha = match reflection {
        Reflection::V1 | Reflection::V1Alpha => Some(builder().build_v1alpha().map_err(failed)?),
        Reflection::Off => None,
    };
    Ok((v1, v1alpha))
}
