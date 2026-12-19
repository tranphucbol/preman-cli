//! Port of `api/lint.ts`: every request in a workspace read, and the authored fields preman will
//! not honour reported, without sending anything.
//!
//! The rules are static twins of the runner's run-time warnings (`buildBody`, `applyAuth`): same
//! conditions, no variable store, no sockets. The duplication is deliberate and is the cost
//! recorded in repo ADR 057: a rule that drifts from its twin is a bug here, and every message
//! is byte-identical to the TypeScript's. Anything needing a resolved variable is left out: a
//! `{{token}}` may be set by a script in another request.

use std::path::PathBuf;

use preman_auth::credentials::{KAFKA_AUTH_TYPES, SUPPORTED_AUTH_TYPES};
use preman_errors::PremanError;
use preman_grpc::schema::{find_method, is_reflection_schema, split_method_path};
use preman_http::body::{
    FILE_MODE, FORM_DATA_MODE, GRAPHQL_MODE, RAW_MODE, URLENCODED_MODE, body_content_type,
};
use preman_json::mask_comments;
use preman_workspace::collections::{RequestEntry, list_requests};
use preman_workspace::discover::require_workspace;
use preman_workspace::files::resolve_auth;
use preman_workspace::links::{repo_root_for, shared_proto_root};
use preman_workspace::path;
use preman_workspace::paths::node_id_for;
use preman_workspace::request_file::{Protocol, RUNNABLE_KINDS, parse_request_file};
use preman_workspace::resources::{load_resources, resolve_declared_spec};
use preman_workspace::text::{exists, trim};
use preman_yaml::Value;
use serde::Serialize;

use preman_scripts::chain::{self, resolve_script_chain};
use preman_sql::bind::scan;
use preman_sql::{Dialect, TokenKind};
use preman_workspace::connections::load_connections;

use crate::code_mocks::{lint_code_mocks, report_of};
use crate::command::request_scripts;
use crate::spec_check::Compiled;
use crate::specs::{SpecsView, describe_specs_in, linked_location};
use crate::text_check::{TextKind, check_field};

/// `LINT_RULES`: stable identifiers, so a finding can be grepped for and a report diffed.
pub mod rules {
    pub const SHAPE: &str = "shape";
    pub const BODY_PARTS_MISSING: &str = "body-parts-missing";
    pub const BODY_PARTS_DISABLED: &str = "body-parts-disabled";
    pub const BODY_PARTS_IGNORED: &str = "body-parts-ignored";
    pub const BODY_PARTS_LEGACY: &str = "body-parts-legacy";
    pub const BODY_CONTENT_IGNORED: &str = "body-content-ignored";
    pub const BODY_CONTENT_NOT_TEXT: &str = "body-content-not-text";
    pub const BODY_TYPE_UNKNOWN: &str = "body-type-unknown";
    pub const BODY_FILE_MISSING: &str = "body-file-missing";
    pub const BODY_FILE_ABSENT: &str = "body-file-absent";
    pub const AUTH_TYPE_UNKNOWN: &str = "auth-type-unknown";
    pub const AUTH_HEADER_REPLACED: &str = "auth-header-replaced";
    pub const KIND_UNSUPPORTED: &str = "kind-unsupported";
    pub const GRPC_SCHEMA_ABSENT: &str = "grpc-schema-absent";
    pub const GRPC_SCHEMA_DESCRIPTOR_ONLY: &str = "grpc-schema-descriptor-only";
    pub const GRPC_SCHEMA_UNDECLARED: &str = "grpc-schema-undeclared";
    pub const GRPC_SCHEMA_REFLECTION: &str = "grpc-schema-reflection";
    pub const GRPC_METHOD_UNKNOWN: &str = "grpc-method-unknown";
    pub const GRPC_MESSAGE_ARRAY: &str = "grpc-message-array";
    pub const SPEC_ABSENT: &str = "spec-absent";
    pub const SPEC_LINKED_IN_WORKSPACE: &str = "spec-linked-in-workspace";
    pub const INCLUDE_DIR_ABSENT: &str = "include-dir-absent";
    pub const GRPC_SCHEMA_LINKED_IN_WORKSPACE: &str = "grpc-schema-linked-in-workspace";
    pub const MESSAGE_JSON_INVALID: &str = "message-json-invalid";
    pub const BODY_GRAPHQL_VARIABLES_INVALID: &str = "body-graphql-variables-invalid";
    pub const BODY_JSON_INVALID: &str = "body-json-invalid";
    pub const BODY_JSON_COMMENT: &str = "body-json-comment";
    pub const SCRIPT_SYNTAX: &str = "script-syntax";
    pub const KAFKA_AUTH_UNSUPPORTED: &str = "kafka-auth-unsupported";
    pub const KAFKA_READ_UNBOUNDED: &str = "kafka-read-unbounded";
    pub const KAFKA_READ_NO_TOPIC: &str = "kafka-read-no-topic";
    pub const KAFKA_PREMAN_FIELDS: &str = "kafka-preman-fields";
    pub const KAFKA_HEADER_REPEATED: &str = "kafka-header-repeated";
    pub const KAFKA_TOPIC_PATTERN: &str = "kafka-topic-pattern";
    pub const SQL_CONNECTION_UNKNOWN: &str = "sql-connection-unknown";
    pub const SQL_MULTIPLE_STATEMENTS: &str = "sql-multiple-statements";
    pub const SQL_TOKEN_IN_SELECT_LIST: &str = "sql-token-in-select-list";
    pub const MOCK_LEGACY: &str = "mock-legacy";
    pub const MOCK_MANIFEST: &str = "mock-manifest";
    pub const MOCK_NEEDS_NODE: &str = "mock-needs-node";
    pub const MOCK_IGNORED: &str = "mock-ignored";
    pub const MOCK_CONDITION_UNKNOWN: &str = "mock-condition-unknown";
}

