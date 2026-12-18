//! `grpc/schema.ts`: a `methodPath` resolved to an invocable method, from the `.proto` on disk
//! or the descriptor embedded in the request. The protobufjs side (loading, conversion) is
//! preman-protobuf.

use preman_errors::{PremanError, SourceLocation};
use preman_http::headers::js_trim;
use preman_protobuf::{Method, ProtoLoadError, Schema, base64, jsval};
use preman_workspace::atomic::bundled_proto_root;
use preman_workspace::links::{repo_root_for, shared_proto_root};
use preman_workspace::path;
use preman_workspace::resources::resolve_declared_spec;
use serde_json::Value;

const METHOD_PATH_DETAIL: &str = "expected <package>.<Service>.<Method>";
const DESCRIPTOR_WARNING: &str =
    "using the descriptor embedded in the request; it may be stale or partial";
const AVAILABLE: &str = "available methods:";
const INCLUDE_DIRS_TRIED: &str = "include dirs tried:";
const BUNDLED_PROTOS: &str = "(bundled google protos)";
const MISSING_DIR: &str = " (does not exist)";
/// `preman lint`'s hint for the same broken link, so `run` and `lint` say one thing.
const MISSING_SCHEMA_HINT: &str =
    "correct the path, or run `preman protos` to see which links are missing";
const NODE_BUFFER_ERROR: &str = "The first argument must be of type string or an instance of Buffer, ArrayBuffer, or Array or an Array-like Object. Received";

/// The `schema.source` a request names to read its schema from the server. Preman's spelling
/// until Postman's is known: Postman writes `file` and `api` there.
pub const REFLECTION_SOURCE: &str = "reflection";

/// Whether a request's `schema` block asks for server reflection.
pub fn is_reflection_schema(schema: Option<&preman_yaml::Value>) -> bool {
    schema
        .and_then(|schema| schema.get("source"))
        .and_then(preman_yaml::Value::as_str)
        == Some(REFLECTION_SOURCE)
}

/// `SchemaSource`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaSource {
    ProtoFile,
    Descriptor,
    /// Asked of the server when the call runs, and never written to a file.
    Reflection,
}

impl SchemaSource {
    pub fn name(self) -> &'static str {
        match self {
            Self::ProtoFile => "proto-file",
            Self::Descriptor => "descriptor",
            Self::Reflection => "reflection",
        }
    }
}

/// `ResolvedMethod`.
#[derive(Debug, Clone)]
pub struct ResolvedMethod {
    pub service_name: String,
    pub method_name: String,
    pub definition: Method,
    pub source: SchemaSource,
    /// The `.proto` this method was loaded from; `None` when it came from the descriptor.
    pub proto_path: Option<String>,
    pub warnings: Vec<String>,
}

/// `ResolveMethodOptions`; `include_dirs_for` is the TypeScript's resolver.
pub struct ResolveMethodOptions<'a> {
    pub request_file_path: &'a str,
    pub schema_location: Option<&'a str>,
    /// The request's `methodDescriptor`, as JSON: the schema makes it a string, and a JS-falsy
    /// value counts as absent.
    pub method_descriptor: Option<&'a Value>,
    pub method_path: &'a str,
    pub include_dirs_for: &'a dyn Fn(&str) -> Vec<String>,
    pub prefer_descriptor: bool,
}

/// `splitMethodPath`: both `pkg.Service.Method` and the wire form `/pkg.Service/Method`.
pub fn split_method_path(method_path: &str) -> Result<(String, String), PremanError> {
    let trimmed = js_trim(method_path);
    let trimmed = trimmed.strip_prefix('/').unwrap_or(trimmed);
    let unparsable = || PremanError::new(format!("cannot parse methodPath \"{method_path}\""));
    if trimmed.contains('/') {
        let mut parts = trimmed.split('/');
        let service = parts.next().unwrap_or_default();
        let method = parts.next().unwrap_or_default();
        if service.is_empty() || method.is_empty() {
            return Err(unparsable());
        }
        return Ok((service.to_owned(), method.to_owned()));
    }
    match trimmed.rfind('.') {
        Some(dot) if dot > 0 && dot + 1 < trimmed.len() => {
            Ok((trimmed[..dot].to_owned(), trimmed[dot + 1..].to_owned()))
        }
        _ => Err(unparsable().with_details([METHOD_PATH_DETAIL.to_owned()])),
    }
}

