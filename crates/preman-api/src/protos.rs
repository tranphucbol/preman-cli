//! Port of `api/protos.ts`: every method a workspace's declared specs define, and a request
//! skeleton for any of them. The declared specs are the picker's catalogue; a request's own
//! skeleton comes from the schema Send uses, declared or not (record 084).
//!
//! The TypeScript walks the descriptors `@grpc/proto-loader` hands back: a flat map holding only
//! package-level types, and field `typeName`s that protobufjs writes relative to the field's
//! message. A skeleton follows from both, holes included: a nested enum, or a message nested in
//! another message, resolves to `null` there. The walk below reproduces those names and that
//! lookup over the protox descriptors, so a template reads the same whichever engine wrote it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::SystemTime;

use indexmap::IndexMap;
use preman_errors::PremanError;
use preman_grpc::schema::{
    ResolveMethodOptions, find_method, is_reflection_schema, missing_schema_hint,
    proto_load_failure, resolve_schema, schema_path_for, split_method_path,
};
use preman_http::headers::yaml_to_json;
use preman_protobuf::ProtoLoadError;
use preman_protobuf::json::stringify;
use preman_protobuf::schema::{Schema, field_key, load_proto_file};
use preman_workspace::discover::require_workspace;
use preman_workspace::links::repo_root_for;
use preman_workspace::resources::load_resources;
use preman_workspace::text::{io_message, locale_compare};
use preman_yaml::Value as Yaml;
use prost_reflect::{EnumDescriptor, FieldDescriptor, FileDescriptor, Kind, MessageDescriptor};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::proto_health::{SpecHealth, spec_health};
use crate::specs::find_proto_files;

const NAME_SEPARATOR: char = '.';
/// The number every proto3 enum's first value must carry, and the one a skeleton emits.
const ENUM_ZERO: i32 = 0;
/// What `JSON.stringify` indents a skeleton by, matching the request files people write by hand.
const SKELETON_INDENT: usize = 2;
const AVAILABLE_METHODS: &str = "available methods:";
const NO_METHODS: &str =
    "no methods were found; check localResources.specs in .postman/resources.yaml";
/// What Send warns before falling back, followed by the file.
const SCHEMA_NOT_FOUND: &str = "schema file not found: ";

/// One method a spec declares.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtoMethod {
    /// `pkg.Service.Method`, the form a request file's `methodPath` takes.
    pub method_path: String,
    pub service_name: String,
    pub method_name: String,
    /// Absolute path of the spec that declared it.
    pub spec: String,
    pub request_type: String,
    pub response_type: String,
    /// Offered rather than hidden; the refusal belongs to the send.
    pub streaming: bool,
    /// Which side streams, for the picker's kind. Not serialized: the recorded answers predate it.
    #[serde(skip)]
    pub request_stream: bool,
    #[serde(skip)]
    pub response_stream: bool,
    /// From the request's own `schema.location`, which `.postman/resources.yaml` does not
    /// declare: it sends, but no other request is offered it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub undeclared: bool,
}

/// A request's message template, and what the schema it was built from warned about.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MessageTemplate {
    pub text: String,
    pub warnings: Vec<String>,
}

/// The fields of a request document that name its schema: what Send reads them from.
fn request_text<'a>(request: &'a Yaml, name: &str) -> Option<&'a str> {
    request.get(name).and_then(Yaml::as_str)
}

fn schema_location(request: &Yaml) -> Option<&str> {
    request
        .get("schema")
        .and_then(|schema| schema.get("location"))
        .and_then(Yaml::as_str)
}

/// A JSON request body for the method `request` names, built from the schema Send would call it
/// with: its `schema.location`, else its embedded `methodDescriptor`. `request` is the request
/// document, saved or a draft; `request_file_path` is where it lives, which `schema.location` is
/// relative to. A string field named after one of `tokens` is written as `{{token}}`.
///
/// Whether the spec is declared does not matter here: declaring is what offers a proto to the
/// picker, and a request that sends must also generate.
pub fn request_skeleton<S: AsRef<str>>(
    root: &str,
    request_file_path: &str,
    request: &Yaml,
    tokens: &[S],
) -> Result<MessageTemplate, PremanError> {
    skeleton_of(resolve_input(root, request_file_path, request)?, tokens)
}

/// [`request_skeleton`] from a schema the server reflected for `method_path`.
pub fn reflected_skeleton<S: AsRef<str>>(
    schema: Schema,
    method_path: &str,
    tokens: &[S],
) -> Result<MessageTemplate, PremanError> {
    skeleton_of(input_of(schema, method_path, Vec::new())?, tokens)
}

/// [`request_shape`] from a schema the server reflected for `method_path`.
pub fn reflected_shape(schema: Schema, method_path: &str) -> Result<MessageShape, PremanError> {
    Ok(shape_of(input_of(schema, method_path, Vec::new())?))
}

