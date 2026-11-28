//! What `@grpc/proto-loader` loads: a `.proto` with its include dirs, or an embedded
//! `FileDescriptorSet`, as the services and methods a call can name.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use prost_reflect::{
    DescriptorPool, FieldDescriptor, MessageDescriptor, MethodDescriptor, ServiceDescriptor,
};
use protox::file::{File, FileResolver, GoogleFileResolver};

/// The files protobufjs answers from its own copies, whatever the include dirs hold
/// (`getBundledFileName`, plus the four proto-loader's `addCommonProtos` adds).
const BUNDLED: [&str; 11] = [
    "any",
    "duration",
    "timestamp",
    "empty",
    "struct",
    "wrappers",
    "field_mask",
    "api",
    "descriptor",
    "source_context",
    "type",
];
const GOOGLE_PREFIX: &str = "google/protobuf/";
const PROTO_SUFFIX: &str = ".proto";
const ANY_TYPE_URL: &str = "type_url";

/// A loaded schema: every service of every file it pulled in.
#[derive(Debug, Clone)]
pub struct Schema {
    pool: DescriptorPool,
    /// protobufjs names an aliased enum value by its first name when it parsed the `.proto`,
    /// and by its last when it built the enum from a descriptor.
    pub(crate) proto_file: bool,
}

/// One method as proto-loader's `MethodDefinition` describes it.
#[derive(Debug, Clone)]
pub struct Method {
    pub path: String,
    pub request_stream: bool,
    pub response_stream: bool,
    pub input: MessageDescriptor,
    pub output: MessageDescriptor,
    pub(crate) proto_file: bool,
}

impl Method {
    /// The request as grpc-js would put it on the wire.
    pub fn serialize(&self, value: &serde_json::Value) -> Result<Vec<u8>, String> {
        crate::encode::serialize(&self.input, value, self.proto_file)
    }

    /// The response as grpc-js would hand it back.
    pub fn deserialize(&self, bytes: &[u8]) -> Result<serde_json::Value, String> {
        crate::decode::deserialize(&self.output, bytes, self.proto_file)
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
        service
            .methods()
            .find(|m| m.name() == name)
            .map(|m| self.describe(&m))
    }