/// `isServiceDefinition`, over a package definition entry as JSON.
pub fn is_service_definition(entry: &Value) -> bool {
    if !jsval::is_object(entry) {
        return false;
    }
    let values: Vec<&Value> = match entry {
        Value::Object(map) => map.values().collect(),
        Value::Array(items) => items.iter().collect(),
        _ => return false,
    };
    !values.is_empty()
        && values
            .iter()
            .all(|v| jsval::is_object(v) && v.get("path").is_some_and(Value::is_string))
}

/// `listMethods`, over a package definition as JSON.
pub fn list_methods(pkg: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let entries: Vec<(String, &Value)> = match pkg {
        Value::Object(map) => map.iter().map(|(k, v)| (k.clone(), v)).collect(),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        _ => Vec::new(),
    };
    for (name, entry) in entries {
        if !is_service_definition(entry) {
            continue;
        }
        let methods: Vec<String> = match entry {
            Value::Object(map) => map.keys().cloned().collect(),
            Value::Array(items) => (0..items.len()).map(|i| i.to_string()).collect(),
            _ => Vec::new(),
        };
        out.extend(methods.into_iter().map(|m| format!("{name}.{m}")));
    }
    out.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    out
}

/// `schemaPathFor`: where a request's `schema.location` reads from on this machine (ADR 038/042).
pub fn schema_path_for(schema_location: &str, request_file_path: &str) -> String {
    let from = path::dirname(request_file_path);
    let located = if path::is_absolute(schema_location) {
        schema_location.to_owned()
    } else {
        path::resolve(&[&from, schema_location])
    };
    resolve_declared_spec(
        &located,
        &shared_proto_root(),
        repo_root_for(&from).as_deref(),
    )
    .path
}

/// The include dirs are an answer only when a file was not found: under a parse or check error
/// they bury the line and column the cause leads with (record 085). Public so `preman protos
/// --check` and `preman lint` compile a proto into the error Send gives (record 089).
pub fn load_from_proto_file(
    proto_path: &str,
    include_dirs: &[String],
) -> Result<Schema, PremanError> {
    preman_protobuf::load_proto_file(proto_path, include_dirs)
        .map_err(|cause| proto_load_failure(proto_path, include_dirs, cause))
}

/// Why `proto_path` did not load, as Send reports it: also what the method bar's proto chip
/// shows, so the two never disagree.
pub fn proto_load_failure(
    proto_path: &str,
    include_dirs: &[String],
    cause: ProtoLoadError,
) -> PremanError {
    let mut details = Vec::new();
    if cause.not_found {
        details.push(INCLUDE_DIRS_TRIED.to_owned());
        details.extend(
            include_dirs
                .iter()
                .map(|d| format!("  {}", include_dir_label(d))),
        );
        if let Some(suggestion) = &cause.suggestion {
            details.push(format!("did you mean \"{suggestion}\"?"));
        }
    }
    let location = cause.file.clone().map(|file| SourceLocation {
        file,
        line: cause.line,
        column: cause.column,
    });
    PremanError::new(format!("failed to load {proto_path}: {cause}"))
        .with_details(details)
        .with_location(location)
        .with_suggestion(cause.suggestion)
}

/// The protos preman ships are where the binary is installed or built; that path means nothing
/// to the reader and differs per machine. A dir that is not there is said so: a declared include
/// dir whose link this machine lacks is the usual reason an import is not found (record 090).
fn include_dir_label(dir: &str) -> String {
    if bundled_proto_root() == Some(dir) {
        BUNDLED_PROTOS.to_owned()
    } else if std::path::Path::new(dir).is_dir() {
        dir.to_owned()
    } else {
        format!("{dir}{MISSING_DIR}")
    }
}

/// Node's `ERR_INVALID_ARG_TYPE` for `Buffer.from` of a value it cannot read.
fn buffer_type_error(value: &Value) -> String {
    let received = match value {
        Value::Bool(b) => format!("type boolean ({b})"),
        Value::Number(_) => format!(
            "type number ({})",
            jsval::as_number(value).map_or_else(String::new, preman_yaml::value::number_to_string)
        ),
        _ => "an instance of Object".to_owned(),
    };
    format!("{NODE_BUFFER_ERROR} {received}")
}