/// The methods of `service_name` in a schema the server reflected. No spec declared them, so
/// `spec` is empty, and the types are the full names the server gave.
pub fn reflected_methods(schema: &Schema, service_name: &str) -> Vec<ProtoMethod> {
    let Some(service) = schema.service(service_name) else {
        return Vec::new();
    };
    service
        .methods()
        .map(|method| ProtoMethod {
            method_path: format!("{service_name}{NAME_SEPARATOR}{}", method.name()),
            service_name: service_name.to_owned(),
            method_name: method.name().to_owned(),
            spec: String::new(),
            request_type: method.input().full_name().to_owned(),
            response_type: method.output().full_name().to_owned(),
            streaming: method.is_client_streaming() || method.is_server_streaming(),
            request_stream: method.is_client_streaming(),
            response_stream: method.is_server_streaming(),
            undeclared: false,
        })
        .collect()
}

fn skeleton_of<S: AsRef<str>>(
    found: ResolvedInput,
    tokens: &[S],
) -> Result<MessageTemplate, PremanError> {
    let package = Package::new(found.schema);
    let mut context = Skeleton {
        package: &package,
        tokens: tokens.iter().map(|t| t.as_ref().to_owned()).collect(),
        visiting: HashSet::new(),
    };
    let name = qualify(&package, &found.input, &found.service_name);
    let message = context.message(&found.input, &name);
    // A client or bidi stream sends each item of an array as a message: an example written as an
    // array of one says so where the reader is about to type.
    let example = if found.request_stream {
        Value::Array(vec![message])
    } else {
        message
    };
    Ok(MessageTemplate {
        text: stringify(&example, SKELETON_INDENT),
        warnings: found.warnings,
    })
}

/// The method's input message and the schema it came from, as Send would pick them.
struct ResolvedInput {
    schema: Schema,
    input: MessageDescriptor,
    service_name: String,
    /// The method takes a stream of messages.
    request_stream: bool,
    warnings: Vec<String>,
}

/// One resolution for the skeleton and the shape, so the two cannot describe different schemas.
fn resolve_input(
    root: &str,
    request_file_path: &str,
    request: &Yaml,
) -> Result<ResolvedInput, PremanError> {
    let method_path = request_text(request, "methodPath").unwrap_or_default();
    // A bad path fails before the workspace is read, as it always did.
    split_method_path(method_path)?;
    let resources = load_resources(&require_workspace(root)?)?;
    let descriptor = request.get("methodDescriptor").map(yaml_to_json);
    let include_dirs_for = |spec: &str| resources.include_dirs_for(spec);
    let resolved = resolve_schema(&ResolveMethodOptions {
        request_file_path,
        schema_location: schema_location(request),
        method_descriptor: descriptor.as_ref(),
        method_path,
        include_dirs_for: &include_dirs_for,
        prefer_descriptor: false,
    })?;
    input_of(resolved.schema, method_path, resolved.warnings)
}

fn input_of(
    schema: Schema,
    method_path: &str,
    warnings: Vec<String>,
) -> Result<ResolvedInput, PremanError> {
    let (service_name, method_name) = split_method_path(method_path)?;
    let method = find_method(&schema, &service_name, &method_name)?;
    Ok(ResolvedInput {
        schema,
        input: method.input,
        service_name,
        request_stream: method.request_stream,
        warnings,
    })
}

/// What a message editor's list knows about a request's input: every message reachable from the
/// root, once each by full name, so a recursive type is a reference rather than an endless tree.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageShape {
    pub root: String,
    pub messages: BTreeMap<String, MessageFields>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MessageFields {
    pub fields: Vec<FieldShape>,
}

/// One field, keyed as Send reads it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FieldShape {
    pub key: String,
    pub kind: FieldKind,
    pub repeated: bool,
    pub map: bool,
    /// The full name of its message in [`MessageShape::messages`]; never set for a map.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// An enum's value names in declaration order, aliases included.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<String>,
    /// The real oneof it belongs to; proto3 `optional`'s synthetic one is not a choice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oneof: Option<String>,
}

/// What a field's JSON value looks like, which is all a list writing a default needs to know.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldKind {
    String,
    Bytes,
    Bool,
    Number,
    /// A 64-bit integer, written as a string so a 19-digit id stays lossless.
    Int64,
    Message,
    Enum,
}

/// The input message of the method `request` names, as a shape the editor walks: the same
/// schema [`request_skeleton`] builds from, read through the descriptor Send encodes with.
pub fn request_shape(
    root: &str,
    request_file_path: &str,
    request: &Yaml,
) -> Result<MessageShape, PremanError> {
    Ok(shape_of(resolve_input(root, request_file_path, request)?))
}