/// `error` means the request cannot do what it says; `warning` means it will, but something the
/// author wrote is being dropped on the way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LintSeverity {
    Error,
    Warning,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LintFinding {
    pub rule: &'static str,
    pub severity: LintSeverity,
    /// Dotted path into the request document, or `None` for a workspace-level finding.
    /// Declared before `message`: `finding()` in `lint.ts` builds the object in this order,
    /// and `preman lint --json` prints it as built.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    pub message: String,
    /// What to do about it. Never empty: a finding nobody can act on is noise.
    pub remedy: String,
    /// Where in the field's text, for the findings that read the text. Absent on the rest, so a
    /// report without them prints as it always has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<LintAt>,
}

impl LintFinding {
    /// A finding about the workspace rather than one request's field.
    pub fn workspace(
        rule: &'static str,
        severity: LintSeverity,
        message: impl Into<String>,
        remedy: impl Into<String>,
    ) -> LintFinding {
        finding(rule, severity, None, message, remedy)
    }
}

/// A 1-based line and column in a field's text; the column counts UTF-16 code units.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct LintAt {
    pub line: u32,
    pub column: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LintedRequest {
    /// `collection/folder/name`, the same selector `preman run` takes.
    pub path: String,
    /// Posix-relative node id, for an editor that wants to open the file.
    pub file: String,
    pub findings: Vec<LintFinding>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LintReport {
    pub root: String,
    /// Workspace-wide findings: declared protos and the links they need.
    pub workspace: Vec<LintFinding>,
    /// Only the requests that have something to say. `checked` is the denominator.
    pub requests: Vec<LintedRequest>,
    pub checked: usize,
    pub errors: usize,
    pub warnings: usize,
}

const NO_AUTH: &str = "noauth";
const INHERIT_AUTH: &str = "inherit";
const KAFKA_CONSUMER_MODE: &str = "consumer";
const KAFKA_NEVER_STOP: &str = "never";
const SQL_CONNECTION_FIELD: &str = "connection";
const SQL_QUERY_FIELD: &str = "query";
/// What starts a Postman topic name that is a regular expression.
const KAFKA_TOPIC_PATTERN_PREFIX: char = '^';
const KAFKA_JSON_CONTENT: &str = "json";
const KAFKA_PARTS: [&str; 2] = ["key", "value"];
/// How many of a proto's methods a `grpc-method-unknown` remedy names before it stops.
const METHODS_SHOWN: usize = 5;
const AUTH_HEADER: &str = "authorization";
const AUTH_HEADER_SHOWN: &str = "Authorization";
const API_KEY_IN_QUERY: &str = "query";
const BEARER_TYPE: &str = "bearer";
const BASIC_TYPE: &str = "basic";
const TOKEN_OPEN: &str = "{{";
/// What the desktop writes for "no body"; core reaches the raw path with nothing to send.
const NO_BODY_MODE: &str = "none";
/// Which `body.<field>` each structured mode reads its payload out of, in `MODE_FIELDS` order.
const MODE_FIELDS: [(&str, &str); 4] = [
    (FORM_DATA_MODE, "formdata"),
    (URLENCODED_MODE, "urlencoded"),
    (FILE_MODE, "file"),
    (GRAPHQL_MODE, "graphql"),
];

/// Everything `buildBody` can reach without warning.
fn is_known_mode(mode: &str) -> bool {
    MODE_FIELDS.iter().any(|(m, _)| *m == mode)
        || [RAW_MODE, NO_BODY_MODE, ""].contains(&mode)
        || body_content_type(mode).is_some()
}

fn finding(
    rule: &'static str,
    severity: LintSeverity,
    field: Option<&str>,
    message: impl Into<String>,
    remedy: impl Into<String>,
) -> LintFinding {
    LintFinding {
        rule,
        severity,
        field: field.map(str::to_string),
        message: message.into(),
        remedy: remedy.into(),
        at: None,
    }
}

/// A path preman could not check statically, because a variable decides what it is.
fn is_templated(value: &str) -> bool {
    value.contains(TOKEN_OPEN)
}

fn resolve_against(base: &str, src: &str) -> String {
    path::resolve(&[base, src])
}

/// `String(value)` for a scalar that a template literal would interpolate.
fn shown(value: Option<&Value>) -> String {
    value
        .and_then(Value::js_string)
        .unwrap_or_else(|| "undefined".into())
}

/// One credential read without a store, only to name a header.
fn raw_credential<'a>(credentials: Option<&'a Value>, name: &str) -> Option<&'a str> {
    let found = match credentials? {
        Value::Seq(entries) => entries
            .iter()
            .find(|e| e.get("key").and_then(Value::as_str) == Some(name))?
            .get("value"),
        map => map.get(name),
    };
    found.and_then(Value::as_str)
}

/// Header keys as authored, lower-cased, from either the map or the list shape.
fn header_keys(source: Option<&Value>) -> Vec<String> {
    let keys: Vec<&str> = match source {
        Some(Value::Seq(entries)) => entries
            .iter()
            .filter_map(|e| e.get("key").and_then(Value::as_str))
            .collect(),
        Some(Value::Map(map)) => map.iter().map(|(k, _)| k.as_str()).collect(),
        _ => Vec::new(),
    };
    keys.into_iter()
        .map(|k| trim(k).to_lowercase())
        .filter(|k| !k.is_empty())
        .collect()
}

/// Which header the `auth` block will occupy, mirroring `renderAuth` and its two
/// unauthenticated fallbacks.
fn auth_header_name(auth: &Value, kind: &str) -> Option<String> {
    let credentials = auth.get("credentials");
    if kind == BEARER_TYPE {
        return raw_credential(credentials, "token")
            .filter(|t| !t.is_empty())
            .map(|_| AUTH_HEADER.to_string());
    }
    if kind == BASIC_TYPE {
        return Some(AUTH_HEADER.to_string());
    }
    let key = raw_credential(credentials, "key").filter(|k| !k.is_empty() && !is_templated(k))?;
    let target = trim(raw_credential(credentials, "in").unwrap_or_default()).to_lowercase();
    (target != API_KEY_IN_QUERY).then(|| trim(key).to_lowercase())
}

