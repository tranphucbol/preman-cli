//! `import/grpcurl.ts`: a split `grpcurl` command line to the fields of a unary gRPC request.

use preman_errors::PremanError;
use preman_workspace::paths::sanitise_segment;
use serde::{Deserialize, Serialize};

use super::plan::{
    DroppedFlag, Flag, KeyValueEntry, drop_flag, require_value, strip_command, usage,
};
use super::text::js_trim;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedGrpcurl {
    /// The `host:port` authority, verbatim.
    pub url: String,
    /// `pkg.Service.Method`: grpcurl's slash is already a dot here.
    pub method_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub metadata: Vec<KeyValueEntry>,
    /// The `-proto` paths as written, in order.
    pub protos: Vec<String>,
    /// The `-import-path` values as written, in order. They are also in `dropped`: a request
    /// file has no field for them, so the planner only uses them to find a relative `-proto`
    /// (record 089). Not serialised, so the recorded parse results read as they were.
    #[serde(skip)]
    pub import_paths: Vec<String>,
    pub dropped: Vec<DroppedFlag>,
    pub warnings: Vec<String>,
}

const GRPCURL_COMMANDS: [&str; 2] = ["grpcurl", "grpcurl.exe"];
const SUBCOMMANDS: [&str; 2] = ["list", "describe"];
const FALLBACK_NAME: &str = "Imported request";

const FLAGS_WITH_VALUE: &[&str] = &[
    "d",
    "H",
    "rpc-header",
    "reflect-header",
    "proto",
    "protoset",
    "protoset-out",
    "import-path",
    "cacert",
    "cert",
    "key",
    "authority",
    "servername",
    "max-time",
    "connect-timeout",
    "keepalive-time",
    "user-agent",
    "format",
    "max-msg-sz",
];

const TLS_REASON: &str =
    "preman infers TLS from the target and layers certificates through --ssl-*";
const RUN_OPTION_REASON: &str = "a preman run option, not a request field";
const OUTPUT_REASON: &str = "output only";
const PROTOSET_REASON: &str = "preman declares .proto sources; pass -proto instead";
const INCLUDE_REASON: &str =
    "preman derives include dirs by climbing from the .proto to its checkout";
/// `-import-path`'s name without its dashes, as `dropped` may spell it with one or two.
pub const IMPORT_PATH_FLAG: &str = "import-path";
const NO_REPRESENTATION_REASON: &str = "a request file has no field for it";
const STDIN_BODY_REASON: &str = "reads the message from stdin";

fn drop_reason(name: &str) -> Option<&'static str> {
    Some(match name {
        "plaintext" | "insecure" | "cacert" | "cert" | "key" | "authority" | "servername" => {
            TLS_REASON
        }
        "max-time" | "connect-timeout" | "keepalive-time" => RUN_OPTION_REASON,
        "v" | "vv" | "verbose" | "emit-defaults" | "format-error" | "msg-template" | "format" => {
            OUTPUT_REASON
        }
        "protoset" | "protoset-out" => PROTOSET_REASON,
        "import-path" => INCLUDE_REASON,
        "unix" | "user-agent" | "max-msg-sz" | "allow-unknown-fields" | "expand-headers" => {
            NO_REPRESENTATION_REASON
        }
        _ => return None,
    })
}

/// `nameForMethod`: the method name on its own.
pub fn name_for_method(method_path: &str) -> String {
    if let Some(last) = method_path.split('.').rfind(|s| !s.is_empty())
        && let Ok(name) = sanitise_segment(last)
    {
        return name;
    }
    FALLBACK_NAME.to_string()
}

fn tokenise(words: &[String]) -> (Vec<Flag>, Vec<String>) {
    let mut flags = Vec::new();
    let mut positionals = Vec::new();
    let mut at = 0;

    while at < words.len() {
        let word = &words[at];
        at += 1;

        if !word.starts_with('-') || word == "-" || word == "--" {
            positionals.push(word.clone());
            continue;
        }

        let rest = word.strip_prefix("--").unwrap_or(&word[1..]);
        let (written, inline) = match rest.find('=') {
            Some(equals) => (&rest[..equals], Some(rest[equals + 1..].to_string())),
            None => (rest, None),
        };
        let takes_value = inline.is_none() && FLAGS_WITH_VALUE.contains(&written);
        let value = if takes_value {
            at += 1;
            words.get(at - 1).cloned()
        } else {
            inline
        };
        let name = match written {
            "d" => "data",
            "H" => "header",
            other => other,
        };
        flags.push(Flag {
            name: name.to_string(),
            spelling: format!("-{written}"),
            value,
        });
    }

    (flags, positionals)
}

