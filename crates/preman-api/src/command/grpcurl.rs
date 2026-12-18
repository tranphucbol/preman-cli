//! `command/grpcurl.ts`: a resolved gRPC call as `grpcurl` words.

use preman_grpc::call::{GrpcCallParts, ResolvedGrpcCall};
use preman_grpc::schema::{ResolvedMethod, SchemaSource};
use preman_grpc::target::GrpcTarget;
use preman_http::headers::KeyValue;
use preman_protobuf::json::stringify;
use serde_json::Value;

use super::plan::{CommandCerts, CommandWords, Unexpressed};

pub const GRPCURL_COMMAND: &str = "grpcurl";
const DATA_FLAG: &str = "-d";
const HEADER_FLAG: &str = "-H";
const PLAINTEXT_FLAG: &str = "-plaintext";
const INSECURE_FLAG: &str = "-insecure";
const CACERT_FLAG: &str = "-cacert";
const CERT_FLAG: &str = "-cert";
const KEY_FLAG: &str = "-key";
const PROTO_FLAG: &str = "-proto";
const IMPORT_PATH_FLAG: &str = "-import-path";
const HEADER_SEPARATOR: &str = ": ";
const WIRE_SEPARATOR: &str = "/";
const SCHEMA_FIELD: &str = "schema";
/// `JSON.stringify` without an indent: the message goes on one line.
const MESSAGE_INDENT: usize = 0;
/// grpcurl reads a client stream's messages from one `-d`, JSON objects one after another.
const STREAM_SEPARATOR: &str = " ";

pub const DESCRIPTOR_REASON: &str = "preman resolved this method from the request's embedded descriptor, and grpcurl needs a .proto file";
pub const DESCRIPTOR_WARNING: &str =
    "the command will not run as written: grpcurl has no schema for this method";
pub const LOCAL_PATHS_WARNING: &str = "-proto and -import-path are paths on this machine";

fn cert_words(certs: &CommandCerts, tls: bool, words: &mut Vec<String>) {
    if !tls {
        // The remaining flags are about verifying a TLS peer there is none of.
        words.push(PLAINTEXT_FLAG.to_owned());
        return;
    }
    if certs.insecure {
        words.push(INSECURE_FLAG.to_owned());
    }
    for (flag, path) in [
        (CACERT_FLAG, &certs.extra_ca_certs),
        (CERT_FLAG, &certs.client_cert),
        (KEY_FLAG, &certs.client_key),
    ] {
        if let Some(path) = path {
            words.extend([flag.to_owned(), path.clone()]);
        }
    }
}

/// What a `grpcurl` line is made of: a resolved call, or the parts of one whose schema the
/// server is asked for.
pub struct GrpcurlCall<'a> {
    target: &'a GrpcTarget,
    metadata: &'a [KeyValue],
    message: &'a Value,
    service: &'a str,
    method: &'a str,
    /// `None` when the request asks the server for its schema (plan 037, decision 14): grpcurl
    /// reflects when it is given no `-proto`, so there is nothing to say about one.
    resolved: Option<&'a ResolvedMethod>,
}

impl<'a> From<&'a ResolvedGrpcCall> for GrpcurlCall<'a> {
    fn from(call: &'a ResolvedGrpcCall) -> Self {
        Self {
            target: &call.target,
            metadata: &call.metadata,
            message: &call.message,
            service: &call.method.service_name,
            method: &call.method.method_name,
            resolved: Some(&call.method),
        }
    }
}

impl<'a> GrpcurlCall<'a> {
    /// A reflected call's parts, with the service and method its `methodPath` names.
    pub fn reflected(parts: &'a GrpcCallParts, service: &'a str, method: &'a str) -> Self {
        Self {
            target: &parts.target,
            metadata: &parts.metadata,
            message: &parts.message,
            service,
            method,
            resolved: None,
        }
    }
}

/// The `-d` value: a client- or bidi-streaming request's array is its messages in order. With
/// no schema to ask, an array is read as a stream, the one shape preman sends it as.
fn data(call: &GrpcurlCall<'_>) -> String {
    let request_stream = call
        .resolved
        .is_none_or(|method| method.definition.request_stream);
    match call.message {
        Value::Array(messages) if request_stream => messages
            .iter()
            .map(|message| stringify(message, MESSAGE_INDENT))
            .collect::<Vec<_>>()
            .join(STREAM_SEPARATOR),
        message => stringify(message, MESSAGE_INDENT),
    }
}

/// `renderGrpcurl`; `include_dirs_for` is `Resources.includeDirsFor`, asked only when there is
/// a `.proto` to ask about.
pub fn render_grpcurl(
    call: &GrpcurlCall<'_>,
    certs: &CommandCerts,
    include_dirs_for: &dyn Fn(&str) -> Vec<String>,
) -> CommandWords {
    let mut unexpressed = Vec::new();
    let mut warnings = Vec::new();
    let mut words = vec![GRPCURL_COMMAND.to_owned(), DATA_FLAG.to_owned(), data(call)];
    for entry in call.metadata {
        words.push(HEADER_FLAG.to_owned());
        words.push(format!("{}{HEADER_SEPARATOR}{}", entry.key, entry.value));
    }
    cert_words(certs, call.target.tls, &mut words);
    match call
        .resolved
        .map(|method| (&method.source, &method.proto_path))
    {
        None => {}
        Some((SchemaSource::ProtoFile, Some(proto_path))) => {
            words.extend([PROTO_FLAG.to_owned(), proto_path.clone()]);
            for dir in include_dirs_for(proto_path) {
                words.extend([IMPORT_PATH_FLAG.to_owned(), dir]);
            }
            warnings.push(LOCAL_PATHS_WARNING.to_owned());
        }
        _ => {
            unexpressed.push(Unexpressed::new(SCHEMA_FIELD, DESCRIPTOR_REASON));
            warnings.push(DESCRIPTOR_WARNING.to_owned());
        }
    }
    words.push(call.target.authority.clone());
    words.push([call.service, call.method].join(WIRE_SEPARATOR));
    CommandWords {
        words,
        unexpressed,
        warnings,
    }
}