fn lint_auth(auth: Option<&Value>, headers: Option<&Value>) -> Vec<LintFinding> {
    let Some(auth) = auth else {
        return Vec::new();
    };
    let authored = auth.get("type").and_then(Value::as_str).unwrap_or_default();
    let kind = trim(authored).to_lowercase();
    if kind.is_empty() || kind == NO_AUTH {
        return Vec::new();
    }

    if !SUPPORTED_AUTH_TYPES.contains(&kind.as_str()) {
        return vec![finding(
            rules::AUTH_TYPE_UNKNOWN,
            LintSeverity::Error,
            Some("auth.type"),
            format!(
                "auth type \"{authored}\" is not supported; the request throws before it is sent"
            ),
            format!("use one of: {}", SUPPORTED_AUTH_TYPES.join(", ")),
        )];
    }

    // ADR 050: the block wins, so a header of the same name is authored for nothing.
    let Some(occupied) = auth_header_name(auth, &kind) else {
        return Vec::new();
    };
    if !header_keys(headers).contains(&occupied) {
        return Vec::new();
    }
    let shown = if occupied == AUTH_HEADER {
        AUTH_HEADER_SHOWN
    } else {
        &occupied
    };
    vec![finding(
        rules::AUTH_HEADER_REPLACED,
        LintSeverity::Warning,
        Some(&format!("headers.{shown}")),
        format!("{kind} auth replaces the authored \"{shown}\" header"),
        "delete the auth block to send the header instead, or delete the header",
    )]
}

/// Parts authored under a field the declared mode never reads.
fn lint_stray_parts(body: &Value, mode: &str) -> Vec<LintFinding> {
    let mode_shown = if mode.is_empty() {
        "not set".to_string()
    } else {
        format!("\"{mode}\"")
    };
    MODE_FIELDS
        .iter()
        .filter(|(owner, field)| *owner != mode && body.get(field).is_some())
        .map(|(owner, field)| {
            finding(
                rules::BODY_PARTS_IGNORED,
                LintSeverity::Warning,
                Some(&format!("body.{field}")),
                format!("body.{field} is never read because body.type is {mode_shown}"),
                format!("set body.type: {owner}, or delete body.{field}"),
            )
        })
        .collect()
}

fn items(value: Option<&Value>) -> &[Value] {
    match value {
        Some(Value::Seq(items)) => items,
        _ => &[],
    }
}

fn is_disabled(entry: &Value) -> bool {
    matches!(entry.get("disabled"), Some(Value::Bool(true)))
}

/// Where a form body's parts live: the v3 `body.content`, or preman's own `body.formdata` or
/// `body.urlencoded`, which wins when both are present, as it does in `buildBody`.
fn form_parts_field<'a>(
    body: &'a Value,
    legacy: &'static str,
) -> Option<(&'static str, &'a Value)> {
    body.get(legacy)
        .map(|parts| (legacy, parts))
        .or_else(|| body.get(CONTENT_FIELD).map(|parts| (CONTENT_FIELD, parts)))
}

/// The `src` paths of a file part: one path, or a list that sends a part per path.
fn file_sources(src: Option<&Value>) -> Vec<String> {
    let sources = match src {
        Some(Value::Seq(paths)) => paths.iter().map(|p| shown(Some(p))).collect(),
        Some(path) => vec![path.as_str().unwrap_or_default().to_string()],
        None => Vec::new(),
    };
    sources.into_iter().filter(|s| !s.is_empty()).collect()
}

/// The formdata parts themselves; disabled entries are skipped, as `multipartBody` skips them.
fn lint_form_data_entries(body: &Value, base: &str) -> Vec<LintFinding> {
    let mut findings = Vec::new();
    let Some((home, parts)) = form_parts_field(body, FORM_DATA_MODE) else {
        return findings;
    };
    for entry in items(Some(parts)) {
        if is_disabled(entry) || entry.get("type").and_then(Value::as_str) != Some("file") {
            continue;
        }
        let key = shown(entry.get("key"));
        let field = format!("body.{home}.{key}.src");
        let sources = file_sources(entry.get("src"));
        if sources.is_empty() {
            findings.push(finding(
                rules::BODY_FILE_MISSING,
                LintSeverity::Error,
                Some(&field),
                format!("formdata part \"{key}\" is a file with no src; the request throws before it is sent"),
                "add src, change type to text, or set disabled: true",
            ));
            continue;
        }
        for src in sources {
            if is_templated(&src) || exists(&resolve_against(base, &src)) {
                continue;
            }
            findings.push(finding(
                rules::BODY_FILE_ABSENT,
                LintSeverity::Error,
                Some(&field),
                format!("formdata part \"{key}\" names \"{src}\", which is not on disk"),
                "correct the path, or set disabled: true until the file exists",
            ));
        }
    }
    findings
}

/// The v3 schema has one home for a form's parts, `body.content`. preman still reads its own
/// `body.formdata` and `body.urlencoded`, but Postman drops both keys and sends no body, so a
/// request that only works in preman is worth a warning.
fn lint_form_home(body: &Value, legacy: &'static str, noun: &str) -> Vec<LintFinding> {
    if body.get(legacy).is_none() {
        return Vec::new();
    }
    let mut findings = Vec::new();
    if body.get(CONTENT_FIELD).is_some() {
        findings.push(finding(
            rules::BODY_CONTENT_IGNORED,
            LintSeverity::Warning,
            Some("body.content"),
            format!("body.content is ignored because body.{legacy} is present"),
            "delete body.content",
        ));
    }
    findings.push(finding(
        rules::BODY_PARTS_LEGACY,
        LintSeverity::Warning,
        Some(&format!("body.{legacy}")),
        format!(
            "body.{legacy} is preman's own key; Postman reads the {noun} from body.content and sends no body"
        ),
        format!("rename body.{legacy} to body.content"),
    ));
    findings
}