fn shape_of(found: ResolvedInput) -> MessageShape {
    let proto_file = found.schema.is_proto_file();
    let mut messages = BTreeMap::new();
    let mut pending = vec![found.input.clone()];
    while let Some(message) = pending.pop() {
        if messages.contains_key(message.full_name()) {
            continue;
        }
        let fields = message
            .fields()
            .filter(|field| !field.is_group())
            .map(|field| {
                let shape = field_shape(&field, proto_file);
                if let (Kind::Message(nested), false) = (field.kind(), field.is_map()) {
                    pending.push(nested);
                }
                shape
            })
            .collect();
        messages.insert(message.full_name().to_owned(), MessageFields { fields });
    }
    MessageShape {
        root: found.input.full_name().to_owned(),
        messages,
        warnings: found.warnings,
    }
}

fn field_shape(field: &FieldDescriptor, proto_file: bool) -> FieldShape {
    let map = field.is_map();
    let (kind, message, values) = match field.kind() {
        Kind::String => (FieldKind::String, None, Vec::new()),
        Kind::Bytes => (FieldKind::Bytes, None, Vec::new()),
        Kind::Bool => (FieldKind::Bool, None, Vec::new()),
        Kind::Double
        | Kind::Float
        | Kind::Int32
        | Kind::Uint32
        | Kind::Sint32
        | Kind::Fixed32
        | Kind::Sfixed32 => (FieldKind::Number, None, Vec::new()),
        Kind::Int64 | Kind::Uint64 | Kind::Sint64 | Kind::Fixed64 | Kind::Sfixed64 => {
            (FieldKind::Int64, None, Vec::new())
        }
        Kind::Message(nested) => (
            FieldKind::Message,
            (!map).then(|| nested.full_name().to_owned()),
            Vec::new(),
        ),
        Kind::Enum(enumeration) => (
            FieldKind::Enum,
            None,
            enumeration
                .enum_descriptor_proto()
                .value
                .iter()
                .map(|value| value.name().to_owned())
                .collect(),
        ),
    };
    FieldShape {
        key: field_key(field, proto_file),
        kind,
        repeated: field.is_list(),
        map,
        message,
        values,
        oneof: field
            .containing_oneof()
            .filter(|oneof| !oneof.is_synthetic())
            .map(|oneof| oneof.name().to_owned()),
    }
}

/// The methods of a request's embedded `methodDescriptor`, when it has one that loads.
fn descriptor_methods(request_file_path: &str, request: &Yaml) -> Option<Vec<String>> {
    let descriptor = request.get("methodDescriptor").map(yaml_to_json)?;
    let resolved = resolve_schema(&ResolveMethodOptions {
        request_file_path,
        schema_location: None,
        method_descriptor: Some(&descriptor),
        method_path: "",
        include_dirs_for: &|_| Vec::new(),
        prefer_descriptor: true,
    })
    .ok()?;
    let package = Package::new(resolved.schema);
    Some(
        package
            .methods("")
            .into_iter()
            .map(|method| method.method_path)
            .collect(),
    )
}

/// The request asks its server for the schema: `schema: {source: reflection}` (plan 037, D18).
pub fn request_reflects(request: &Yaml) -> bool {
    is_reflection_schema(request.get("schema"))
}

/// The `.proto` a request's `schema.location` reads from, when it names one: the file Send loads.
pub fn request_proto(request_file_path: &str, request: &Yaml) -> Option<String> {
    schema_location(request)
        .filter(|location| !location.is_empty())
        .map(|location| schema_path_for(location, request_file_path))
}

/// Every method every loadable spec declares, sorted by `method_path`, and why any spec is
/// missing from it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProtoIndex {
    pub methods: Vec<ProtoMethod>,
    pub warnings: Vec<String>,
    /// Each proto read, in the order read, and how it stood: what the picker groups its methods
    /// under and shows a failure on. Not recorded: the TypeScript had only `warnings`.
    #[serde(skip)]
    pub sources: Vec<ProtoSource>,
}

/// Why a proto is in the index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProtoOrigin {
    /// `.postman/resources.yaml` declares it.
    Declared,
    /// The request's own `schema.location`, undeclared (record 084).
    Request,
    /// A walk of the checkout found it, because the workspace declares nothing.
    Found,
}

/// One proto the index read: its methods, or why it has none, as the Protos pane's row says it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProtoSource {
    pub origin: ProtoOrigin,
    pub health: SpecHealth,
}

/// One loaded spec as proto-loader's package definition would list it.
struct Package {
    schema: Schema,
    /// Package-level services, in the flat map's order.
    services: Vec<String>,
    /// Package-level messages, in the flat map's order: what `qualify` matches against.
    messages: Vec<String>,
    /// Package-level messages and enums by full name: the only types a reference can reach.
    flat: HashMap<String, Flat>,
}

#[derive(Clone)]
enum Flat {
    Message(MessageDescriptor),
    Enum(EnumDescriptor),
}

