//! `api/command.ts`: copying a request back out as a `curl` or `grpcurl` command.
//!
//! The reverse of [`crate::import`], and the same shape: a plan is a value, so the CLI's stdout
//! and the desktop's preview render one thing rather than running two code paths.
//!
//! It resolves and it stops. **Scripts are not run**: a copy gesture that writes the environment
//! file and makes HTTP calls is not a copy gesture. The `unexpressed` entry for each script is
//! what tells the reader their command may get a 401 a run would not.
//!
//! The renderers are `command/` in the TypeScript: [`curl`], [`grpcurl`], [`shell`], [`plan`],
//! [`format`].

pub mod curl;
pub mod format;
pub mod grpcurl;
pub mod plan;
pub mod shell;

use indexmap::{IndexMap, IndexSet};
use preman_auth::credentials::{RenderedAuth, render_auth};
use preman_errors::{Exit, PremanError};
use preman_grpc::call::{
    GrpcCallParts, ResolveGrpcCallOptions, resolve_grpc_call, resolve_grpc_call_parts,
};
use preman_grpc::schema::{is_reflection_schema, split_method_path};
use preman_http::body::{BodyBytes, FILE_MODE, FORM_DATA_MODE};
use preman_http::headers::{normalize_properties, yaml_to_json};
use preman_http::request::{BuildHttpRequestOptions, BuiltHttpRequest, build_http_request};
use preman_scripts::chain::{
    MESSAGE_SCRIPT_TYPES, Protocol, RequestScript, ScriptGroup, resolve_script_chain,
};
use preman_tls::certs::{TlsCertInput, TlsCertLayer, TlsCertOptions, resolve_tls_certs};
use preman_vars::interpolate::{DynamicSource, interpolate_strict, next_token};
use preman_vars::store::{Scope, VariableStore};
use preman_workspace::collections::{RequestEntry, RunTarget, list_requests};
use preman_workspace::discover::{load_preman_config, require_workspace};
use preman_workspace::environments::load_globals;
use preman_workspace::files::{FileReader, ResolvedAuth, ScriptLevel, resolve_auth};
use preman_workspace::request_file::{
    Protocol as RequestProtocol, parse_request_document, parse_request_file,
};
use preman_workspace::resources::load_resources;
use preman_workspace::text::is_js_space;
use preman_yaml::Value as Yaml;

use self::curl::{CurlBody, CurlFormEntry, render_curl};
use self::format::CommandFormat;
use self::grpcurl::{GrpcurlCall, render_grpcurl};
use self::plan::{AUTH_SCOPE, CommandCerts, CommandPlan, Revealed, Unexpressed};
use self::shell::quote_words;
use crate::mutate::RequestKind;
use crate::select::{FAIL_ON_AMBIGUITY, SelectionPort};
use crate::selection::{
    CLI_CERT_LABEL, CONFIG_CERT_LABEL, EnvironmentChoice, NO_ENVIRONMENT_WARNING,
    select_environment, select_target,
};

/// `DYNAMIC_PREFIX`: a `{{$name}}` has no scope and no stored value, so nothing to leak.
const DYNAMIC_PREFIX: &str = "$";
const AUTH_NAME: &str = "auth";
const FORM_FILE_TYPE: &str = "file";
const FILE_BODY_LABEL: &str = "file body";
const HEADERS_LABEL: &str = "headers";
const QUERY_LABEL: &str = "queryParams";
const CONTENT_LABEL: &str = "body.content";
const CONTENT_KEY: &str = "content";
const URLENCODED_LABEL: &str = "body.urlencoded";
const METADATA_LABEL: &str = "metadata";
const COPY_ONE_DETAIL: &str = "copy one request at a time";

const SCRIPT_REASON: &str = "not run; a script that sets a header is not in this command";
// An onMessage script reads response messages; it never sets a header, so the request-side
// reason would mislead (proto UX review item 11).
const MESSAGE_SCRIPT_REASON: &str =
    "not run; a command prints the response and runs no script on its messages";
const TEST_REASON: &str = "a command has no test result";
const WRITEBACK_REASON: &str =
    "--save writes the environment after a run; a command writes nothing";
