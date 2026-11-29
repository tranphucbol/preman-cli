//! `command/grpcurl.ts`: a resolved gRPC call as `grpcurl` words.

use core_grpc_rs::port::call::ResolvedGrpcCall;
use core_grpc_rs::port::schema::SchemaSource;
use core_protobuf_rs::json::stringify;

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

/// `renderGrpcurl`; `include_dirs_for` is `Resources.includeDirsFor`, asked only when there is
/// a `.proto` to ask about.
pub fn render_grpcurl(
    call: &ResolvedGrpcCall,
    certs: &CommandCerts,
    include_dirs_for: &dyn Fn(&str) -> Vec<String>,
) -> CommandWords {
    let mut unexpressed = Vec::new();
    let mut warnings = Vec::new();
    let mut words = vec![
        GRPCURL_COMMAND.to_owned(),
        DATA_FLAG.to_owned(),
        stringify(&call.message, MESSAGE_INDENT),
    ];
    for entry in &call.metadata {
        words.push(HEADER_FLAG.to_owned());
        words.push(format!("{}{HEADER_SEPARATOR}{}", entry.key, entry.value));
    }
    cert_words(certs, call.target.tls, &mut words);
    match (&call.method.source, &call.method.proto_path) {
        (SchemaSource::ProtoFile, Some(proto_path)) => {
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
    words.push(
        [
            call.method.service_name.as_str(),
            call.method.method_name.as_str(),
        ]
        .join(WIRE_SEPARATOR),
    );
    CommandWords {
        words,
        unexpressed,
        warnings,
    }
}