    fn describe(&self, method: &MethodDescriptor) -> Method {
        Method {
            path: format!("/{}/{}", method.parent_service().full_name(), method.name()),
            request_stream: method.is_client_streaming(),
            response_stream: method.is_server_streaming(),
            input: method.input(),
            output: method.output(),
            proto_file: self.proto_file,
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
        opened: RefCell::new(vec![
            main.parent().map(Path::to_path_buf).unwrap_or_default(),
        ]),
    };
    let mut compiler = protox::Compiler::with_file_resolver(resolver);
    compiler.include_imports(true);
    compiler.open_file(&main).map_err(|e| e.to_string())?;
    Ok(Schema {
        pool: compiler.descriptor_pool(),
        proto_file: true,
    })
}

/// `protoLoader.loadFileDescriptorSetFromBuffer`; `Err` is the library's message.
pub fn load_descriptor_set(bytes: &[u8]) -> Result<Schema, String> {
    let pool = DescriptorPool::decode(bytes)
        .or_else(|error| with_inferred_dependencies(bytes).ok_or(error))
        .map_err(|e| e.to_string())?;
    Ok(Schema {
        pool,
        proto_file: false,
    })
}

/// `Root.fromDescriptor` resolves type names across the whole set and ignores `dependency`, so
/// a set written by protobufjs's own `toDescriptor` (which declares none) still loads there.
/// prost-reflect needs the imports: declare each file that defines a referenced type.
fn with_inferred_dependencies(bytes: &[u8]) -> Option<DescriptorPool> {
    use prost_reflect::prost::Message;
    use prost_reflect::prost_types::{DescriptorProto, FileDescriptorSet};

    fn defined(prefix: &str, messages: &[DescriptorProto], out: &mut Vec<String>) {
        for message in messages {
            let name = format!("{prefix}.{}", message.name());
            out.extend(
                message
                    .enum_type
                    .iter()
                    .map(|e| format!("{name}.{}", e.name())),
            );
            defined(&name, &message.nested_type, out);
            out.push(name);
        }
    }
    fn referenced(messages: &[DescriptorProto], out: &mut Vec<String>) {
        for message in messages {
            out.extend(message.field.iter().map(|f| f.type_name().to_owned()));
            out.extend(message.extension.iter().map(|f| f.extendee().to_owned()));
            referenced(&message.nested_type, out);
        }
    }

    let mut set = FileDescriptorSet::decode(bytes).ok()?;
    let owners: Vec<(String, String)> = set
        .file
        .iter()
        .flat_map(|file| {
            let prefix = match file.package() {
                "" => String::new(),
                package => format!(".{package}"),
            };
            let mut names: Vec<String> = file
                .enum_type
                .iter()
                .map(|e| format!("{prefix}.{}", e.name()))
                .collect();
            defined(&prefix, &file.message_type, &mut names);
            names
                .into_iter()
                .map(|n| (n, file.name().to_owned()))
                .collect::<Vec<_>>()
        })
        .collect();
    for file in &mut set.file {
        let mut names = Vec::new();
        referenced(&file.message_type, &mut names);
        names.extend(file.extension.iter().map(|f| f.extendee().to_owned()));
        for method in file.service.iter().flat_map(|s| &s.method) {
            names.extend([
                method.input_type().to_owned(),
                method.output_type().to_owned(),
            ]);
        }
        for name in names {
            let owner = owners
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, f)| f.clone());
            if let Some(owner) = owner.filter(|o| o != file.name() && !file.dependency.contains(o))
            {
                file.dependency.push(owner);
            }
        }
    }
    let mut pool = DescriptorPool::new();
    pool.add_file_descriptor_set(set).ok()?;
    Some(pool)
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
        let opened: Vec<PathBuf> = self
            .opened
            .borrow()
            .iter()
            .map(|dir| dir.join(name))
            .collect();
        let found = std::iter::once(PathBuf::from(name))
            .filter(|p| p.is_absolute())
            .chain(
                self.include_dirs
                    .iter()
                    .map(|dir| Path::new(dir).join(name)),
            )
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

/// The key protobufjs gives a field. Its bundled google types are JSON definitions written in
/// camelCase (`stringValue`, `requestTypeUrl`), all but `Any.type_url`; a descriptor set
/// carries its own names.
pub(crate) fn field_key(field: &FieldDescriptor, proto_file: bool) -> String {
    let name = field.name();
    if !proto_file || name == ANY_TYPE_URL || !bundled(field.parent_message().parent_file().name())
    {
        return name.to_string();
    }
    // util.camelCase: /_([a-z])/g past the first character
    let mut out = String::with_capacity(name.len());
    let mut chars = name.chars().peekable();
    if let Some(first) = chars.next() {
        out.push(first);
    }
    while let Some(c) = chars.next() {
        match chars.peek() {
            Some(next) if c == '_' && next.is_ascii_lowercase() => {
                out.push(next.to_ascii_uppercase());
                chars.next();
            }
            _ => out.push(c),
        }
    }
    out
}

/// protobufjs `field.fullName` without its leading dot.
pub(crate) fn field_path(field: &FieldDescriptor, proto_file: bool) -> String {
    format!(
        "{}.{}",
        field.parent_message().full_name(),
        field_key(field, proto_file)
    )
}

/// protobufjs `field.packed`: the `packed` option when given, else packed from proto3 on.
pub(crate) fn packed(field: &FieldDescriptor) -> bool {
    match field
        .field_descriptor_proto()
        .options
        .as_ref()
        .and_then(|o| o.packed)
    {
        Some(packed) => packed,
        None => {
            field
                .parent_message()
                .parent_file()
                .file_descriptor_proto()
                .syntax()
                != "proto2"
                && field.is_packed()
        }
    }
}

fn bundled(name: &str) -> bool {
    name.strip_prefix(GOOGLE_PREFIX)
        .and_then(|rest| rest.strip_suffix(PROTO_SUFFIX))
        .is_some_and(|stem| BUNDLED.contains(&stem))
}