const COOKIE_REASON: &str = "populated by earlier responses in a run";
const RUN_OPTION_REASON: &str = "a preman run option, not a request field";
const ITERATION_REASON: &str = "a command is one call";
const PASSPHRASE_REASON: &str = "append it to --cert as :<passphrase> if you need it";

const TEST_FIELD: &str = "pm.test assertions";
const WRITEBACK_FIELD: &str = "variable writeback";
const COOKIE_FIELD: &str = "cookie jar";
const TIMEOUT_FIELD: &str = "timeout";
const ITERATION_FIELD: &str = "iteration data";
const PASSPHRASE_FIELD: &str = "client key passphrase";

/// `TlsCertPathField`s, as `TlsCertOptions.paths` keys them.
const EXTRA_CA_CERTS_PATH: &str = "extraCaCerts";
const CLIENT_CERT_PATH: &str = "clientCert";
const CLIENT_KEY_PATH: &str = "clientKey";

/// `PlanCommandArgs`.
pub struct PlanCommandArgs<'a> {
    /// The workspace directory; only the gRPC dialect reads anything out of it.
    pub root: &'a str,
    pub entry: &'a RequestEntry,
    pub store: &'a VariableStore,
    /// The request as an editor has it, when that is not yet what is on disk. `None` reads the
    /// file, which is what the CLI always does.
    pub draft: Option<&'a Yaml>,
    pub url_override: Option<&'a str>,
    pub tls_override: Option<bool>,
    pub tls_certs: Option<&'a TlsCertOptions>,
    pub files: Option<&'a FileReader>,
    /// Where a `{{$name}}` gets its value.
    pub dynamic: &'a mut dyn DynamicSource,
}

/// `commandCerts`: `TlsCertOptions` holds bytes; a command line holds the paths they came from.
fn command_certs(certs: Option<&TlsCertOptions>) -> CommandCerts {
    let Some(certs) = certs else {
        return CommandCerts::default();
    };
    let path = |field: &str| {
        certs
            .paths
            .iter()
            .find(|(name, _)| name == field)
            .map(|(_, path)| path.clone())
    };
    CommandCerts {
        extra_ca_certs: path(EXTRA_CA_CERTS_PATH),
        client_cert: path(CLIENT_CERT_PATH),
        client_key: path(CLIENT_KEY_PATH),
        insecure: certs.insecure,
        passphrase: certs.client_passphrase.is_some(),
    }
}

/// Capture group 1 of `TOKEN_SOURCE`, `\{\{\s*([^{}]+?)\s*\}\}`, out of the text between the
/// braces: the leading `\s*` is greedy and the lazy group then gives up every trailing space,
/// each leaving at least one character behind.
fn token_name(inner: &str) -> &str {
    let lead = inner
        .char_indices()
        .find(|(_, c)| !is_js_space(*c))
        .map_or_else(
            || inner.char_indices().last().map_or(0, |(at, _)| at),
            |(at, _)| at,
        );
    let rest = &inner[lead..];
    let first = rest.chars().next().map_or(0, char::len_utf8);
    let end = rest[first..].trim_end_matches(is_js_space).len() + first;
    &rest[..end]
}

/// `tokensIn`: the `{{token}}` names in an authored string.
fn tokens_in(text: &str, into: &mut IndexSet<String>) {
    let mut rest = text;
    while let Some((_, end, inner)) = next_token(rest) {
        into.insert(token_name(inner).to_owned());
        rest = &rest[end..];
    }
}

/// `scopeOf`: highest precedence first, so the named scope is the one `get` answers from.
fn scope_of(name: &str, store: &VariableStore) -> Option<Scope> {
    Scope::ALL
        .into_iter()
        .rev()
        .find(|scope| store.get_in(*scope, name).is_some())
}

/// `revealedIn`: every variable whose value is now in the command, and the scope that answered.
/// Not a claim that any of them is a secret; core has no such concept to lean on.
fn revealed_in(authored: &[String], store: &VariableStore) -> Vec<Revealed> {
    let mut names = IndexSet::new();
    for text in authored {
        tokens_in(text, &mut names);
    }
    names
        .into_iter()
        .filter(|name| !name.starts_with(DYNAMIC_PREFIX))
        .filter_map(|name| {
            scope_of(&name, store).map(|scope| Revealed {
                name,
                scope: scope.name(),
                origin: None,
            })
        })
        .collect()
}