/// One spec's loaded state, kept until the file's mtime moves.
pub(crate) struct CachedSpec {
    /// `None` when the spec could not be stat'd, so the next call retries.
    pub(crate) mtime: Option<SystemTime>,
    /// What it was compiled with: a dir declared or undeclared since compiles it again.
    include_dirs: Vec<String>,
    package: Option<Package>,
    pub(crate) methods: Vec<ProtoMethod>,
    warning: Option<String>,
    /// Why the spec did not load, with the place it points at; `None` when it loaded or could
    /// not be stat'd.
    pub(crate) failure: Option<ProtoLoadError>,
}

/// Where a request's schema stands: what its `schema.location` names, and whether that loads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaState {
    /// The `.proto` loads.
    Loaded,
    /// `schema.location` names a file that is not there.
    Missing,
    /// The `.proto` is there and does not load: a parse error, a missing import.
    Broken,
    /// No `schema.location`: the embedded `methodDescriptor` is the schema.
    Descriptor,
    /// Neither a `schema.location` nor a `methodDescriptor`.
    Absent,
}

/// A request's schema as the method bar shows it, read through the same cache as the picker.
#[derive(Debug, Clone)]
pub struct SchemaReport {
    pub state: SchemaState,
    /// The `.proto` it names, as Send resolves it.
    pub file: Option<String>,
    /// `.postman/resources.yaml` declares `file`.
    pub declared: bool,
    /// A missing or broken `.proto` with a descriptor to fall back to: Send still works.
    pub fallback: bool,
    /// `pkg.Service.Method` of the schema Send would use.
    pub methods: Vec<String>,
    /// Those of `methods` that take a stream of messages; a descriptor names none.
    pub request_streams: Vec<String>,
    /// Why `file` cannot be used, as Send would say it.
    pub failure: Option<PremanError>,
}

/// `ProtoCache`: one per open workspace, reloading a spec only when its mtime moves.
pub struct ProtoCache {
    pub(crate) root: String,
    specs: IndexMap<String, CachedSpec>,
    /// Each gRPC request file's `.proto`, by file, until the file's mtime moves.
    pub(crate) requests: HashMap<String, (SystemTime, Option<String>)>,
    /// What [`find_proto_files`] found in the checkout, walked once per cache: a picker opened
    /// again must not walk the tree again. Dropped with the cache when a declaration is written.
    found: Option<Vec<String>>,
}

/// How many undeclared protos a workspace that declares none is offered: each is compiled for
/// its methods, so the count bounds the first open's cost too.
const FOUND_LIMIT: usize = 20;

impl ProtoCache {
    pub fn new(root: impl Into<String>) -> Self {
        Self {
            root: root.into(),
            specs: IndexMap::new(),
            requests: HashMap::new(),
            found: None,
        }
    }

    /// `index()`: the spec list is re-read every call; each spec reloads only when it changed.
    pub fn index(&mut self) -> Result<ProtoIndex, PremanError> {
        self.index_with(None)
    }

    /// [`index`](Self::index), plus the methods of `own`, a request's own `.proto`, when the
    /// workspace does not declare it: the picker then offers what that request already sends
    /// through, marked `undeclared`. A missing `own` adds nothing; Send reports it.
    pub fn index_with(&mut self, own: Option<&str>) -> Result<ProtoIndex, PremanError> {
        self.index_from(own, false)
    }

    /// The method picker's index: [`index_with`](Self::index_with), and when the workspace
    /// declares no proto, the methods of the first protos found in its checkout, marked
    /// `undeclared` as `own`'s are, so choosing one offers to declare it.
    pub fn picker_index(&mut self, own: Option<&str>) -> Result<ProtoIndex, PremanError> {
        self.index_from(own, true)
    }

    fn index_from(&mut self, own: Option<&str>, scan: bool) -> Result<ProtoIndex, PremanError> {
        let resources = load_resources(&require_workspace(&self.root)?)?;
        let own = own.filter(|own| {
            !resources.specs.iter().any(|spec| spec == own) && std::path::Path::new(own).is_file()
        });
        let found: Vec<String> = if scan && resources.specs.is_empty() {
            self.found()
                .into_iter()
                .filter(|file| own != Some(file.as_str()))
                .collect()
        } else {
            Vec::new()
        };
        self.specs.retain(|spec, _| {
            resources.specs.contains(spec) || own == Some(spec.as_str()) || found.contains(spec)
        });

        let read: Vec<(String, ProtoOrigin)> = resources
            .specs
            .iter()
            .map(|spec| (spec.clone(), ProtoOrigin::Declared))
            .chain(own.map(|own| (own.to_owned(), ProtoOrigin::Request)))
            .chain(found.into_iter().map(|file| (file, ProtoOrigin::Found)))
            .collect();
        let mut methods = Vec::new();
        let mut warnings = Vec::new();
        let mut sources = Vec::with_capacity(read.len());
        for (spec, origin) in read {
            let include_dirs = resources.include_dirs_for(&spec);
            let cached = self.load(&spec, &include_dirs);
            let undeclared = origin != ProtoOrigin::Declared;
            methods.extend(cached.methods.iter().map(|method| ProtoMethod {
                undeclared,
                ..method.clone()
            }));
            warnings.extend(cached.warning.clone());
            sources.push(ProtoSource {
                health: spec_health(&spec, cached, include_dirs),
                origin,
            });
        }
        methods.sort_by(|a, b| locale_compare(&a.method_path, &b.method_path));
        Ok(ProtoIndex {
            methods,
            warnings,
            sources,
        })
    }

