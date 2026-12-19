//! What `@grpc/proto-loader` loads: a `.proto` with its include dirs, or an embedded
//! `FileDescriptorSet`, as the services and methods a call can name.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::load_error::{ProtoLoadError, describe};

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

    /// Whether it was parsed from a `.proto` rather than built from a descriptor set: the two
    /// name bundled google fields differently (see [`field_key`]).
    pub fn is_proto_file(&self) -> bool {
        self.proto_file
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

/// `protoLoader.loadSync(protoPath, { includeDirs })`; `Err` carries the library's message, led
/// by the line and column it points at, and the file when that is an import.
pub fn load_proto_file(
    proto_path: &str,
    include_dirs: &[String],
) -> Result<Schema, ProtoLoadError> {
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
    let trail = Rc::new(RefCell::new(Trail {
        opened: vec![main.parent().map(Path::to_path_buf).unwrap_or_default()],
        read: vec![(main_name.clone(), main.clone())],
        missing: None,
    }));
    let resolver = Resolver {
        main: main.clone(),
        main_name,
        include_dirs: include_dirs.to_vec(),
        google: GoogleFileResolver::new(),
        trail: Rc::clone(&trail),
    };
    let mut compiler = protox::Compiler::with_file_resolver(resolver);
    compiler.include_imports(true);
    if let Err(error) = compiler.open_file(&main) {
        let trail = trail.borrow();
        let roots: Vec<PathBuf> = include_dirs
            .iter()
            .map(PathBuf::from)
            .chain(trail.opened.iter().cloned())
            .collect();
        let on_disk = |name: &str| {
            trail
                .read
                .iter()
                .find(|(read, _)| read == name)
                .map(|(_, path)| path.clone())
        };
        return Err(describe(
            &error,
            &main,
            on_disk,
            trail.missing.clone(),
            &roots,
        ));
    }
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

impl Schema {
    /// Server reflection's answer: serialized `FileDescriptorProto`s in any order, read as
    /// [`load_descriptor_set`] reads a set. A server that leaves out a bundled google file it
    /// imports (most serve their own files only) gets protox's copy of it.
    pub fn from_file_descriptor_protos(files: Vec<Vec<u8>>) -> Result<Schema, String> {
        use prost_reflect::prost::Message;
        use prost_reflect::prost_types::{FileDescriptorProto, FileDescriptorSet};

        let mut set = FileDescriptorSet {
            file: files
                .iter()
                .map(|bytes| FileDescriptorProto::decode(bytes.as_slice()))
                .collect::<Result<_, _>>()
                .map_err(|e| e.to_string())?,
        };
        let google = GoogleFileResolver::new();
        let mut at = 0;
        while at < set.file.len() {
            let missing: Vec<String> = set.file[at]
                .dependency
                .iter()
                .filter(|name| !set.file.iter().any(|f| f.name() == name.as_str()))
                .cloned()
                .collect();
            for name in missing {
                if let Ok(file) = google.open_file(&name) {
                    set.file.push(file.file_descriptor_proto().clone());
                }
            }
            at += 1;
        }
        load_descriptor_set(&set.encode_to_vec())
    }
}

/// `Root.fromDescriptor` resolves type names across the whole set and ignores `dependency`, so
/// a set written by protobufjs's own `toDescriptor` (which declares none) or by Postman (which
/// also writes names relative to their scope, `Asset` for `.pe.aev2.Asset`) still loads there.
/// prost-reflect needs fully qualified names and the imports: qualify each name the way protobuf
/// scoping does (innermost scope outwards, then any type of that name, as protobufjs's deep
/// lookup does), and declare each file that defines a referenced type.
fn with_inferred_dependencies(bytes: &[u8]) -> Option<DescriptorPool> {
    use prost_reflect::prost::Message;
    use prost_reflect::prost_types::field_descriptor_proto::Type;
    use prost_reflect::prost_types::{DescriptorProto, FileDescriptorSet};

    /// Every defined type: its full name, whether it is an enum, and its file.
    type Defs = Vec<(String, bool, String)>;
    fn defined(prefix: &str, messages: &[DescriptorProto], file: &str, out: &mut Defs) {
        for message in messages {
            let name = format!("{prefix}.{}", message.name());
            for e in &message.enum_type {
                out.push((format!("{name}.{}", e.name()), true, file.to_owned()));
            }
            defined(&name, &message.nested_type, file, out);
            out.push((name, false, file.to_owned()));
        }
    }
    fn qualify<'a>(scope: &str, name: &str, defs: &'a Defs) -> Option<&'a (String, bool, String)> {
        let find = |full: &str| defs.iter().find(|d| d.0 == full);
        if name.starts_with('.') {
            return find(name);
        }
        let mut scope = scope;
        loop {
            if let Some(found) = find(&format!("{scope}.{name}")) {
                return Some(found);
            }
            match scope.rfind('.') {
                Some(at) => scope = &scope[..at],
                None => break,
            }
        }
        let suffix = format!(".{name}");
        defs.iter().find(|d| d.0.ends_with(&suffix))
    }
    fn rewrite(scope: &str, messages: &mut [DescriptorProto], defs: &Defs, used: &mut Vec<String>) {
        for message in messages {
            let scope = format!("{scope}.{}", message.name());
            for field in message.field.iter_mut().chain(message.extension.iter_mut()) {
                if let Some(found) = field
                    .type_name
                    .as_deref()
                    .and_then(|n| qualify(&scope, n, defs))
                {
                    field.type_name = Some(found.0.clone());
                    if field.r#type.is_none() {
                        field.set_type(if found.1 { Type::Enum } else { Type::Message });
                    }
                    used.push(found.2.clone());
                }
                if let Some(found) = field
                    .extendee
                    .as_deref()
                    .and_then(|n| qualify(&scope, n, defs))
                {
                    field.extendee = Some(found.0.clone());
                    used.push(found.2.clone());
                }
            }
            rewrite(&scope, &mut message.nested_type, defs, used);
        }
    }

    let mut set = FileDescriptorSet::decode(bytes).ok()?;
    let mut defs = Defs::new();
    for file in &set.file {
        let prefix = match file.package() {
            "" => String::new(),
            package => format!(".{package}"),
        };
        for e in &file.enum_type {
            defs.push((
                format!("{prefix}.{}", e.name()),
                true,
                file.name().to_owned(),
            ));
        }
        defined(&prefix, &file.message_type, file.name(), &mut defs);
    }
    for file in &mut set.file {
        let prefix = match file.package() {
            "" => String::new(),
            package => format!(".{package}"),
        };
        let mut used = Vec::new();
        rewrite(&prefix, &mut file.message_type, &defs, &mut used);
        for service in &mut file.service {
            let scope = format!("{prefix}.{}", service.name());
            for method in &mut service.method {
                for name in [&mut method.input_type, &mut method.output_type] {
                    if let Some(found) = name.as_deref().and_then(|n| qualify(&scope, n, &defs)) {
                        *name = Some(found.0.clone());
                        used.push(found.2.clone());
                    }
                }
            }
        }
        for owner in used {
            if owner != file.name() && !file.dependency.contains(&owner) {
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
    /// Shared with `load_proto_file`, which keeps it after the compiler takes the resolver, to
    /// say where a failure is on disk.
    trail: Rc<RefCell<Trail>>,
}

/// What the resolver did so far.
struct Trail {
    /// The directories of the files opened so far, main's first.
    opened: Vec<PathBuf>,
    /// Each protoc name read from disk, with the path it was read from.
    read: Vec<(String, PathBuf)>,
    /// The last name no root held.
    missing: Option<String>,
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
            .trail
            .borrow()
            .opened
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
                let mut trail = self.trail.borrow_mut();
                if let Some(dir) = path.parent() {
                    trail.opened.push(dir.to_path_buf());
                }
                trail.read.push((name.to_owned(), path.clone()));
                File::open(name, &path)
            }
            None => {
                self.trail.borrow_mut().missing = Some(name.to_owned());
                Err(protox::Error::file_not_found(name))
            }
        }
    }
}

/// The key protobufjs gives a field. Its bundled google types are JSON definitions written in
/// camelCase (`stringValue`, `requestTypeUrl`), all but `Any.type_url`; a descriptor set
/// carries its own names.
pub fn field_key(field: &FieldDescriptor, proto_file: bool) -> String {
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