/// `authRevealed`: an auth-rendered credential is always named, variable behind it or not.
fn auth_revealed(
    resolved: Option<&ResolvedAuth>,
    store: &VariableStore,
    dynamic: &mut dyn DynamicSource,
) -> Result<Option<Revealed>, PremanError> {
    let Some(resolved) = resolved else {
        return Ok(None);
    };
    let rendered = render_auth(Some(&resolved.auth), store, dynamic)?.rendered;
    Ok(match rendered {
        RenderedAuth::None => None,
        _ => Some(Revealed {
            name: AUTH_NAME.to_owned(),
            scope: AUTH_SCOPE,
            origin: Some(resolved.origin.label.clone()),
        }),
    })
}

/// `authAuthoredStrings`: the credential strings, whichever shape the file wrote them in.
fn auth_authored_strings(resolved: Option<&ResolvedAuth>) -> Vec<String> {
    let credentials = resolved.and_then(|resolved| resolved.auth.get("credentials"));
    let values: Vec<&Yaml> = match credentials {
        Some(Yaml::Seq(entries)) => entries.iter().filter_map(|e| e.get("value")).collect(),
        Some(Yaml::Map(map)) => map.iter().map(|(_, value)| value).collect(),
        _ => Vec::new(),
    };
    values
        .into_iter()
        .filter_map(Yaml::as_str)
        .map(str::to_owned)
        .collect()
}

fn script_of(value: &Yaml) -> Option<RequestScript> {
    Some(RequestScript {
        script_type: value.get("type")?.as_str()?.to_owned(),
        code: value.get("code").and_then(Yaml::as_str).map(str::to_owned),
    })
}

pub(crate) fn request_scripts(request: &Yaml) -> Option<Vec<RequestScript>> {
    match request.get("scripts") {
        Some(Yaml::Seq(scripts)) => Some(scripts.iter().filter_map(script_of).collect()),
        _ => None,
    }
}

/// `scriptsUnexpressed`: the scripts, named one by one, never counted and never silent.
fn scripts_unexpressed(
    entry: &RequestEntry,
    request: &Yaml,
    protocol: Protocol,
) -> (Vec<Unexpressed>, bool) {
    let ancestors: Vec<ScriptGroup> = entry
        .ancestors
        .iter()
        .map(|group| ScriptGroup {
            kind: group.kind,
            name: group.name.clone(),
            scripts: group.scripts.iter().filter_map(script_of).collect(),
        })
        .collect();
    let own = request_scripts(request);
    let chain = resolve_script_chain(&ancestors, own.as_deref(), protocol);
    let entries = chain
        .scripts
        .iter()
        .map(|script| {
            let field = if script.origin.level == ScriptLevel::Request {
                script.raw_type.clone()
            } else {
                format!("{} {}", script.origin.label, script.raw_type)
            };
            let reason = if MESSAGE_SCRIPT_TYPES.contains(&script.event.as_str()) {
                MESSAGE_SCRIPT_REASON
            } else {
                SCRIPT_REASON
            };
            Unexpressed::new(field, reason)
        })
        .collect();
    (entries, !chain.scripts.is_empty())
}

/// The script entries, then what a script's absence costs, then the run options.
fn unexpressed_for(
    mut unexpressed: Vec<Unexpressed>,
    scripts: (Vec<Unexpressed>, bool),
    certs: &CommandCerts,
) -> Vec<Unexpressed> {
    let (entries, any) = scripts;
    unexpressed.extend(entries);
    if any {
        unexpressed.push(Unexpressed::new(TEST_FIELD, TEST_REASON));
        unexpressed.push(Unexpressed::new(WRITEBACK_FIELD, WRITEBACK_REASON));
    }
    unexpressed.push(Unexpressed::new(COOKIE_FIELD, COOKIE_REASON));
    unexpressed.push(Unexpressed::new(TIMEOUT_FIELD, RUN_OPTION_REASON));
    unexpressed.push(Unexpressed::new(ITERATION_FIELD, ITERATION_REASON));
    if certs.passphrase {
        unexpressed.push(Unexpressed::new(PASSPHRASE_FIELD, PASSPHRASE_REASON));
    }
    unexpressed
}