    /// The checkout's protos, or the workspace's when it is not in one: where a spec declared
    /// from this workspace would most likely live.
    fn found(&mut self) -> Vec<String> {
        let root = &self.root;
        self.found
            .get_or_insert_with(|| {
                let dir = repo_root_for(root).unwrap_or_else(|| root.clone());
                find_proto_files(&dir, FOUND_LIMIT)
            })
            .clone()
    }

    /// `skeleton(methodPath, tokens)`: a JSON request body, with a string field named after a
    /// token written as `{{token}}`.
    pub fn skeleton<S: AsRef<str>>(
        &mut self,
        method_path: &str,
        tokens: &[S],
    ) -> Result<String, PremanError> {
        let (service_name, method_name) = split_method_path(method_path)?;
        let index = self.index()?;
        let found = self.specs.values().find_map(|cached| {
            let package = cached.package.as_ref()?;
            let service = package.schema.service(&service_name)?;
            let method = service.methods().find(|m| m.name() == method_name)?;
            Some((package, method.input()))
        });
        let Some((package, input)) = found else {
            let mut details: Vec<String> = if index.methods.is_empty() {
                vec![NO_METHODS.to_owned()]
            } else {
                std::iter::once(AVAILABLE_METHODS.to_owned())
                    .chain(index.methods.iter().map(|m| format!("  {}", m.method_path)))
                    .collect()
            };
            details.extend(index.warnings);
            return Err(PremanError::new(format!(
                "no declared spec defines {service_name}.{method_name}"
            ))
            .with_details(details));
        };
        let mut context = Skeleton {
            package,
            tokens: tokens.iter().map(|t| t.as_ref().to_owned()).collect(),
            visiting: HashSet::new(),
        };
        let name = qualify(package, &input, &service_name);
        Ok(stringify(&context.message(&input, &name), SKELETON_INDENT))
    }

    /// What the method bar shows for `request`, which lives at `request_file_path`: the schema
    /// Send would read, from its `schema.location`, or from `chosen` instead, a `.proto` picked
    /// for it and not written yet. A file is read through the cache, so the bar redrawing costs a
    /// stat.
    pub fn describe(
        &mut self,
        request_file_path: &str,
        request: &Yaml,
        chosen: Option<&str>,
    ) -> Result<SchemaReport, PremanError> {
        let resources = load_resources(&require_workspace(&self.root)?)?;
        let descriptor = descriptor_methods(request_file_path, request);
        let written = schema_location(request).filter(|location| !location.is_empty());
        let file = match chosen {
            Some(chosen) => Some(chosen.to_owned()),
            None => request_proto(request_file_path, request),
        };
        let (Some(file), Some(location)) = (file, chosen.or(written)) else {
            let state = if descriptor.is_some() {
                SchemaState::Descriptor
            } else {
                SchemaState::Absent
            };
            return Ok(SchemaReport {
                state,
                file: None,
                declared: false,
                fallback: false,
                methods: descriptor.unwrap_or_default(),
                request_streams: Vec::new(),
                failure: None,
            });
        };
        let declared = resources.specs.contains(&file);
        let mut request_streams = Vec::new();
        let (state, methods, failure) = if std::path::Path::new(&file).is_file() {
            let include_dirs = resources.include_dirs_for(&file);
            let cached = self.load(&file, &include_dirs);
            match (&cached.package, &cached.failure) {
                (Some(_), _) => {
                    request_streams = cached
                        .methods
                        .iter()
                        .filter(|m| m.request_stream)
                        .map(|m| m.method_path.clone())
                        .collect();
                    (
                        SchemaState::Loaded,
                        cached
                            .methods
                            .iter()
                            .map(|m| m.method_path.clone())
                            .collect(),
                        None,
                    )
                }
                (None, Some(cause)) => (
                    SchemaState::Broken,
                    Vec::new(),
                    Some(proto_load_failure(&file, &include_dirs, cause.clone())),
                ),
                (None, None) => (
                    SchemaState::Broken,
                    Vec::new(),
                    cached.warning.clone().map(PremanError::new),
                ),
            }
        } else {
            let failure = PremanError::new(format!("{SCHEMA_NOT_FOUND}{file}"))
                .with_details(missing_schema_hint(location, request_file_path));
            (SchemaState::Missing, Vec::new(), Some(failure))
        };
        let fallback = state != SchemaState::Loaded && descriptor.is_some();
        Ok(SchemaReport {
            state,
            file: Some(file),
            declared,
            fallback,
            methods: if fallback {
                descriptor.unwrap_or_default()
            } else {
                methods
            },
            request_streams,
            failure,
        })
    }