/// `type: formdata` reads its parts from `body.content`, or from preman's own `body.formdata`.
fn lint_form_data_body(body: &Value) -> Vec<LintFinding> {
    let mut findings = lint_form_home(body, FORM_DATA_MODE, "parts");
    let Some((home, parts)) = form_parts_field(body, FORM_DATA_MODE) else {
        findings.push(finding(
            rules::BODY_PARTS_MISSING,
            LintSeverity::Error,
            Some("body.content"),
            "body.type is formdata but body.content is absent: no body is sent",
            "add body.content with the parts to send",
        ));
        return findings;
    };
    if !matches!(parts, Value::Seq(_)) {
        // `readRequestBody` throws on a structured `content` it cannot read; anything else is
        // simply not a list, and the request goes out with no body.
        let throws = home == CONTENT_FIELD && matches!(parts, Value::Map(_));
        let shape = if matches!(parts, Value::Map(_)) {
            "a map"
        } else {
            "not a list"
        };
        let outcome = if throws {
            "the request throws before it is sent"
        } else {
            "no body is sent"
        };
        findings.push(finding(
            rules::BODY_PARTS_MISSING,
            LintSeverity::Error,
            Some(&format!("body.{home}")),
            format!("body.{home} is {shape}, but type formdata reads a list of parts: {outcome}"),
            format!("write body.{home} as a list of {{ key, type, value }} parts"),
        ));
        return findings;
    }
    let parts = items(Some(parts));
    if !parts.is_empty() && parts.iter().all(is_disabled) {
        findings.push(finding(
            rules::BODY_PARTS_DISABLED,
            LintSeverity::Warning,
            Some(&format!("body.{home}")),
            "every formdata part is disabled: no body is sent",
            "enable a part, or set body.type: none",
        ));
    }
    findings
}

const CONTENT_FIELD: &str = "content";
const MESSAGE_CONTENT_FIELD: &str = "message.content";
const ARRAY_OPEN: char = '[';
/// The one raw type whose content is meant to be JSON.
const JSON_MODE: &str = "json";