/// `String(value ?? "")`.
fn shown(value: Option<&Yaml>) -> String {
    match value {
        None | Some(Yaml::Null) => String::new(),
        Some(value) => value.js_string().unwrap_or_default(),
    }
}

fn text_of<'a>(value: &'a Yaml, name: &str) -> Option<&'a str> {
    value.get(name).and_then(Yaml::as_str)
}

/// `filePath`: an authored `src` is relative to the working dir, which the receiving shell has
/// no reason to be in; without a reader the authored text stands.
fn file_path(src: String, label: &str, files: Option<&FileReader>) -> Result<String, PremanError> {
    match files {
        Some(files) => files.resolve(&src, label),
        None => Ok(src),
    }
}

/// `curlBody`: read off the authored request for the two modes whose built bytes are not what a
/// command should carry, a file's contents and a multipart assembly with preman's boundary.
fn curl_body(
    request: &Yaml,
    built: &BuiltHttpRequest,
    store: &VariableStore,
    files: Option<&FileReader>,
    dynamic: &mut dyn DynamicSource,
) -> Result<CurlBody, PremanError> {
    let body = request.get("body");
    let mode = body
        .and_then(|body| text_of(body, "type"))
        .map(|mode| mode.trim_matches(is_js_space).to_lowercase())
        .unwrap_or_default();
    let mut strict = |text: &str, label: &str| {
        interpolate_strict(text, store, label, &mut Vec::new(), &mut *dynamic)
    };

    if mode == FORM_DATA_MODE {
        let mut entries = Vec::new();
        if let Some(formdata) = body.and_then(form_parts) {
            for entry in formdata {
                if matches!(entry.get("disabled"), Some(Yaml::Bool(true))) {
                    continue;
                }
                let key = text_of(entry, "key").unwrap_or_default();
                let label = format!("formdata field \"{key}\"");
                if text_of(entry, "type") == Some(FORM_FILE_TYPE) {
                    let mut sources = file_sources(entry);
                    if sources.is_empty() {
                        sources.push(String::new());
                    }
                    for src in sources {
                        let src = strict(&src, &format!("{label} source"))?;
                        entries.push(CurlFormEntry {
                            name: key.to_owned(),
                            value: file_path(src, &label, files)?,
                            file: true,
                        });
                    }
                    continue;
                }
                entries.push(CurlFormEntry {
                    name: key.to_owned(),
                    value: strict(&shown(entry.get("value")), &label)?,
                    file: false,
                });
            }
        }
        return Ok(CurlBody::Form(entries));
    }

    if mode == FILE_MODE {
        let src = body
            .and_then(|body| body.get("file"))
            .and_then(|file| text_of(file, "src"));
        let Some(src) = src.filter(|src| !src.is_empty()) else {
            return Ok(CurlBody::None);
        };
        let interpolated = strict(src, FILE_BODY_LABEL)?;
        return Ok(CurlBody::File(file_path(
            interpolated,
            FILE_BODY_LABEL,
            files,
        )?));
    }

    // Every remaining mode produced text; only the two above yield bytes.
    Ok(match &built.body {
        None => CurlBody::None,
        Some(BodyBytes::Text(text)) => CurlBody::Raw(text.clone()),
        Some(BodyBytes::Binary(bytes)) => {
            CurlBody::Raw(String::from_utf8_lossy(bytes).into_owned())
        }
    })
}

/// The multipart parts: preman's own `body.formdata` when it is there, which the runner prefers,
/// and otherwise the v3 home, a `body.content` list.
fn form_parts(body: &Yaml) -> Option<&Vec<Yaml>> {
    match body.get("formdata").or_else(|| body.get(CONTENT_KEY)) {
        Some(Yaml::Seq(parts)) => Some(parts),
        _ => None,
    }
}