/// `loadFromDescriptor`; `why_not` is why the `.proto` was not used.
fn load_from_descriptor(descriptor: &Value, why_not: &[String]) -> Result<Schema, PremanError> {
    let (bytes, length) = match descriptor {
        Value::String(text) => (base64::node_decode(text), text.encode_utf16().count()),
        Value::Array(items) => {
            let bytes = items
                .iter()
                .map(|v| (jsval::to_uint32(jsval::to_number(v)) & 0xff) as u8)
                .collect();
            (bytes, items.len())
        }
        other => {
            return Err(PremanError::new(format!(
                "methodDescriptor is not valid base64: {}",
                buffer_type_error(other)
            ))
            .with_details(why_not.to_vec()));
        }
    };
    if bytes.is_empty() {
        return Err(PremanError::new("methodDescriptor decoded to zero bytes")
            .with_details(why_not.to_vec()));
    }
    preman_protobuf::load_descriptor_set(&bytes).map_err(|cause| {
        let mut details = vec![format!(
            "the descriptor is {length} base64 characters and does not decode to a FileDescriptorSet"
        )];
        details.extend_from_slice(why_not);
        PremanError::new(format!("failed to load embedded methodDescriptor: {cause}"))
            .with_details(details)
    })
}

/// What `run` adds when `schema.location` names a file that is not there (record 085): what a
/// relative location is read from, and `preman lint`'s hint.
pub fn missing_schema_hint(declared: &str, request_file_path: &str) -> Vec<String> {
    let mut lines = Vec::new();
    if !path::is_absolute(declared) {
        lines.push(format!(
            "schema.location \"{declared}\" is relative to the request's folder {}",
            path::dirname(request_file_path)
        ));
    }
    lines.push(MISSING_SCHEMA_HINT.to_owned());
    lines
}

fn available(methods: impl IntoIterator<Item = String>) -> Vec<String> {
    std::iter::once(AVAILABLE.to_owned())
        .chain(methods.into_iter().map(|m| format!("  {m}")))
        .collect()
}

/// The schema a request reads its method from, before the method is looked up in it.
#[derive(Debug, Clone)]
pub struct ResolvedSchema {
    pub schema: Schema,
    pub source: SchemaSource,
    /// The `.proto` the schema was loaded from; `None` when it came from the descriptor.
    pub proto_path: Option<String>,
    pub warnings: Vec<String>,
}

/// `resolveMethod`: the `.proto` on disk first, the embedded descriptor when the file is missing
/// or does not load.
pub fn resolve_method(options: &ResolveMethodOptions<'_>) -> Result<ResolvedMethod, PremanError> {
    let (service_name, method_name) = split_method_path(options.method_path)?;
    let ResolvedSchema {
        schema,
        source,
        proto_path,
        warnings,
    } = resolve_schema(options)?;
    let definition = find_method(&schema, &service_name, &method_name)?;
    Ok(ResolvedMethod {
        service_name,
        method_name,
        definition,
        proto_path,
        source,
        warnings,
    })
}

/// [`resolve_method`] over a schema the server answered with (`crate::reflection`).
pub fn resolve_reflected_method(
    schema: &Schema,
    method_path: &str,
) -> Result<ResolvedMethod, PremanError> {
    let (service_name, method_name) = split_method_path(method_path)?;
    let definition = find_method(schema, &service_name, &method_name)?;
    Ok(ResolvedMethod {
        service_name,
        method_name,
        definition,
        proto_path: None,
        source: SchemaSource::Reflection,
        warnings: Vec::new(),
    })
}

