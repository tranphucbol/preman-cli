//! What `@grpc/proto-loader` loads: a `.proto` with its include dirs, or an embedded
//! `FileDescriptorSet`, as the services and methods a call can name.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use prost_reflect::{DescriptorPool, MessageDescriptor, MethodDescriptor, ServiceDescriptor};
use protox::file::{File, FileResolver, GoogleFileResolver};

/// The files protobufjs answers from its own copies, whatever the include dirs hold
/// (`getBundledFileName`, plus the four proto-loader's `addCommonProtos` adds).
const BUNDLED: [&str; 11] = [
    "any", "duration", "timestamp", "empty", "struct", "wrappers", "field_mask", "api",
    "descriptor", "source_context", "type",
];
const GOOGLE_PREFIX: &str = "google/protobuf/";
const PROTO_SUFFIX: &str = ".proto";

/// A loaded schema: every service of every file it pulled in.
#[derive(Debug, Clone)]
pub struct Schema {
    pool: DescriptorPool,
    /// protobufjs names an aliased enum value by its first name when it parsed the `.proto`,
    /// and by its last when it built the enum from a descriptor.
    pub(crate) alias_first: bool,
}

/// One method as proto-loader's `MethodDefinition` describes it.
#[derive(Debug, Clone)]
pub struct Method {
    pub path: String,
    pub request_stream: bool,
    pub response_stream: bool,
    pub input: MessageDescriptor,
    pub output: MessageDescriptor,
    pub(crate) alias_first: bool,
}

impl Method {
    /// The request as grpc-js would put it on the wire.
    pub fn serialize(&self, value: &serde_json::Value) -> Result<Vec<u8>, String> {
        crate::encode::serialize(&self.input, value)
    }

    /// The response as grpc-js would hand it back.
    pub fn deserialize(&self, bytes: &[u8]) -> Result<serde_json::Value, String> {
        crate::decode::deserialize(&self.output, bytes, self.alias_first)
    }
}

impl Schema {
    pub fn pool(&self) -> &DescriptorPool {
        &self.pool
    }

    /// `pkg[serviceName]` when it is a service.
    pub fn service(&self, name: &str) -> Option<ServiceDescriptor> {
        if name.starts_with('.') {
            return None;
        }
        self.pool.get_service_by_name(name)
    }

    /// Method names in declaration order.
    pub fn method_names(service: &ServiceDescriptor) -> Vec<String> {
        service.methods().map(|m| m.name().to_string()).collect()
    }

    /// `service[methodName]`.
    pub fn method(&self, service: &ServiceDescriptor, name: &str) -> Option<Method> {
        service.methods().find(|m| m.name() == name).map(|m| self.describe(&m))
    }

    fn describe(&self, method: &MethodDescriptor) -> Method {
        Method {
            path: format!("/{}/{}", method.parent_service().full_name(), method.name()),
            request_stream: method.is_client_streaming(),
            response_stream: method.is_server_streaming(),
            input: method.input(),
            output: method.output(),
            alias_first: self.alias_first,
        }
    }

    /// `listMethods`: every `service.method`, sorted as JS sorts strings.
    pub fn list_methods(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .pool
            .services()
            .flat_map(|s| {
                let name = s.full_name().to_string();
                s.methods()
                    .map(move |m| format!("{name}.{}", m.name()))
                    .collect::<Vec<_>>()
            })
            .collect();
        out.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        out
    }
}

/// `protoLoader.loadSync(protoPath, { includeDirs })`; `Err` is the library's message.
pub fn load_proto_file(proto_path: &str, include_dirs: &[String]) -> Result<Schema, String> {
    let main = PathBuf::from(proto_path);
    let main_name = include_dirs
        .iter()
        .find_map(|dir| {
            let relative = main.strip_prefix(dir).ok()?;
            let name = relative
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            (!name.is_empty()).then_some(name)
        })
        .unwrap_or_else(|| proto_path.to_string());
    let resolver = Resolver {
        main: main.clone(),
        main_name,
        include_dirs: include_dirs.to_vec(),
        google: GoogleFileResolver::new(),
        opened: RefCell::new(vec![main.parent().map(Path::to_path_buf).unwrap_or_default()]),
    };
    let mut compiler = protox::Compiler::with_file_resolver(resolver);
    compiler.include_imports(true);
    compiler.open_file(&main).map_err(|e| e.to_string())?;
    Ok(Schema {
        pool: compiler.descriptor_pool(),
        alias_first: true,
    })
}

/// `protoLoader.loadFileDescriptorSetFromBuffer`; `Err` is the library's message.
pub fn load_descriptor_set(bytes: &[u8]) -> Result<Schema, String> {
    let pool = DescriptorPool::decode(bytes).map_err(|e| e.to_string())?;
    Ok(Schema {
        pool,
        alias_first: false,
    })
}

/// proto-loader's include-dir resolver over protoc's file names: bundled google files first,
/// then the first include dir holding the import, then (where protobufjs would resolve against
/// the importing file) the directories of the files opened so far.
struct Resolver {
    main: PathBuf,
    main_name: String,
    include_dirs: Vec<String>,
    google: GoogleFileResolver,
    opened: RefCell<Vec<PathBuf>>,
}

impl FileResolver for Resolver {
    fn resolve_path(&self, path: &Path) -> Option<String> {
        (path == self.main).then(|| self.main_name.clone())
    }

    fn open_file(&self, name: &str) -> Result<File, protox::Error> {
        if name == self.main_name {
            return File::open(name, &self.main);
        }
        if bundled(name) {
            return self.google.open_file(name);
        }
        let opened: Vec<PathBuf> = self.opened.borrow().iter().map(|dir| dir.join(name)).collect();
        let found = std::iter::once(PathBuf::from(name))
            .filter(|p| p.is_absolute())
            .chain(self.include_dirs.iter().map(|dir| Path::new(dir).join(name)))
            .chain(opened)
            .find(|p| std::fs::File::open(p).is_ok());
        match found {
            Some(path) => {
                if let Some(dir) = path.parent() {
                    self.opened.borrow_mut().push(dir.to_path_buf());
                }
                File::open(name, &path)
            }
            None => Err(protox::Error::file_not_found(name)),
        }
    }
}

fn bundled(name: &str) -> bool {
    name.strip_prefix(GOOGLE_PREFIX)
        .and_then(|rest| rest.strip_suffix(PROTO_SUFFIX))
        .is_some_and(|stem| BUNDLED.contains(&stem))
}
