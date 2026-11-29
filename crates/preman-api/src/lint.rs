//! Port of `api/lint.ts`: every request in a workspace read, and the authored fields preman will
//! not honour reported, without sending anything.
//!
//! The rules are static twins of the runner's run-time warnings (`buildBody`, `applyAuth`): same
//! conditions, no variable store, no sockets. The duplication is deliberate and is the cost
//! recorded in repo ADR 057: a rule that drifts from its twin is a bug here, and every message
//! is byte-identical to the TypeScript's. Anything needing a resolved variable is left out: a
//! `{{token}}` may be set by a script in another request.

use core_auth_rs::port::credentials::SUPPORTED_AUTH_TYPES;
use core_errors_rs::PremanError;
use core_http_rs::port::body::{
    FILE_MODE, FORM_DATA_MODE, GRAPHQL_MODE, RAW_MODE, URLENCODED_MODE, body_content_type,
};
use core_workspace_rs::port::collections::{RequestEntry, list_requests};
use core_workspace_rs::port::discover::require_workspace;
use core_workspace_rs::port::links::shared_proto_root;
use core_workspace_rs::port::path;
use core_workspace_rs::port::paths::node_id_for;
use core_workspace_rs::port::request_file::{Protocol, RUNNABLE_KINDS, parse_request_file};
use core_workspace_rs::port::text::{exists, trim};
use core_yaml_rs::Value;
use serde::Serialize;

use crate::specs::describe_specs_in;

/// `LINT_RULES`: stable identifiers, so a finding can be grepped for and a report diffed.
pub mod rules {
    pub const SHAPE: &str = "shape";
    pub const BODY_PARTS_MISSING: &str = "body-parts-missing";
    pub const BODY_PARTS_DISABLED: &str = "body-parts-disabled";
    pub const BODY_PARTS_IGNORED: &str = "body-parts-ignored";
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
    pub const SPEC_ABSENT: &str = "spec-absent";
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

/// The formdata parts themselves; disabled entries are skipped, as `multipartBody` skips them.
fn lint_form_data_entries(body: &Value, base: &str) -> Vec<LintFinding> {
    let mut findings = Vec::new();
    for entry in items(body.get("formdata")) {
        if is_disabled(entry) || entry.get("type").and_then(Value::as_str) != Some("file") {
            continue;
        }
        let key = shown(entry.get("key"));
        let field = format!("body.formdata.{key}.src");
        let src = entry.get("src").and_then(Value::as_str).unwrap_or_default();
        if src.is_empty() {
            findings.push(finding(
                rules::BODY_FILE_MISSING,
                LintSeverity::Error,
                Some(&field),
                format!("formdata part \"{key}\" is a file with no src; the request throws before it is sent"),
                "add src, change type to text, or set disabled: true",
            ));
            continue;
        }
        if is_templated(src) || exists(&resolve_against(base, src)) {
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
    findings
}

/// `type: formdata` reads its parts from `body.formdata` and from nowhere else.
fn lint_form_data_body(body: &Value) -> Vec<LintFinding> {
    let has_content = body.get("content").is_some();
    let Some(formdata) = body.get("formdata") else {
        // The likeliest cause by far: parts written under `content`, the key every other mode
        // uses. Say so rather than only that parts are absent.
        let (message, remedy) = if has_content {
            (
                "body.content is not read by type formdata, and body.formdata is absent: no body is sent",
                "rename body.content to body.formdata",
            )
        } else {
            (
                "body.type is formdata but body.formdata is absent: no body is sent",
                "add body.formdata with the parts to send",
            )
        };
        return vec![finding(
            rules::BODY_PARTS_MISSING,
            LintSeverity::Error,
            Some("body.formdata"),
            message,
            remedy,
        )];
    };

    let mut findings = Vec::new();
    if has_content {
        findings.push(finding(
            rules::BODY_CONTENT_IGNORED,
            LintSeverity::Warning,
            Some("body.content"),
            "body.content is ignored because body.formdata is present",
            "delete body.content",
        ));
    }
    let parts = items(Some(formdata));
    if !parts.is_empty() && parts.iter().all(is_disabled) {
        findings.push(finding(
            rules::BODY_PARTS_DISABLED,
            LintSeverity::Warning,
            Some("body.formdata"),
            "every formdata part is disabled: no body is sent",
            "enable a part, or set body.type: none",
        ));
    }
    findings
}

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
            // Unlike formdata, `content` is a legal second home for these parts, so its presence
            // is only worth saying when `urlencoded` is there to beat it.
            let urlencoded = body.get("urlencoded");
            if urlencoded.is_some() && content.is_some() {
                findings.push(finding(
                    rules::BODY_CONTENT_IGNORED,
                    LintSeverity::Warning,
                    Some("body.content"),
                    "body.content is ignored because body.urlencoded is present",
                    "delete body.content",
                ));
            }
            if urlencoded.is_none() && content.is_none() {
                findings.push(finding(
                    rules::BODY_PARTS_MISSING,
                    LintSeverity::Error,
                    Some("body.urlencoded"),
                    "body.type is urlencoded but no fields are declared: no body is sent",
                    "add body.urlencoded with the fields to send",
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
        GRAPHQL_MODE => {
            if body.get("graphql").is_none() {
                findings.push(finding(
                    rules::BODY_PARTS_MISSING,
                    LintSeverity::Error,
                    Some("body.graphql"),
                    "body.type is graphql but body.graphql is absent: no body is sent",
                    "add body.graphql.query",
                ));
            }
        }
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
}

/// A gRPC request whose declared .proto is not where it says it is. Fatal only when there is no
/// embedded descriptor to fall back on, as `grpc/schema.ts` treats the two cases.
fn lint_grpc_schema(request: &Value, request_file: &str) -> Vec<LintFinding> {
    let location = request
        .get("schema")
        .and_then(|s| s.get("location"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    if location.is_empty()
        || is_templated(location)
        || exists(&resolve_against(&path::dirname(request_file), location))
    {
        return Vec::new();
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

fn lint_request(entry: &RequestEntry, root: &str) -> Vec<LintFinding> {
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
            findings.extend(lint_grpc_schema(request, &entry.file_path));
            findings
        }
        Protocol::Http => {
            let mut findings = lint_auth(auth, request.get("headers"));
            findings.extend(lint_body(request, root));
            findings
        }
    }
}

/// Only the protos this workspace declares; the machine-wide unresolved links are not read.
fn lint_specs(dir: &str, shared_root: &str) -> Result<Vec<LintFinding>, PremanError> {
    let view = describe_specs_in(dir, shared_root)?;
    Ok(view
        .specs
        .into_iter()
        .filter(|spec| !spec.exists)
        .map(|spec| {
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
        })
        .collect())
}

/// `lintWorkspace`: lint every request in the workspace. Fails only where the TypeScript throws:
/// no workspace, or a tree or `resources.yaml` that cannot be read at all.
pub fn lint_workspace(dir: &str) -> Result<LintReport, PremanError> {
    lint_workspace_in(dir, &shared_proto_root())
}

pub fn lint_workspace_in(dir: &str, shared_root: &str) -> Result<LintReport, PremanError> {
    let ws = require_workspace(dir)?;
    let entries = list_requests(&ws)?;

    let requests: Vec<LintedRequest> = entries
        .iter()
        .filter_map(|entry| {
            let findings = lint_request(entry, &ws.root);
            (!findings.is_empty()).then(|| LintedRequest {
                path: entry.path.clone(),
                file: node_id_for(&ws.root, &entry.file_path),
                findings,
            })
        })
        .collect();

    let workspace = lint_specs(dir, shared_root)?;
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