#[derive(Default)]
struct GrpcurlState {
    message: Option<String>,
    metadata: Vec<KeyValueEntry>,
    protos: Vec<String>,
    import_paths: Vec<String>,
    dropped: Vec<DroppedFlag>,
    warnings: Vec<String>,
}

fn apply_header(state: &mut GrpcurlState, flag: &Flag) -> Result<(), PremanError> {
    let value = require_value(flag)?;
    let raw = js_trim(&value);
    let Some(colon) = raw.find(':') else {
        state.warnings.push(format!(
            "{} {raw} names no value and was ignored",
            flag.spelling
        ));
        return Ok(());
    };
    state.metadata.push(KeyValueEntry::new(
        js_trim(&raw[..colon]),
        js_trim(&raw[colon + 1..]),
    ));
    Ok(())
}

fn apply_flag(state: &mut GrpcurlState, flag: &Flag) -> Result<(), PremanError> {
    match flag.name.as_str() {
        "data" => {
            let value = require_value(flag)?;
            if js_trim(&value) == "@" {
                return Err(usage(
                    format!("{} @ reads the message from stdin", flag.spelling),
                    vec![
                        STDIN_BODY_REASON.into(),
                        "paste the message text instead".into(),
                    ],
                ));
            }
            state.message = Some(value);
            return Ok(());
        }
        // One metadata serves the call and its reflection (plan 037, decision 17), so a
        // reflection header joins the rest, and asking for reflection is what a paste with no
        // -proto already does (decision 21).
        "header" | "rpc-header" | "reflect-header" => return apply_header(state, flag),
        "use-reflection" => return Ok(()),
        "proto" => {
            state.protos.push(require_value(flag)?);
            return Ok(());
        }
        _ => {}
    }

    if let Some(reason) = drop_reason(&flag.name) {
        if FLAGS_WITH_VALUE.contains(&flag.name.as_str()) {
            let value = require_value(flag)?;
            if flag.name == IMPORT_PATH_FLAG {
                state.import_paths.push(value);
            }
        }
        drop_flag(&mut state.dropped, &flag.spelling, reason);
        return Ok(());
    }
    state.warnings.push(format!(
        "{} is not a flag preman knows; the request was imported without it",
        flag.spelling
    ));
    Ok(())
}

fn target_in(
    positionals: &[String],
    warnings: &mut Vec<String>,
) -> Result<(String, String), PremanError> {
    let (Some(url), Some(method)) = (positionals.first(), positionals.get(1)) else {
        let mut details: Vec<String> = positionals.iter().map(|w| format!("  {w}")).collect();
        details.push(
            "grpcurl invokes a call as `grpcurl [flags] host:port pkg.Service/Method`".into(),
        );
        return Err(usage(
            "the command names no address and method".into(),
            details,
        ));
    };
    for word in &positionals[2..] {
        warnings.push(format!(
            "\"{word}\" is not part of the request and was ignored"
        ));
    }
    let method_path = method
        .split('/')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(".");
    if !method_path.contains('.') {
        return Err(usage(
            format!("\"{method}\" does not name a service and a method"),
            vec!["expected pkg.Service/Method, which preman holds as pkg.Service.Method".into()],
        ));
    }
    Ok((url.clone(), method_path))
}

/// `parseGrpcurl`.
pub fn parse_grpcurl(words: &[String]) -> Result<ParsedGrpcurl, PremanError> {
    let (flags, positionals) = tokenise(strip_command(words, &GRPCURL_COMMANDS));

    if let Some(subcommand) = positionals
        .iter()
        .find(|word| SUBCOMMANDS.contains(&word.as_str()))
    {
        return Err(usage(
            format!("`{subcommand}` asks the server what it serves; it is not a request"),
            vec![
                "import an invocation instead: grpcurl [flags] host:port pkg.Service/Method".into(),
            ],
        ));
    }

    let mut state = GrpcurlState::default();
    for flag in &flags {
        apply_flag(&mut state, flag)?;
    }

    let (url, method_path) = target_in(&positionals, &mut state.warnings)?;
    Ok(ParsedGrpcurl {
        url,
        method_path,
        message: state.message,
        metadata: state.metadata,
        protos: state.protos,
        import_paths: state.import_paths,
        dropped: state.dropped,
        warnings: state.warnings,
    })
}