    pub(crate) fn load(&mut self, spec: &str, include_dirs: &[String]) -> &CachedSpec {
        let mtime = match std::fs::metadata(spec).and_then(|m| m.modified()) {
            Ok(mtime) => mtime,
            Err(error) => {
                // Reported rather than thrown: the other specs still have methods.
                let missing = CachedSpec {
                    mtime: None,
                    include_dirs: include_dirs.to_vec(),
                    package: None,
                    methods: Vec::new(),
                    warning: Some(format!(
                        "cannot read {spec}: Error: {}",
                        io_message(&error, "stat", spec)
                    )),
                    failure: None,
                };
                return self.store(spec, missing);
            }
        };
        if self.specs.get(spec).is_some_and(|cached| {
            cached.mtime == Some(mtime) && cached.include_dirs == include_dirs
        }) {
            return &self.specs[spec];
        }
        let fresh = match load_proto_file(spec, include_dirs) {
            Ok(schema) => {
                let package = Package::new(schema);
                CachedSpec {
                    mtime: Some(mtime),
                    include_dirs: include_dirs.to_vec(),
                    methods: package.methods(spec),
                    package: Some(package),
                    warning: None,
                    failure: None,
                }
            }
            // One unloadable spec must not cost the others their methods.
            Err(cause) => CachedSpec {
                mtime: Some(mtime),
                include_dirs: include_dirs.to_vec(),
                package: None,
                methods: Vec::new(),
                warning: Some(format!("cannot load {spec}: {cause}")),
                failure: Some(cause),
            },
        };
        self.store(spec, fresh)
    }

    /// `Map.set`: a key already present keeps its place.
    fn store(&mut self, spec: &str, cached: CachedSpec) -> &CachedSpec {
        let (index, _) = self.specs.insert_full(spec.to_owned(), cached);
        &self.specs[index]
    }
}

impl Package {
    /// The flat map proto-loader builds: protobufjs loads the main file, then each import
    /// depth first, creating namespaces as packages first appear; only package-level services,
    /// messages and enums are entries.
    fn new(schema: Schema) -> Self {
        let pool = schema.pool().clone();
        let files: Vec<FileDescriptor> = pool.files().collect();
        let imported: HashSet<String> = files
            .iter()
            .flat_map(|f| f.dependencies().map(|d| d.name().to_owned()))
            .collect();
        let mut order = Vec::new();
        if let Some(main) = files.iter().rev().find(|f| !imported.contains(f.name())) {
            visit(main, &mut order);
        }

        let mut tree = Namespace::default();
        for file in &order {
            let mut scope = &mut tree;
            let package = file.package_name();
            if !package.is_empty() {
                for segment in package.split(NAME_SEPARATOR) {
                    scope = scope.child(segment);
                }
            }
            let entries = file
                .messages()
                .map(|m| (m.name().to_owned(), Entry::Message))
                .chain(file.enums().map(|e| (e.name().to_owned(), Entry::Enum)))
                .chain(
                    file.services()
                        .map(|s| (s.name().to_owned(), Entry::Service)),
                );
            for (name, entry) in entries {
                scope
                    .entries
                    .entry(name)
                    .or_default()
                    .entry
                    .get_or_insert(entry);
            }
        }

        let mut package = Package {
            schema,
            services: Vec::new(),
            messages: Vec::new(),
            flat: HashMap::new(),
        };
        tree.walk("", &mut |name, entry| match entry {
            Entry::Service => package.services.push(name.to_owned()),
            Entry::Message => {
                if let Some(message) = pool.get_message_by_name(name) {
                    package.messages.push(name.to_owned());
                    package.flat.insert(name.to_owned(), Flat::Message(message));
                }
            }
            Entry::Enum => {
                if let Some(enumeration) = pool.get_enum_by_name(name) {
                    package
                        .flat
                        .insert(name.to_owned(), Flat::Enum(enumeration));
                }
            }
        });
        package
    }

    /// `methodsIn`: every unary and streaming method, in the flat map's order.
    fn methods(&self, spec: &str) -> Vec<ProtoMethod> {
        let mut methods = Vec::new();
        for service_name in &self.services {
            let Some(service) = self.schema.service(service_name) else {
                continue;
            };
            for method in service.methods() {
                methods.push(ProtoMethod {
                    method_path: format!("{service_name}{NAME_SEPARATOR}{}", method.name()),
                    service_name: service_name.clone(),
                    method_name: method.name().to_owned(),
                    spec: spec.to_owned(),
                    request_type: qualify(self, &method.input(), service_name),
                    response_type: qualify(self, &method.output(), service_name),
                    streaming: method.is_client_streaming() || method.is_server_streaming(),
                    request_stream: method.is_client_streaming(),
                    response_stream: method.is_server_streaming(),
                    undeclared: false,
                });
            }
        }
        methods
    }
}