fn lint_body(request: &Value, base: &str) -> Vec<LintFinding> {
    let Some(body) = request.get("body") else {
        return Vec::new();
    };

    let mode = body
        .get("type")
        .and_then(Value::as_str)
        .map(|t| trim(t).to_lowercase())
        .unwrap_or_default();
    let mut findings = lint_stray_parts(body, &mode);
    let content = body.get("content");

    match mode.as_str() {
        FORM_DATA_MODE => {
            findings.extend(lint_form_data_body(body));
            findings.extend(lint_form_data_entries(body, base));
        }
        URLENCODED_MODE => {
            findings.extend(lint_form_home(body, URLENCODED_MODE, "fields"));
            if body.get(URLENCODED_MODE).is_none() && content.is_none() {
                findings.push(finding(
                    rules::BODY_PARTS_MISSING,
                    LintSeverity::Error,
                    Some("body.content"),
                    "body.type is urlencoded but no fields are declared: no body is sent",
                    "add body.content with the fields to send",
                ));
            }
        }
        FILE_MODE => {
            let src = body
                .get("file")
                .and_then(|f| f.get("src"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            if src.is_empty() {
                findings.push(finding(
                    rules::BODY_FILE_MISSING,
                    LintSeverity::Error,
                    Some("body.file.src"),
                    "body.type is file but body.file.src is absent: no body is sent",
                    "add body.file.src",
                ));
            } else if !is_templated(src) && !exists(&resolve_against(base, src)) {
                findings.push(finding(
                    rules::BODY_FILE_ABSENT,
                    LintSeverity::Error,
                    Some("body.file.src"),
                    format!("body.file.src names \"{src}\", which is not on disk"),
                    "correct the path",
                ));
            }
        }
        GRAPHQL_MODE => match body.get("graphql") {
            None => findings.push(finding(
                rules::BODY_PARTS_MISSING,
                LintSeverity::Error,
                Some("body.graphql"),
                "body.type is graphql but body.graphql is absent: no body is sent",
                "add body.graphql.query",
            )),
            Some(graphql) => {
                if let Some(variables) = graphql.get("variables").and_then(Value::as_str) {
                    findings.extend(lint_text(
                        TextKind::GraphqlVariables,
                        variables,
                        "body.graphql.variables",
                    ));
                }
            }
        },
        _ => lint_raw_body(content, &mode, &mut findings),
    }
    findings
}

/// The raw path. `readRequestBody` throws here rather than serialising a map nobody asked it to.
fn lint_raw_body(content: Option<&Value>, mode: &str, findings: &mut Vec<LintFinding>) {
    if let Some(shape @ (Value::Seq(_) | Value::Map(_))) = content {
        let shape = if matches!(shape, Value::Seq(_)) {
            "list"
        } else {
            "map"
        };
        findings.push(finding(
            rules::BODY_CONTENT_NOT_TEXT,
            LintSeverity::Error,
            Some("body.content"),
            format!("body.content is a {shape}, which is only legal for type urlencoded"),
            "write the payload as a string, or set body.type: urlencoded",
        ));
    }
    // Gated on there being content, because that is what the runner gates on.
    let has_content = content
        .and_then(Value::as_str)
        .is_some_and(|c| !c.is_empty());
    if has_content && !is_known_mode(mode) {
        findings.push(finding(
            rules::BODY_TYPE_UNKNOWN,
            LintSeverity::Warning,
            Some("body.type"),
            format!("body.type \"{mode}\" is not one preman knows; the content is sent with no generated Content-Type"),
            "use a known type, or set the Content-Type header yourself",
        ));
    }
    if mode == JSON_MODE
        && let Some(text) = content.and_then(Value::as_str)
    {
        findings.extend(lint_text(TextKind::HttpJsonBody, text, "body.content"));
    }
}

/// A text the runner parses, judged as it will judge it (record 123).
fn lint_text(kind: TextKind, text: &str, field: &str) -> Vec<LintFinding> {
    check_field(kind, text, field)
        .into_iter()
        .map(|found| LintFinding {
            rule: found.rule,
            severity: found.severity,
            field: Some(field.to_owned()),
            message: found.message,
            remedy: found.remedy,
            at: Some(LintAt {
                line: found.line,
                column: found.column,
            }),
        })
        .collect()
}

/// The request's own scripts the runner would evaluate, each checked for syntax. The runner's
/// filter (`resolve_script_chain`) decides which: a script of the other protocol, of an unknown
/// event or with no code is never parsed, so it is not judged here either.
fn lint_scripts(request: &Value, protocol: chain::Protocol) -> Vec<LintFinding> {
    let own = request_scripts(request);
    resolve_script_chain(&[], own.as_deref(), protocol)
        .scripts
        .iter()
        .flat_map(|script| {
            let event = script
                .raw_type
                .split_once(':')
                .map_or(script.raw_type.as_str(), |(_, event)| event);
            lint_text(TextKind::Script, &script.code, &format!("scripts.{event}"))
        })
        .collect()
}

/// The protos `.postman/resources.yaml` declares, where they resolve on this machine, read once
/// for every request.
struct DeclaredSpecs {
    shared_root: String,
    /// The workspace's own checkout, which a request need not reach through a link.
    checkout: String,
    paths: Vec<String>,
    /// The same paths with links followed, so a request that names a spec through its checkout
    /// matches the declaration that names it through the shared link, or the other way round.
    canonical: Vec<PathBuf>,
    /// The protos requests name, compiled once each, for `grpc-method-unknown`.
    compiled: Compiled,
}

impl DeclaredSpecs {
    fn new(view: &SpecsView, shared_root: &str, compiled: Compiled) -> Self {
        let paths: Vec<String> = view.specs.iter().map(|spec| spec.path.clone()).collect();
        let canonical = paths
            .iter()
            .filter_map(|spec| std::fs::canonicalize(spec).ok())
            .collect();
        Self {
            shared_root: shared_root.to_owned(),
            checkout: view.checkout().to_owned(),
            paths,
            canonical,
            compiled,
        }
    }

    fn declares(&self, spec: &str) -> bool {
        self.paths.iter().any(|declared| declared == spec)
            || std::fs::canonicalize(spec).is_ok_and(|spec| self.canonical.contains(&spec))
    }
}

/// A gRPC request whose .proto is on disk but not declared: it sends, because Send reads
/// `schema.location` alone, but the picker does not offer the file and its tree does not seed
/// the import roots of the others (record 084).
fn lint_grpc_schema_declared(
    location: &str,
    located: &str,
    from: &str,
    specs: &DeclaredSpecs,
) -> Vec<LintFinding> {
    let spec =
        resolve_declared_spec(located, &specs.shared_root, repo_root_for(from).as_deref()).path;
    if specs.declares(&spec) {
        return Vec::new();
    }
    vec![finding(
        rules::GRPC_SCHEMA_UNDECLARED,
        LintSeverity::Warning,
        Some("schema.location"),
        format!(
            "schema.location names \"{location}\", which .postman/resources.yaml does not declare; the request sends, but the method picker does not offer it"
        ),
        "declare it in the Protos pane, or list it under localResources.specs in .postman/resources.yaml",
    )]
}

/// A gRPC request that names a proto in the workspace's own checkout through a shared link: it
/// sends here, but a teammate without that link cannot, and record 087 would have written the
/// path relative.
fn lint_grpc_schema_linked(
    location: &str,
    request_file: &str,
    specs: &DeclaredSpecs,
) -> Option<LintFinding> {
    let linked = linked_location(location, request_file, &specs.shared_root, &specs.checkout)?;
    Some(finding(
        rules::GRPC_SCHEMA_LINKED_IN_WORKSPACE,
        LintSeverity::Warning,
        Some("schema.location"),
        format!(
            "schema.location names \"{location}\" through the shared link {}, though the file is in this workspace as \"{}\"",
            linked.link, linked.relative
        ),
        format!("preman protos unlink {}", linked.link),
    ))
}

/// A gRPC request whose declared .proto is not where it says it is. Fatal only when there is no
/// embedded descriptor to fall back on, as `grpc/schema.ts` treats the two cases.
fn lint_grpc_schema(
    request: &Value,
    request_file: &str,
    specs: &DeclaredSpecs,
) -> Vec<LintFinding> {
    if is_reflection_schema(request.get("schema")) {
        return vec![lint_grpc_schema_reflection()];
    }
    let location = request
        .get("schema")
        .and_then(|s| s.get("location"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    if location.is_empty() || is_templated(location) {
        return Vec::new();
    }
    let from = path::dirname(request_file);
    let located = resolve_against(&from, location);
    // The file Send compiles: a location spelled through the shared root is read through the
    // root this machine has, as `schema_path_for` reads it.
    let proto = resolve_declared_spec(
        &located,
        &specs.shared_root,
        repo_root_for(&from).as_deref(),
    )
    .path;
    if exists(&located) || exists(&proto) {
        let mut findings = lint_grpc_schema_declared(location, &located, &from, specs);
        findings.extend(lint_grpc_schema_linked(location, request_file, specs));
        findings.extend(lint_grpc_method(request, location, &proto, specs));
        return findings;
    }

    let has_descriptor = request
        .get("methodDescriptor")
        .and_then(Value::as_str)
        .is_some_and(|d| !d.is_empty());
    vec![if has_descriptor {
        finding(
            rules::GRPC_SCHEMA_DESCRIPTOR_ONLY,
            LintSeverity::Warning,
            Some("schema.location"),
            format!(
                "schema.location names \"{location}\", which is not on disk; the embedded descriptor is used instead"
            ),
            "correct the path to edit against the .proto; the descriptor may be stale or partial",
        )
    } else {
        finding(
            rules::GRPC_SCHEMA_ABSENT,
            LintSeverity::Error,
            Some("schema.location"),
            format!(
                "schema.location names \"{location}\", which is not on disk and there is no descriptor to fall back to"
            ),
            "correct the path, or run `preman protos` to see which links are missing",
        )
    }]
}

/// A request that asks the server for its schema (plan 037, decision 14). `source: reflection`
/// is preman's spelling, so Postman may not read it; and lint does not call servers, so the
/// `grpc-method-unknown` check is skipped, which the message says so nobody reads silence as a
/// pass. LintSeverity has no note level, so the one warning carries both.
fn lint_grpc_schema_reflection() -> LintFinding {
    finding(
        rules::GRPC_SCHEMA_REFLECTION,
        LintSeverity::Warning,
        Some("schema.source"),
        "schema.source is reflection: the schema is asked of the server when the request runs, so methodPath is not checked here, and Postman may not read it",
        "declare a .proto in schema.location to have the method checked offline and the request read by Postman",
    )
}

/// A method its compiled proto does not define: Send would fail before it dialled (record
/// 089). Silent when the proto does not compile, which `preman protos --check` reports, and
/// when the method path is templated.
fn lint_grpc_method(
    request: &Value,
    location: &str,
    proto: &str,
    specs: &DeclaredSpecs,
) -> Option<LintFinding> {
    let method_path = request
        .get("methodPath")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if trim(method_path).is_empty() || is_templated(method_path) {
        return None;
    }
    let (service, method) = split_method_path(method_path).ok()?;
    let found = specs.compiled.with(proto, |schema| {
        find_method(schema, &service, &method).map_err(|error| (error, schema.list_methods()))
    })?;
    let (error, methods) = match found {
        Ok(method) if !method.request_stream && is_array_message(request) => {
            return Some(finding(
                rules::GRPC_MESSAGE_ARRAY,
                LintSeverity::Error,
                Some(MESSAGE_CONTENT_FIELD),
                format!(
                    "message.content is an array, but \"{method_path}\" takes one message, not a stream"
                ),
                "send one object; an array is a sequence of messages only for a client or bidi stream",
            ));
        }
        Ok(_) => return None,
        Err(failed) => failed,
    };
    Some(finding(
        rules::GRPC_METHOD_UNKNOWN,
        LintSeverity::Error,
        Some("methodPath"),
        format!(
            "methodPath \"{method_path}\" is not in \"{location}\": {}",
            error.message
        ),
        method_remedy(&methods),
    ))
}

/// A message that is a JSON array: a sequence for a client or bidi stream (plan 037, decision 2),
/// and a serialisation failure anywhere else. Only its first token is read, so a templated
/// element does not hide it.
fn is_array_message(request: &Value) -> bool {
    request
        .get("message")
        .and_then(|m| m.get(CONTENT_FIELD))
        .and_then(Value::as_str)
        .and_then(|text| mask_comments(text.to_owned()).ok())
        .is_some_and(|text| text.trim_start().starts_with(ARRAY_OPEN))
}

/// The methods a proto does define, as many as fit on a line, then the picker.
fn method_remedy(methods: &[String]) -> String {
    if methods.is_empty() {
        return "the proto defines no methods; point schema.location at the one that does"
            .to_owned();
    }
    let shown = methods
        .iter()
        .take(METHODS_SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    let more = methods.len().saturating_sub(METHODS_SHOWN);
    if more == 0 {
        format!("use one of: {shown}")
    } else {
        format!("use one of: {shown} and {more} more, or pick one in the method picker")
    }
}

fn lint_request(entry: &RequestEntry, root: &str, specs: &DeclaredSpecs) -> Vec<LintFinding> {
    // A kind preman has not implemented is not a malformed file.
    if !RUNNABLE_KINDS.contains(&entry.kind.as_str()) {
        return vec![finding(
            rules::KIND_UNSUPPORTED,
            LintSeverity::Warning,
            Some("$kind"),
            format!(
                "{} is not a kind preman can run yet; it is skipped",
                entry.kind
            ),
            format!("supported kinds: {}", RUNNABLE_KINDS.join(", ")),
        )];
    }

    // A request that will not parse is reported, not thrown: one bad file must not hide the
    // rest of the workspace.
    let parsed = match parse_request_file(entry) {
        Ok(parsed) => parsed,
        Err(error) => {
            let remedy = if error.details.is_empty() {
                "fix the file".to_string()
            } else {
                error.details.join("; ")
            };
            return vec![finding(
                rules::SHAPE,
                LintSeverity::Error,
                None,
                error.message,
                remedy,
            )];
        }
    };

    let request = &parsed.request;
    let auth = request.get("auth");
    match parsed.protocol {
        Protocol::Grpc => {
            let mut findings = lint_auth(auth, request.get("metadata"));
            findings.extend(lint_grpc_schema(request, &entry.file_path, specs));
            let message = request.get("message").and_then(|m| m.get(CONTENT_FIELD));
            if let Some(text) = message.and_then(Value::as_str) {
                findings.extend(lint_text(TextKind::GrpcMessage, text, "message.content"));
            }
            findings.extend(lint_scripts(request, chain::Protocol::Grpc));
            findings
        }
        Protocol::Http => {
            let mut findings = lint_auth(auth, request.get("headers"));
            findings.extend(lint_body(request, root));
            findings.extend(lint_scripts(request, chain::Protocol::Http));
            findings
        }
        Protocol::Kafka => {
            let mut findings = lint_kafka(entry, request);
            findings.extend(lint_scripts(request, chain::Protocol::Kafka));
            findings
        }
        Protocol::Sql => {
            let mut findings = lint_sql(request, root);
            findings.extend(lint_scripts(request, chain::Protocol::Sql));
            findings
        }
    }
}

/// A SQL request: a connection the workspace does not define, more than one statement, and a
/// token in a select list, where it binds as a constant and never names a column (record 131).
fn lint_sql(request: &Value, root: &str) -> Vec<LintFinding> {
    let mut findings = Vec::new();
    let name = request
        .get(SQL_CONNECTION_FIELD)
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut dialect = Dialect::Mysql;
    // A templated name is only known once an environment resolves it, at run time.
    let named = load_connections(root).and_then(|all| {
        Ok((!is_templated(name))
            .then(|| all.named(name).cloned())
            .transpose()?)
    });
    match named {
        Ok(connection) => {
            if let Some(connection) = connection
                && !is_templated(&connection.url)
                && let Ok(known) = Dialect::of_url(&connection.url)
            {
                dialect = known;
            }
        }
        Err(error) => findings.push(finding(
            rules::SQL_CONNECTION_UNKNOWN,
            LintSeverity::Error,
            Some(SQL_CONNECTION_FIELD),
            error.message,
            error.details.join("; "),
        )),
    }
    let query = request
        .get(SQL_QUERY_FIELD)
        .and_then(Value::as_str)
        .unwrap_or_default();
    match scan(query, dialect) {
        Ok(uses) => findings.extend(
            uses.iter()
                .filter(|used| used.in_select_list && used.kind == TokenKind::Value)
                .map(|used| {
                    let quote = dialect.identifier_quote();
                    let mut found = finding(
                        rules::SQL_TOKEN_IN_SELECT_LIST,
                        LintSeverity::Warning,
                        Some(SQL_QUERY_FIELD),
                        format!(
                            "{{{{{}}}}} in the select list is sent as a value, so every row shows the value and not a column",
                            used.name
                        ),
                        format!(
                            "write {quote}{{{{{}}}}}{quote} to name a column",
                            used.name
                        ),
                    );
                    found.at = Some(utf16_at(query, used.line, used.column));
                    found
                }),
        ),
        Err(error) => findings.push(finding(
            rules::SQL_MULTIPLE_STATEMENTS,
            LintSeverity::Error,
            Some(SQL_QUERY_FIELD),
            error.message,
            error.details.join("; "),
        )),
    }
    findings
}

/// A 1-based character column turned into the UTF-16 column `LintAt` counts.
fn utf16_at(text: &str, line: usize, column: usize) -> LintAt {
    let units = text
        .lines()
        .nth(line.saturating_sub(1))
        .map(|row| {
            row.chars()
                .take(column.saturating_sub(1))
                .map(char::len_utf16)
                .sum::<usize>()
        })
        .unwrap_or_default();
    LintAt {
        line: u32::try_from(line).unwrap_or(u32::MAX),
        column: u32::try_from(units + 1).unwrap_or(u32::MAX),
    }
}

/// A Kafka request: what preman cannot run, and what Postman will refuse in it.
fn lint_kafka(entry: &RequestEntry, request: &Value) -> Vec<LintFinding> {
    let mut findings = Vec::new();
    // The runner takes a folder's or the collection's block when the request has none of its
    // own, so lint judges that block too: an HTTP collection's bearer stops a Kafka request.
    let own_auth = request.get("auth").filter(|auth| {
        auth.get("type")
            .and_then(Value::as_str)
            .is_none_or(|kind| trim(kind).to_lowercase() != INHERIT_AUTH)
    });
    if let Some(resolved) = resolve_auth(entry, own_auth)
        && let Some(authored) = resolved.auth.get("type").and_then(Value::as_str)
    {
        let kind = trim(authored).to_lowercase();
        if !kind.is_empty() && kind != INHERIT_AUTH && !KAFKA_AUTH_TYPES.contains(&kind.as_str()) {
            let supported = KAFKA_AUTH_TYPES.join(", ");
            findings.push(if resolved.origin.inherited() {
                finding(
                    rules::KAFKA_AUTH_UNSUPPORTED,
                    LintSeverity::Error,
                    None,
                    format!(
                        "auth type \"{authored}\", inherited from {}, is not supported for a Kafka request; it throws before it connects",
                        resolved.origin.label
                    ),
                    format!("give the request its own auth, one of: {supported}"),
                )
            } else {
                finding(
                    rules::KAFKA_AUTH_UNSUPPORTED,
                    LintSeverity::Error,
                    Some("auth.type"),
                    format!("auth type \"{authored}\" is not supported for a Kafka request; it throws before it connects"),
                    format!("use one of: {supported}"),
                )
            });
        }
    }
    if request.get("mode").and_then(Value::as_str) == Some(KAFKA_CONSUMER_MODE) {
        findings.extend(lint_kafka_consumer(request));
    }
    let Some(Value::Seq(messages)) = request.get("messages") else {
        return findings;
    };
    for (index, message) in messages.iter().enumerate() {
        let at = format!("messages[{index}]");
        let preman = message.get("preman");
        if preman.is_some() {
            findings.push(finding(
                rules::KAFKA_PREMAN_FIELDS,
                LintSeverity::Warning,
                Some(&format!("{at}.preman")),
                format!("{at}.preman is preman's own key; Postman refuses a message that has it"),
                "keep it for a protobuf or Avro value, or remove it to open the request in Postman",
            ));
        }
        let keys = header_keys(message.get("headers"));
        if let Some(repeated) = keys
            .iter()
            .enumerate()
            .find_map(|(i, key)| keys[..i].contains(key).then_some(key))
        {
            findings.push(finding(
                rules::KAFKA_HEADER_REPEATED,
                LintSeverity::Warning,
                Some(&format!("{at}.headers")),
                format!("header \"{repeated}\" appears more than once; the record keeps only the last value"),
                "give each header its own key",
            ));
        }
        for part in KAFKA_PARTS {
            let Some(text) = message
                .get(part)
                .and_then(|value| value.get(CONTENT_FIELD))
                .and_then(Value::as_str)
            else {
                continue;
            };
            let field = format!("{at}.{part}.{CONTENT_FIELD}");
            let encoded = preman
                .and_then(|preman| preman.get(part))
                .and_then(|codec| codec.get("format"))
                .is_some();
            let json = message
                .get(part)
                .and_then(|value| value.get("contentType"))
                .and_then(Value::as_str)
                == Some(KAFKA_JSON_CONTENT);
            // A protobuf or Avro value is read as JSON before it is encoded, as a gRPC message
            // is; a plain json one is written as authored, as an HTTP json body is.
            if encoded {
                findings.extend(lint_text(TextKind::GrpcMessage, text, &field));
            } else if json {
                findings.extend(lint_text(TextKind::HttpJsonBody, text, &field));
            }
        }
    }
    findings
}

/// A consumer: a read that never stops, a read of no topic, a topic pattern, and preman's own key.
fn lint_kafka_consumer(request: &Value) -> Vec<LintFinding> {
    let mut findings = Vec::new();
    let topics: Vec<(usize, &Value)> = match request.get("topics") {
        Some(Value::Seq(topics)) => topics
            .iter()
            .enumerate()
            .filter(|(_, topic)| !matches!(topic.get("disabled"), Some(Value::Bool(true))))
            .collect(),
        _ => Vec::new(),
    };
    // Postman reads a name that starts with `^` as a regular expression over the cluster's
    // topics; preman reads named topics only, and the runner refuses a pattern.
    for (index, topic) in &topics {
        let Some(name) = topic.get("name").and_then(Value::as_str) else {
            continue;
        };
        if name.starts_with(KAFKA_TOPIC_PATTERN_PREFIX) {
            findings.push(finding(
                rules::KAFKA_TOPIC_PATTERN,
                LintSeverity::Error,
                Some(&format!("topics[{index}].name")),
                format!("topic \"{name}\" is a pattern; preman reads named topics only, so running it fails"),
                "name each topic to read under topics",
            ));
        }
    }
    if topics.is_empty() {
        findings.push(finding(
            rules::KAFKA_READ_NO_TOPIC,
            LintSeverity::Error,
            Some("topics"),
            "the consumer reads no topic; running it fails",
            "add a topic under topics, such as - name: orders",
        ));
    }
    let Some(preman) = request.get("preman") else {
        return findings;
    };
    findings.push(finding(
        rules::KAFKA_PREMAN_FIELDS,
        LintSeverity::Warning,
        Some("preman"),
        "preman is preman's own key; Postman refuses a consumer that has it",
        "keep it for run-start, a filter, never or a value format, or remove it to open the request in Postman",
    ));
    let never = preman.get("stopAfter").and_then(Value::as_str) == Some(KAFKA_NEVER_STOP);
    let bounded = request
        .get("stopAfter")
        .and_then(|stop| stop.get("maxDurationMs"))
        .is_some_and(|ms| matches!(ms, Value::Num(n) if *n > 0.0));
    if never && !bounded {
        findings.push(finding(
            rules::KAFKA_READ_UNBOUNDED,
            LintSeverity::Error,
            Some("preman.stopAfter"),
            "the read never stops on a count and has no maxDurationMs; from the command line it runs until --timeout-request",
            "set stopAfter.maxDurationMs, such as 60000",
        ));
    }
    findings
}

/// Only the protos this workspace declares; the machine-wide unresolved links are not read.
fn lint_specs(view: &SpecsView) -> Vec<LintFinding> {
    let absent = view.specs.iter().filter(|spec| !spec.exists).map(|spec| {
        let remedy = match &spec.link {
            None => "correct the path in .postman/resources.yaml".to_string(),
            Some(link) => format!("preman protos link {link} <dir>"),
        };
        finding(
            rules::SPEC_ABSENT,
            LintSeverity::Error,
            None,
            format!(
                "declared proto \"{}\" resolves to {}, which is not on disk",
                spec.declared, spec.path
            ),
            remedy,
        )
    });
    // On disk and compiling, but only on this machine: a teammate without the link cannot.
    let linked = view.specs.iter().filter_map(|spec| {
        let (link, relative) = (spec.link.as_ref()?, spec.relative.as_ref()?);
        Some(finding(
            rules::SPEC_LINKED_IN_WORKSPACE,
            LintSeverity::Warning,
            None,
            format!(
                "declared proto \"{}\" goes through the shared link {link}, though the file is in this workspace as \"{relative}\"",
                spec.declared
            ),
            format!("preman protos unlink {link}"),
        ))
    });
    // A warning, not an error: every proto may still compile, its imports found in its own
    // tree; `preman protos --check` fails on it (record 090).
    let dirs = view
        .include_dirs
        .iter()
        .filter(|dir| !dir.exists)
        .map(|dir| {
            let remedy = match &dir.link {
                None => "correct the path in .postman/preman.yaml".to_string(),
                Some(link) => format!("preman protos link {link} <dir>"),
            };
            finding(
                rules::INCLUDE_DIR_ABSENT,
                LintSeverity::Warning,
                None,
                format!(
                    "declared include dir \"{}\" resolves to {}, which is not on disk",
                    dir.declared, dir.path
                ),
                remedy,
            )
        });
    absent.chain(linked).chain(dirs).collect()
}

/// `lintWorkspace`: lint every request in the workspace. Fails only where the TypeScript throws:
/// no workspace, or a tree or `resources.yaml` that cannot be read at all.
pub fn lint_workspace(dir: &str) -> Result<LintReport, PremanError> {
    lint_workspace_in(dir, &shared_proto_root())
}

pub fn lint_workspace_in(dir: &str, shared_root: &str) -> Result<LintReport, PremanError> {
    let ws = require_workspace(dir)?;
    let entries = list_requests(&ws)?;
    let view = describe_specs_in(dir, shared_root)?;
    // Unreadable resources leave the method rule silent; `lint_specs` and `shape` say why.
    let compiled = Compiled::new(load_resources(&ws).ok());
    let specs = DeclaredSpecs::new(&view, shared_root, compiled);

    let requests: Vec<LintedRequest> = entries
        .iter()
        .filter_map(|entry| {
            let findings = lint_request(entry, &ws.root, &specs);
            (!findings.is_empty()).then(|| LintedRequest {
                path: entry.path.clone(),
                file: node_id_for(&ws.root, &entry.file_path),
                findings,
            })
        })
        .collect();

    let mut workspace = lint_specs(&view);
    workspace.extend(lint_code_mocks(&report_of(&ws)?));
    let all = || {
        workspace
            .iter()
            .chain(requests.iter().flat_map(|r| &r.findings))
    };
    let errors = all().filter(|f| f.severity == LintSeverity::Error).count();
    let warnings = all()
        .filter(|f| f.severity == LintSeverity::Warning)
        .count();
    Ok(LintReport {
        root: ws.root,
        workspace,
        requests,
        checked: entries.len(),
        errors,
        warnings,
    })
}