/// The schema [`resolve_method`] reads from, with the same fallback and the same errors. Send and
/// Generate both start here, so a request that sends is a request whose message can be generated.
pub fn resolve_schema(options: &ResolveMethodOptions<'_>) -> Result<ResolvedSchema, PremanError> {
    let mut warnings = Vec::new();
    let descriptor = options.method_descriptor.filter(|d| jsval::truthy(d));
    let proto_path = options
        .schema_location
        .filter(|l| !l.is_empty())
        .map(|location| schema_path_for(location, options.request_file_path));

    let mut schema = None;
    match proto_path.as_deref() {
        Some(file) if !options.prefer_descriptor && std::path::Path::new(file).exists() => {
            match load_from_proto_file(file, &(options.include_dirs_for)(file)) {
                Ok(loaded) => schema = Some(loaded),
                Err(cause) if descriptor.is_some() => {
                    warnings.push(format!(
                        "could not load {file}, falling back to the embedded descriptor"
                    ));
                    warnings.push(format!("  {}", cause.message));
                }
                Err(cause) => return Err(cause),
            }
        }
        Some(file) if !options.prefer_descriptor => {
            warnings.push(format!("schema file not found: {file}"));
        }
        _ => {}
    }

    let (schema, source) = match (schema, descriptor) {
        (Some(schema), _) => (schema, SchemaSource::ProtoFile),
        (None, None) => {
            let location = match &proto_path {
                Some(file) => format!("schema.location resolved to {file}"),
                None => "request has no schema.location".to_owned(),
            };
            let mut details = vec![
                location,
                "and the request has no methodDescriptor to fall back to".to_owned(),
            ];
            if let (Some(file), Some(declared)) = (&proto_path, options.schema_location)
                && !std::path::Path::new(file).exists()
            {
                details.extend(missing_schema_hint(declared, options.request_file_path));
            }
            return Err(
                PremanError::new(format!("no usable schema for {}", options.method_path))
                    .with_details(details),
            );
        }
        (None, Some(descriptor)) => {
            let why_not = if warnings.is_empty() {
                vec![match &proto_path {
                    None => "the request has no schema.location".to_owned(),
                    Some(file) => format!("the .proto was not tried: {file}"),
                }]
            } else {
                warnings.clone()
            };
            let loaded = load_from_descriptor(descriptor, &why_not)?;
            warnings.push(DESCRIPTOR_WARNING.to_owned());
            (loaded, SchemaSource::Descriptor)
        }
    };
    Ok(ResolvedSchema {
        schema,
        proto_path: (source == SchemaSource::ProtoFile)
            .then_some(proto_path)
            .flatten(),
        source,
        warnings,
    })
}

/// A method of a loaded schema, or the error that lists what the schema does define.
pub fn find_method(
    schema: &Schema,
    service_name: &str,
    method_name: &str,
) -> Result<Method, PremanError> {
    let service = schema
        .service(service_name)
        .filter(|s| s.methods().len() > 0);
    let Some(service) = service else {
        return Err(PremanError::new(format!(
            "service \"{service_name}\" not found in the loaded schema"
        ))
        .with_details(available(schema.list_methods())));
    };
    schema.method(&service, method_name).ok_or_else(|| {
        PremanError::new(format!(
            "method \"{method_name}\" not found on {service_name}"
        ))
        .with_details(available(
            Schema::method_names(&service)
                .into_iter()
                .map(|m| format!("{service_name}.{m}")),
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQUEST: &str = "/ws/postman/collections/payment/Echo.request.yaml";

    fn resolve(location: &str) -> PremanError {
        resolve_method(&ResolveMethodOptions {
            request_file_path: REQUEST,
            schema_location: Some(location),
            method_descriptor: None,
            method_path: "test.echo.EchoService.Echo",
            include_dirs_for: &|_| Vec::new(),
            prefer_descriptor: false,
        })
        .expect_err("no schema to use")
    }

    #[test]
    fn given_a_relative_location_that_is_not_there_when_resolved_then_says_what_it_is_relative_to()
    {
        let error = resolve("./nope.proto");
        assert_eq!(
            error.details[2..],
            [
                "schema.location \"./nope.proto\" is relative to the request's folder /ws/postman/collections/payment"
                    .to_owned(),
                MISSING_SCHEMA_HINT.to_owned(),
            ]
        );
    }

    #[test]
    fn given_an_absolute_location_that_is_not_there_when_resolved_then_gives_only_the_hint() {
        let error = resolve("/nowhere/nope.proto");
        assert_eq!(error.details.len(), 3);
        assert_eq!(error.details[2], MISSING_SCHEMA_HINT);
    }

    #[test]
    fn given_the_bundled_root_when_listed_then_names_it_instead_of_its_path() {
        if let Some(root) = bundled_proto_root() {
            assert_eq!(include_dir_label(root), BUNDLED_PROTOS);
        }
        let here = env!("CARGO_MANIFEST_DIR");
        assert_eq!(include_dir_label(here), here);
    }

    #[test]
    fn given_an_include_dir_that_is_not_there_when_listed_then_says_so() {
        assert_eq!(
            include_dir_label("/nowhere/src/main/proto"),
            "/nowhere/src/main/proto (does not exist)"
        );
    }
}