/// A file part's `src`: one path, or a list of paths that each become a part of the same name.
fn file_sources(entry: &Yaml) -> Vec<String> {
    match entry.get("src") {
        Some(Yaml::Str(src)) if !src.is_empty() => vec![src.clone()],
        Some(Yaml::Seq(sources)) => sources
            .iter()
            .filter_map(Yaml::as_str)
            .filter(|src| !src.is_empty())
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}

/// `normalizeProperties` over a YAML field, as `KeyValue` pairs.
fn properties(
    value: Option<&Yaml>,
    label: &str,
) -> Result<Vec<preman_http::headers::KeyValue>, PremanError> {
    normalize_properties(value.map(yaml_to_json).as_ref(), label)
}

/// `httpAuthoredStrings`: the authored strings a variable could have been substituted into.
fn http_authored_strings(request: &Yaml) -> Result<Vec<String>, PremanError> {
    let mut texts = vec![text_of(request, "url").unwrap_or_default().to_owned()];
    for label in [HEADERS_LABEL, QUERY_LABEL] {
        for entry in properties(request.get(label), label)? {
            texts.push(entry.key);
            texts.push(entry.value);
        }
    }
    let Some(body) = request.get("body") else {
        return Ok(texts);
    };
    let parts_in_content = body.get("formdata").is_none()
        && text_of(body, "type")
            .is_some_and(|mode| mode.trim_matches(is_js_space).to_lowercase() == FORM_DATA_MODE);
    match body.get("content") {
        Some(Yaml::Str(content)) => texts.push(content.clone()),
        Some(Yaml::Seq(_)) if parts_in_content => {}
        Some(content) => {
            for entry in properties(Some(content), CONTENT_LABEL)? {
                texts.push(entry.value);
            }
        }
        None => {}
    }
    for entry in properties(body.get("urlencoded"), URLENCODED_LABEL)? {
        texts.push(entry.value);
    }
    let formdata = match body.get("formdata") {
        Some(Yaml::Seq(formdata)) => Some(formdata),
        Some(_) => None,
        None if parts_in_content => form_parts(body),
        None => None,
    };
    for entry in formdata.into_iter().flatten() {
        texts.push(shown(entry.get("value")));
        let sources = file_sources(entry);
        if sources.is_empty() {
            texts.push(String::new());
        }
        texts.extend(sources);
    }
    if let Some(src) = body.get("file").and_then(|file| text_of(file, "src")) {
        texts.push(src.to_owned());
    }
    if let Some(graphql) = body.get("graphql") {
        texts.push(text_of(graphql, "query").unwrap_or_default().to_owned());
        texts.push(text_of(graphql, "variables").unwrap_or_default().to_owned());
    }
    Ok(texts)
}

fn revealed_with(
    credential: Option<Revealed>,
    authored: &[String],
    store: &VariableStore,
) -> Vec<Revealed> {
    credential
        .into_iter()
        .chain(revealed_in(authored, store))
        .collect()
}

/// `planCommand`.
pub fn plan_command(args: PlanCommandArgs<'_>) -> Result<CommandPlan, PremanError> {
    let parsed = match args.draft {
        None => parse_request_file(args.entry)?,
        Some(draft) => parse_request_document(draft, args.entry)?,
    };
    if matches!(
        parsed.protocol,
        RequestProtocol::Kafka | RequestProtocol::Sql
    ) {
        return Err(PremanError::new(format!(
            "\"{}\" is a {}-request, which has no curl or grpcurl form",
            args.entry.name,
            parsed.protocol.name()
        ))
        .with_details(["run it with preman run instead"]));
    }
    let certs = command_certs(args.tls_certs);
    let request = &parsed.request;

    if parsed.protocol == RequestProtocol::Http {
        let auth = resolve_auth(args.entry, request.get("auth"));
        let built = build_http_request(BuildHttpRequestOptions {
            request,
            auth: auth.as_ref(),
            store: args.store,
            url_override: args.url_override,
            tls_override: args.tls_override,
            files: args.files,
            boundary: None,
            dynamic: &mut *args.dynamic,
        })?;
        let body = curl_body(request, &built, args.store, args.files, &mut *args.dynamic)?;
        let rendered = render_curl(&built, &body, &certs);
        let scripts = scripts_unexpressed(args.entry, request, Protocol::Http);
        let unexpressed = unexpressed_for(Vec::new(), scripts, &certs);

        let credential = auth_revealed(auth.as_ref(), args.store, &mut *args.dynamic)?;
        let mut authored = http_authored_strings(request)?;
        authored.extend(auth_authored_strings(auth.as_ref()));

        let mut warnings = built.warnings;
        warnings.extend(rendered.warnings);
        return Ok(CommandPlan {
            format: CommandFormat::Curl,
            kind: RequestKind::Http,
            command: quote_words(&rendered.words),
            words: rendered.words,
            unexpressed,
            revealed: revealed_with(credential, &authored, args.store),
            warnings,
        });
    }

    let workspace = require_workspace(args.root)?;
    let resources = load_resources(&workspace)?;
    let include_dirs_for = |spec: &str| resources.include_dirs_for(spec);
    let options = ResolveGrpcCallOptions {
        entry: args.entry,
        request,
        store: args.store,
        workspace_root: &workspace.root,
        url_override: args.url_override,
        tls_override: args.tls_override,
        include_dirs_for: &include_dirs_for,
        prefer_descriptor: false,
        dynamic: &mut *args.dynamic,
    };
    // A request that asks the server for its schema is copied without asking: grpcurl reflects
    // on its own when it is given no -proto (plan 037, decision 21).
    let (call, rendered) = if is_reflection_schema(request.get("schema")) {
        let parts = resolve_grpc_call_parts(options)?;
        let (service, method) = split_method_path(&parts.method_path)?;
        let rendered = render_grpcurl(
            &GrpcurlCall::reflected(&parts, &service, &method),
            &certs,
            &include_dirs_for,
        );
        (parts, rendered)
    } else {
        let call = resolve_grpc_call(options)?;
        let rendered = render_grpcurl(&GrpcurlCall::from(&call), &certs, &include_dirs_for);
        let parts = GrpcCallParts {
            target: call.target,
            method_path: call.method_path,
            metadata: call.metadata,
            message: call.message,
            auth: call.auth,
            warnings: call.warnings,
        };
        (parts, rendered)
    };
    let scripts = scripts_unexpressed(args.entry, request, Protocol::Grpc);
    let unexpressed = unexpressed_for(rendered.unexpressed, scripts, &certs);

    let credential = auth_revealed(call.auth.as_ref(), args.store, &mut *args.dynamic)?;
    let mut authored = vec![
        text_of(request, "url").unwrap_or_default().to_owned(),
        text_of(request, "methodPath")
            .unwrap_or_default()
            .to_owned(),
        request
            .get("message")
            .and_then(|message| text_of(message, "content"))
            .unwrap_or_default()
            .to_owned(),
    ];
    for entry in properties(request.get(METADATA_LABEL), METADATA_LABEL)? {
        authored.push(entry.value);
    }
    authored.extend(auth_authored_strings(call.auth.as_ref()));

    let mut warnings = call.warnings;
    warnings.extend(rendered.warnings);
    Ok(CommandPlan {
        format: CommandFormat::Grpcurl,
        kind: RequestKind::Grpc,
        command: quote_words(&rendered.words),
        words: rendered.words,
        unexpressed,
        revealed: revealed_with(credential, &authored, args.store),
        warnings,
    })
}

/// `CopySelectionArgs`, less the ports (see [`copy_selection`]).
#[derive(Clone, Debug, Default)]
pub struct CopySelectionArgs {
    pub dir: String,
    pub selector: Option<String>,
    /// Same three-valued contract as a run: a name, none, or ask.
    pub env: EnvironmentChoice,
    pub url: Option<String>,
    pub tls: Option<bool>,
    pub tls_certs: TlsCertInput,
    /// Where relative certificate paths are anchored. Distinct from `dir`.
    pub cert_base_dir: String,
    pub vars: IndexMap<String, String>,
    pub working_dir: Option<String>,
    pub insecure_file_read: bool,
    /// Passed through to [`plan_command`]. The selector still has to name a real file.
    pub draft: Option<Yaml>,
}

/// `CopySelectionResult`.
#[derive(Clone, Debug, serde::Serialize)]
pub struct CopySelectionResult {
    pub plan: CommandPlan,
    /// About the workspace, the environment and the certificates; the request's own are on
    /// `plan`, and a caller printing both would say each twice.
    pub warnings: Vec<String>,
}

/// `copySelection`: resolve a selector to one request and plan its command, with run's target
/// options and run's environment selection, so `copy` and `run` cannot disagree about the call.
///
/// `select` defaults to failing on ambiguity; `dynamic` is where a `{{$name}}` gets its value.
pub fn copy_selection(
    args: &CopySelectionArgs,
    select: Option<&dyn SelectionPort>,
    dynamic: &mut dyn DynamicSource,
) -> Result<CopySelectionResult, PremanError> {
    let port = select.unwrap_or(&FAIL_ON_AMBIGUITY);
    let ws = require_workspace(&args.dir)?;
    let requests = list_requests(&ws)?;
    let target = match select_target(&requests, args.selector.as_deref(), port)? {
        RunTarget::Request(entry) => entry,
        // One request per copy: N commands is not a command, and the count is what tells the
        // user their selector was wider than they meant.
        RunTarget::Group(group) => {
            return Err(PremanError::new(format!(
                "\"{}\" is a {} of {} requests",
                group.path,
                group.kind.name(),
                group.requests.len()
            ))
            .with_exit_code(Exit::Cli)
            .with_details(
                std::iter::once(COPY_ONE_DETAIL.to_owned()).chain(
                    group
                        .requests
                        .iter()
                        .map(|entry| format!("  {}", entry.path)),
                ),
            ));
        }
    };
    let environment = select_environment(&ws, &args.env, port)?;
    let mut warnings = match environment {
        None => vec![NO_ENVIRONMENT_WARNING.to_owned()],
        Some(_) => Vec::new(),
    };

    let config = load_preman_config(&ws)?;
    let mut layers = vec![TlsCertLayer {
        label: CLI_CERT_LABEL.to_owned(),
        base_dir: args.cert_base_dir.clone(),
        input: args.tls_certs.clone(),
    }];
    if let Some(config) = &config {
        layers.push(TlsCertLayer {
            label: CONFIG_CERT_LABEL.to_owned(),
            base_dir: config.base_dir.clone(),
            input: config.tls_input(),
        });
    }
    let tls_certs = resolve_tls_certs(&layers)?;
    warnings.extend(tls_certs.warnings.iter().cloned());

    let store = VariableStore::new()
        .with_scope(Scope::Globals, load_globals(&ws)?)
        .with_scope(
            Scope::Environment,
            environment
                .map(|environment| environment.values)
                .unwrap_or_default(),
        )
        .with_scope(Scope::Local, args.vars.clone());
    let files = FileReader::new(
        args.working_dir.as_deref().unwrap_or(&ws.root),
        args.insecure_file_read,
    )?;

    let plan = plan_command(PlanCommandArgs {
        root: &ws.root,
        entry: &target,
        store: &store,
        draft: args.draft.as_ref(),
        url_override: args.url.as_deref(),
        tls_override: args.tls,
        tls_certs: Some(&tls_certs),
        files: Some(&files),
        dynamic,
    })?;
    Ok(CopySelectionResult { plan, warnings })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_spaced_token_text_when_named_then_it_matches_the_regex_group() {
        assert_eq!(token_name("  name  "), "name");
        assert_eq!(token_name("a b"), "a b");
        assert_eq!(token_name("   "), " ");
        assert_eq!(token_name("x"), "x");
        assert_eq!(token_name(" x"), "x");
    }

    #[test]
    fn given_dynamic_and_stored_tokens_when_revealed_then_only_stored_ones_are_named() {
        let store = VariableStore::new()
            .with_scope(Scope::Globals, [("host", "g"), ("token", "g")])
            .with_scope(Scope::Environment, [("token", "e")]);
        let authored = ["{{host}}/{{$guid}}/{{ token }}/{{missing}}/{{token}}".to_owned()];
        let revealed = revealed_in(&authored, &store);
        let named: Vec<_> = revealed
            .iter()
            .map(|r| (r.name.as_str(), r.scope))
            .collect();
        assert_eq!(named, [("host", "globals"), ("token", "environment")]);
    }
}