fn visit(file: &FileDescriptor, order: &mut Vec<FileDescriptor>) {
    if order.iter().any(|seen| seen.name() == file.name()) {
        return;
    }
    order.push(file.clone());
    for dependency in file.dependencies() {
        visit(&dependency, order);
    }
}

#[derive(Clone, Copy)]
enum Entry {
    Service,
    Message,
    Enum,
}

/// A protobufjs namespace member: a type (which is a namespace too), a plain namespace, or
/// both when a package segment is named like a type. The flat map lists a type alone.
#[derive(Default)]
struct Node {
    entry: Option<Entry>,
    children: Namespace,
}

/// A protobufjs namespace: its members, in the order they were added.
#[derive(Default)]
struct Namespace {
    entries: IndexMap<String, Node>,
}

impl Namespace {
    fn child(&mut self, name: &str) -> &mut Namespace {
        &mut self.entries.entry(name.to_owned()).or_default().children
    }

    fn walk(&self, prefix: &str, out: &mut impl FnMut(&str, Entry)) {
        for (name, node) in &self.entries {
            let full = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}{NAME_SEPARATOR}{name}")
            };
            match node.entry {
                Some(entry) => out(&full, entry),
                None => node.children.walk(&full, out),
            }
        }
    }
}

/// `qualify`: the name proto-loader's caller recovers for a message it was handed bare, by
/// matching the last segment against the flat map, preferring the service's own package.
fn qualify(package: &Package, message: &MessageDescriptor, service_name: &str) -> String {
    let bare = message.name();
    let candidates: Vec<&String> = package
        .messages
        .iter()
        .filter(|key| last_segment(key) == bare)
        .collect();
    if candidates.len() <= 1 {
        return candidates
            .first()
            .map_or_else(|| bare.to_owned(), |c| (*c).clone());
    }
    let scope = format!("{}{NAME_SEPARATOR}", package_of(service_name));
    candidates
        .iter()
        .find(|key| key.starts_with(&scope))
        .unwrap_or(&candidates[0])
        .to_string()
}

fn last_segment(name: &str) -> &str {
    name.rfind(NAME_SEPARATOR)
        .map_or(name, |cut| &name[cut + 1..])
}

fn package_of(qualified: &str) -> &str {
    qualified
        .rfind(NAME_SEPARATOR)
        .map_or("", |cut| &qualified[..cut])
}

/// `util.ucFirst`.
fn uc_first(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// What a field's type resolved to, as `resolveReference` reports it.
enum Reference {
    Map,
    Message(String, MessageDescriptor),
    Enum(EnumDescriptor),
}

struct Skeleton<'a> {
    package: &'a Package,
    /// Keys a `{{token}}` can be written for.
    tokens: HashSet<String>,
    /// Message names on the path here, so a recursive type terminates.
    visiting: HashSet<String>,
}

impl Skeleton<'_> {
    /// The key Send reads a field by: a descriptor names bundled google fields as declared.
    fn key(&self, field: &FieldDescriptor) -> String {
        field_key(field, self.package.schema.is_proto_file())
    }

    fn message(&mut self, message: &MessageDescriptor, name: &str) -> Value {
        // A message that contains itself would otherwise recurse forever.
        if !self.visiting.insert(name.to_owned()) {
            return Value::Object(Map::new());
        }
        let mut out = Map::new();
        for field in message.fields() {
            let value = self.field(message, name, &field);
            out.insert(self.key(&field), value);
        }
        self.visiting.remove(name);
        Value::Object(out)
    }

    /// `fieldValue`: a repeated field gets one element, a map `{}`.
    fn field(
        &mut self,
        enclosing: &MessageDescriptor,
        name: &str,
        field: &FieldDescriptor,
    ) -> Value {
        if field.is_map() {
            return Value::Object(Map::new());
        }
        let one = self.single(enclosing, name, field);
        if field.is_list() {
            Value::Array(vec![one])
        } else {
            one
        }
    }

    fn single(
        &mut self,
        enclosing: &MessageDescriptor,
        name: &str,
        field: &FieldDescriptor,
    ) -> Value {
        let key = self.key(field);
        if field.is_group() {
            return Value::Null;
        }
        let type_name = match field.kind() {
            Kind::String if self.tokens.contains(&key) => {
                return Value::String(format!("{{{{{key}}}}}"));
            }
            Kind::String | Kind::Bytes => return Value::String(String::new()),
            Kind::Bool => return Value::Bool(false),
            Kind::Double
            | Kind::Float
            | Kind::Int32
            | Kind::Uint32
            | Kind::Sint32
            | Kind::Fixed32
            | Kind::Sfixed32 => return Value::from(0),
            // `longs: String` keeps a 19-digit id lossless, so the zero is a string too.
            Kind::Int64 | Kind::Uint64 | Kind::Sint64 | Kind::Fixed64 | Kind::Sfixed64 => {
                return Value::String("0".to_owned());
            }
            Kind::Message(to) => shortname(enclosing, to.full_name(), Some(&to)),
            Kind::Enum(to) => shortname(enclosing, to.full_name(), None),
        };
        match self.resolve(enclosing, name, &type_name) {
            // An import this index could not follow: `null` is obviously a hole.
            None => Value::Null,
            Some(Reference::Enum(enumeration)) => Value::String(zero_enum_value(&enumeration)),
            Some(Reference::Map) => Value::Object(Map::new()),
            Some(Reference::Message(full, message)) => self.message(&message, &full),
        }
    }

    /// `resolveReference`: the enclosing message's own nested types first (map entries ahead of
    /// declared ones, as the descriptor lists them), then each scope outwards over the flat map.
    fn resolve(
        &self,
        enclosing: &MessageDescriptor,
        name: &str,
        type_name: &str,
    ) -> Option<Reference> {
        if enclosing
            .fields()
            .any(|f| f.is_map() && uc_first(&field_key(&f, true)) == type_name)
        {
            return Some(Reference::Map);
        }
        if let Some(nested) = enclosing
            .child_messages()
            .find(|m| !m.is_map_entry() && m.name() == type_name)
        {
            return Some(Reference::Message(
                format!("{name}{NAME_SEPARATOR}{type_name}"),
                nested,
            ));
        }
        let mut scope = Some(name);
        while let Some(current) = scope {
            let full = if current.is_empty() {
                type_name.to_owned()
            } else {
                format!("{current}{NAME_SEPARATOR}{type_name}")
            };
            match self.package.flat.get(&full) {
                Some(Flat::Message(message)) if message.is_map_entry() => {
                    return Some(Reference::Map);
                }
                Some(Flat::Message(message)) => {
                    return Some(Reference::Message(full, message.clone()));
                }
                Some(Flat::Enum(enumeration)) => return Some(Reference::Enum(enumeration.clone())),
                None => {}
            }
            scope = parent_scope(current);
        }
        None
    }
}

/// The next scope out, ending at the root; `None` once the root has been tried.
fn parent_scope(scope: &str) -> Option<&str> {
    if scope.is_empty() {
        return None;
    }
    Some(scope.rfind(NAME_SEPARATOR).map_or("", |cut| &scope[..cut]))
}

/// protobufjs `shortname(field.parent, field.resolvedType)`: the target's full name less the
/// leading segments it shares with the field's message. For a message target a segment stops
/// the stripping when looking it up from the target finds something other than the target.
fn shortname(from: &MessageDescriptor, to: &str, target: Option<&MessageDescriptor>) -> String {
    let from_name = from.full_name();
    let from_path: Vec<&str> = std::iter::once("")
        .chain(from_name.split(NAME_SEPARATOR))
        .collect();
    let to_path: Vec<&str> = std::iter::once("")
        .chain(to.split(NAME_SEPARATOR))
        .collect();
    let last = to_path.len() - 1;
    let (mut i, mut j) = (0, 0);
    while i < from_path.len() && j < last && from_path[i] == to_path[j] {
        let segment = from_path[i];
        i += 1;
        if let Some(target) = target
            && !segment.is_empty()
            && shadows(target, segment)
        {
            break;
        }
        j += 1;
    }
    to_path[j..].join(".")
}

/// `target.lookup(segment, true)` finding anything but the target: a package-less type of that
/// name, or a field, oneof or nested declaration of that name anywhere inside the target.
fn shadows(target: &MessageDescriptor, segment: &str) -> bool {
    let pool = target.parent_pool();
    let root_level = pool
        .get_message_by_name(segment)
        .is_some_and(|m| m.full_name() != target.full_name())
        || pool.get_enum_by_name(segment).is_some();
    root_level || declares(target, segment)
}

fn declares(message: &MessageDescriptor, segment: &str) -> bool {
    let own = message.fields().any(|f| field_key(&f, true) == segment)
        || message.oneofs().any(|o| o.name() == segment)
        || message
            .child_messages()
            .any(|m| !m.is_map_entry() && m.name() == segment)
        || message.child_enums().any(|e| e.name() == segment)
        || message.child_extensions().any(|e| e.name() == segment);
    own || message
        .child_messages()
        .filter(|m| !m.is_map_entry())
        .any(|m| declares(&m, segment))
}

/// A proto3 enum's zero value, the only value a skeleton can honestly choose.
fn zero_enum_value(enumeration: &EnumDescriptor) -> String {
    // The declared order, aliases included: the descriptor's own list, not the pool's view.
    let values = &enumeration.enum_descriptor_proto().value;
    values
        .iter()
        .find(|v| v.number() == ENUM_ZERO)
        .or_else(|| values.first())
        .map(|v| v.name().to_owned())
        .unwrap_or_default()
}
