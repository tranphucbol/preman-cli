//! `http/request.ts`: a parsed `http-request` turned into what `invoke_http` sends. The
//! pre-request scripts see it as authored, `{{variables}}` and all, and it is resolved once,
//! after them, as Postman does (decision 101).

use preman_errors::PremanError;
use preman_scripts::live::{LiveBody, LiveRequest, Property, Url as LiveUrl};
use preman_vars::interpolate::{DynamicSource, interpolate, interpolate_strict};
use preman_vars::store::VariableStore;
use preman_workspace::files::{FileReader, ResolvedAuth, ScriptLevel};
use preman_yaml::Value as Yaml;
use url::Url;

use super::auth::apply_auth;
use super::body::{
    BodyBytes, BuildBodyOptions, FILE_MODE, FORM_DATA_MODE, GRAPHQL_MODE, RAW_MODE,
    URLENCODED_MODE, WireBody, body_content_type, build_body, form_body_of, form_part_properties,
    read_request_body,
};
use super::headers::{
    KeyValue, find_header, js_trim, normalize_properties, set_header_if_absent, yaml_to_json,
};
use super::query::merge_query;
use super::target::{
    HttpTarget, ResolveHttpUrlOptions, ResolvedHttpUrl, path_portion, resolve_http_url,
};

const DEFAULT_METHOD: &str = "GET";
const CONTENT_TYPE: &str = "content-type";
const SCRIPT_TARGET_SOURCE: &str = "pre-request script";
const HTTP_METHODS: [&str; 7] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];
const STRUCTURED_BODY_MODES: [&str; 3] = [FORM_DATA_MODE, FILE_MODE, GRAPHQL_MODE];
const MULTIPART_CONTENT_TYPE: &str = "multipart/form-data; boundary=";
const HTTP_SCHEMES: [&str; 2] = ["http", "https"];
const URL_LABEL: &str = "url";
const URL_PATH_LABEL: &str = "url path";
const BODY_LABEL: &str = "request body";
/// Any path will do: only the origin of `--url` is wanted from it.
const ROOT_PATH: &str = "/";

/// `BuildHttpRequestOptions`.
pub struct BuildHttpRequestOptions<'a> {
    /// The parsed `http-request`, defaults applied.
    pub request: &'a Yaml,
    /// Already walked up the tree; `None` means unauthenticated.
    pub auth: Option<&'a ResolvedAuth>,
    pub store: &'a VariableStore,
    /// `--url`; replaces the origin only.
    pub url_override: Option<&'a str>,
    pub tls_override: Option<bool>,
    /// `None` refuses file-backed bodies (`NO_FILES`).
    pub files: Option<&'a FileReader>,
    /// Test seam for byte-exact multipart assertions.
    pub boundary: Option<String>,
    pub dynamic: &'a mut dyn DynamicSource,
}

/// `BuiltHttpRequest`.
#[derive(Debug, Clone, PartialEq)]
pub struct BuiltHttpRequest {
    pub url: Url,
    pub method: String,
    pub headers: Vec<KeyValue>,
    pub body: Option<BodyBytes>,
    pub target: HttpTarget,
    pub warnings: Vec<String>,
}

/// `BuiltLiveHttpRequest`: the request as the file has it, for the pre-request scripts to edit.
#[derive(Debug, Clone)]
pub struct BuiltLiveHttpRequest {
    pub request: LiveRequest,
    /// What the scripts were handed, so anything else in `request` is what they wrote.
    authored: LiveRequest,
}

/// The request once the scripts have run: resolved, with auth rendered, and as wire values.
#[derive(Debug, Clone)]
pub struct ResolvedHttpRequest {
    /// What the post-response scripts see.
    pub request: LiveRequest,
    pub sent: BuiltHttpRequest,
}

/// How an unresolved `{{name}}` is treated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pass {
    /// It fails the run: literal braces must not go out on the wire.
    Send,
    /// It stays visible: the one-pass build behind a copied command (decision 044) shows what
    /// the scripts would have had to define. The url still resolves strictly, to name a target.
    Show,
}

fn property(entry: &KeyValue) -> Property {
    Property {
        key: entry.key.clone(),
        value: entry.value.clone(),
        disabled: entry.disabled == Some(true),
        part: None,
    }
}

fn key_value(property: &Property) -> KeyValue {
    KeyValue {
        key: property.key.clone(),
        value: property.value.clone(),
        disabled: property.disabled.then_some(true),
    }
}

fn field<'a>(request: &'a Yaml, name: &str) -> Option<&'a Yaml> {
    match request {
        Yaml::Map(map) => map.get(name),
        _ => None,
    }
}

fn text(request: &Yaml, name: &str) -> Option<String> {
    match field(request, name) {
        Some(Yaml::Str(text)) => Some(text.clone()),
        _ => None,
    }
}

fn validate_method(value: &str) -> Result<String, PremanError> {
    let method = value.trim().to_uppercase();
    if !HTTP_METHODS.contains(&method.as_str()) {
        return Err(
            PremanError::new(format!("unsupported HTTP method \"{value}\""))
                .with_details([format!("supported methods: {}", HTTP_METHODS.join(", "))]),
        );
    }
    Ok(method)
}

fn strict(
    text: &str,
    store: &VariableStore,
    label: &str,
    dynamic: &mut dyn DynamicSource,
) -> Result<String, PremanError> {
    interpolate_strict(text, store, label, &mut Vec::new(), dynamic)
}

fn resolve_text(
    text: &str,
    store: &VariableStore,
    label: &str,
    pass: Pass,
    dynamic: &mut dyn DynamicSource,
) -> Result<String, PremanError> {
    match pass {
        Pass::Send => strict(text, store, label, dynamic),
        Pass::Show => Ok(interpolate(text, store, &mut Vec::new(), dynamic)?.text),
    }
}

fn known_mode(mode: &str) -> bool {
    mode == RAW_MODE || body_content_type(mode).is_some() || STRUCTURED_BODY_MODES.contains(&mode)
}

fn has_override(url_override: Option<&str>) -> bool {
    url_override.is_some_and(|o| !o.trim().is_empty())
}

fn query_params(request: &Yaml, raw_url: &str) -> Result<Vec<KeyValue>, PremanError> {
    let source = field(request, "queryParams").map(yaml_to_json);
    normalize_properties(source.as_ref(), &format!("queryParams in {raw_url}"))
}

/// `--url` as an origin, with the warnings it carries.
fn override_origin(url_override: Option<&str>) -> Result<Option<ResolvedHttpUrl>, PremanError> {
    if !has_override(url_override) {
        return Ok(None);
    }
    resolve_http_url(&ResolveHttpUrlOptions {
        raw_url: ROOT_PATH.into(),
        override_url: url_override.map(str::to_owned),
        tls_override: None,
    })
    .map(Some)
}

/// The url the scripts are handed. `--url` replaces the origin before they run, so an
/// unresolvable `{{admin_http_url}}` is never in front of them.
fn template_url_text(raw_url: &str, url_override: Option<&str>) -> Result<String, PremanError> {
    Ok(match override_origin(url_override)? {
        Some(origin) => format!("{}{}", origin.target.origin, path_portion(raw_url)),
        None => js_trim(raw_url).to_owned(),
    })
}

/// `mergeQuery` before anything is resolved: the params to append after the url's own, disabled
/// ones last, and the keys the url already carries.
fn split_params(url: &LiveUrl, params: &[KeyValue]) -> (Vec<Property>, Vec<String>) {
    let mut keys: Vec<String> = url.query().all().iter().map(|p| p.key.clone()).collect();
    let mut appended = Vec::new();
    let mut duplicated = Vec::new();
    for param in params.iter().filter(|p| p.disabled != Some(true)) {
        if keys.contains(&param.key) {
            duplicated.push(param.key.clone());
            continue;
        }
        keys.push(param.key.clone());
        appended.push(property(param));
    }
    appended.extend(
        params
            .iter()
            .filter(|p| p.disabled == Some(true))
            .map(property),
    );
    (appended, duplicated)
}

fn duplicated_warning(duplicated: &[String]) -> Option<String> {
    (!duplicated.is_empty()).then(|| {
        format!(
            "query params already in the url were not appended twice: {}",
            duplicated.join(", ")
        )
    })
}

/// The url as the file has it, resolved: the request's own params are resolved one by one and
/// merged into it, so a value holding `&` stays one value.
fn resolve_authored_url(
    raw_url: &str,
    params: &[KeyValue],
    options: &mut BuildHttpRequestOptions<'_>,
) -> Result<(ResolvedHttpUrl, Vec<String>), PremanError> {
    let store = options.store;
    // With --url the origin is replaced outright, so an unresolvable {{admin_http_url}} must not
    // block the run; only the path still has to resolve.
    let resolved_raw = if has_override(options.url_override) {
        strict(
            &path_portion(raw_url),
            store,
            URL_PATH_LABEL,
            options.dynamic,
        )?
    } else {
        strict(raw_url, store, URL_LABEL, options.dynamic)?
    };
    let mut resolved = resolve_http_url(&ResolveHttpUrlOptions {
        raw_url: resolved_raw,
        override_url: options.url_override.map(str::to_owned),
        tls_override: options.tls_override,
    })?;
    let mut enabled = Vec::new();
    for param in params.iter().filter(|p| p.disabled != Some(true)) {
        let label = format!("query param \"{}\"", param.key);
        enabled.push(KeyValue {
            value: strict(&param.value, store, &label, options.dynamic)?,
            ..param.clone()
        });
    }
    let duplicated = merge_query(&mut resolved.url, &enabled);
    Ok((resolved, duplicated))
}

/// A url a script edited, resolved as the text it now reads, as Postman resolves a url.
fn resolve_scripted_url(
    scripted: &LiveUrl,
    raw_url: &str,
    options: &mut BuildHttpRequestOptions<'_>,
) -> Result<ResolvedHttpUrl, PremanError> {
    // Only to tell a script that edited the url from one that moved it to another host: a file
    // url that does not resolve is one the script replaced, and the script's own url is what
    // has to resolve.
    let authored = resolve_authored_url(raw_url, &[], options)
        .ok()
        .map(|(resolved, _)| resolved);
    let text = strict(
        &scripted.to_string(),
        options.store,
        URL_LABEL,
        options.dynamic,
    )?;
    let resolve = |tls_override| {
        resolve_http_url(&ResolveHttpUrlOptions {
            raw_url: text.clone(),
            override_url: None,
            tls_override,
        })
    };
    let resolved = resolve(None)?;
    let Some(authored) = authored else {
        return Ok(ResolvedHttpUrl {
            target: HttpTarget {
                source: SCRIPT_TARGET_SOURCE.into(),
                ..resolved.target
            },
            ..resolved
        });
    };
    let same_host = resolved.url.host_str() == authored.url.host_str()
        && resolved.url.port() == authored.url.port();
    if !same_host {
        // A script that named another host named its scheme too.
        return Ok(ResolvedHttpUrl {
            target: HttpTarget {
                source: SCRIPT_TARGET_SOURCE.into(),
                ..resolved.target
            },
            warnings: authored.warnings,
            ..resolved
        });
    }
    let resolved = resolve(options.tls_override)?;
    Ok(ResolvedHttpUrl {
        target: HttpTarget {
            source: authored.target.source,
            ..resolved.target
        },
        warnings: authored.warnings,
        ..resolved
    })
}

/// `buildLiveHttpRequest`: the request as the file has it, nothing resolved, for the scripts to
/// edit. Auth is not in it: the block renders after the scripts, so a token they fetch is sent.
pub fn build_live_http_request(
    mut options: BuildHttpRequestOptions<'_>,
) -> Result<BuiltLiveHttpRequest, PremanError> {
    build_live(&mut options)
}

fn build_live(
    options: &mut BuildHttpRequestOptions<'_>,
) -> Result<BuiltLiveHttpRequest, PremanError> {
    let request = options.request;
    let method =
        validate_method(&text(request, "method").unwrap_or_else(|| DEFAULT_METHOD.into()))?;
    let raw_url = text(request, "url").unwrap_or_default();
    let url_text = template_url_text(&raw_url, options.url_override)?;
    let url = match LiveUrl::parse_template(&url_text, Vec::new()) {
        Ok(url) => url,
        Err(unparsed) => {
            // A url with no host yet: the resolved one says what is missing, and how to fix it.
            resolve_authored_url(&raw_url, &[], options)?;
            return Err(unparsed);
        }
    };

    let header_source = field(request, "headers").map(yaml_to_json);
    let headers = normalize_properties(header_source.as_ref(), &format!("headers in {raw_url}"))?;
    let (appended, _) = split_params(&url, &query_params(request, &raw_url)?);
    let url = LiveUrl::parse_template(&url_text, appended)?;

    let body_source = field(request, "body").map(yaml_to_json);
    let parsed = read_request_body(body_source.as_ref(), &raw_url)?;
    // A structured body is materialised after the scripts; they see its mode, not its bytes, and
    // a form's parts, which they may edit.
    let body = if STRUCTURED_BODY_MODES.contains(&parsed.mode.as_str()) {
        let parts = if parsed.mode == FORM_DATA_MODE {
            form_part_properties(body_source.as_ref())
        } else {
            Vec::new()
        };
        LiveBody::new(Some(parsed.mode.as_str()), "", Vec::new()).with_formdata(parts)
    } else {
        LiveBody::new(
            Some(parsed.mode.as_str()),
            parsed.raw,
            parsed
                .urlencoded
                .unwrap_or_default()
                .iter()
                .map(property)
                .collect(),
        )
    };
    let live = LiveRequest::http(url, method, headers.iter().map(property).collect(), body);
    Ok(BuiltLiveHttpRequest {
        authored: live.clone(),
        request: live,
    })
}

/// `resolveHttpRequest`: the request the scripts left, resolved once against the variables they
/// set, auth rendered, as wire values.
pub fn resolve_http_request(
    live: &BuiltLiveHttpRequest,
    mut options: BuildHttpRequestOptions<'_>,
) -> Result<ResolvedHttpRequest, PremanError> {
    resolve(live, &mut options, Pass::Send)
}

fn resolve(
    live: &BuiltLiveHttpRequest,
    options: &mut BuildHttpRequestOptions<'_>,
    pass: Pass,
) -> Result<ResolvedHttpRequest, PremanError> {
    let request = options.request;
    let store = options.store;
    let scripted = &live.request;
    let authored = &live.authored;
    let raw_url = text(request, "url").unwrap_or_default();
    let params = query_params(request, &raw_url)?;
    let mut warnings = Vec::new();

    // An untouched url resolves as the file has it, so a param's value is encoded on its own.
    let (resolved, duplicated) = if scripted.url() == authored.url() {
        resolve_authored_url(&raw_url, &params, options)?
    } else {
        let (_, duplicated) = split_params(
            &LiveUrl::parse_template(
                &template_url_text(&raw_url, options.url_override)?,
                Vec::new(),
            )?,
            &params,
        );
        (
            resolve_scripted_url(scripted.url(), &raw_url, options)?,
            duplicated,
        )
    };
    let ResolvedHttpUrl {
        mut url,
        target,
        warnings: url_warnings,
    } = resolved;
    warnings.extend(url_warnings);
    warnings.extend(duplicated_warning(&duplicated));

    let mut headers = Vec::new();
    for entry in scripted.headers().all() {
        if entry.disabled {
            headers.push(key_value(entry));
            continue;
        }
        let from_file = authored.headers().all().contains(entry);
        let label = format!("header \"{}\"", entry.key);
        let value = resolve_text(&entry.value, store, &label, pass, options.dynamic)?;
        // A blank value in the file reads as unfinished; one a script set was meant.
        if from_file && value.is_empty() {
            continue;
        }
        headers.push(KeyValue {
            key: entry.key.clone(),
            value,
            disabled: None,
        });
    }
    // Rendered last, as Postman's signers run: a header or param of the same name, the file's or
    // a script's, gives way to the auth block.
    let auth_warnings = apply_auth(
        options.auth.map(|a| &a.auth),
        &mut headers,
        &mut url,
        store,
        options.dynamic,
    )?;
    // Silent inherited auth is exactly how a stale token turns into an unexplained 401.
    if let Some(auth) = options
        .auth
        .filter(|a| a.origin.level != ScriptLevel::Request)
    {
        warnings.push(format!("auth inherited from {}", auth.origin.label));
    }
    warnings.extend(auth_warnings);

    let body_source = field(request, "body").map(yaml_to_json);
    let parsed = read_request_body(body_source.as_ref(), &raw_url)?;
    let edited = scripted.body();
    let structured = STRUCTURED_BODY_MODES.contains(&parsed.mode.as_str());
    let mut prepared = None;
    // Parts a script edited are still a multipart form, so they are encoded as authored ones are.
    let parts_edited = parsed.mode == FORM_DATA_MODE
        && edited.formdata().changed()
        && edited.mode() == Some(FORM_DATA_MODE)
        && edited.raw().is_empty()
        && !edited.urlencoded().changed();
    let body = if structured && (!edited.changed() || parts_edited) {
        let scripted_parts = parts_edited.then(|| form_body_of(edited.formdata().all()));
        let built = build_body(BuildBodyOptions {
            body: scripted_parts.as_ref().or(body_source.as_ref()),
            store,
            files: options.files,
            dynamic: &mut *options.dynamic,
            boundary: options.boundary.clone(),
            request_label: Some(text(request, "name").unwrap_or_else(|| raw_url.clone())),
        })?;
        warnings.extend(built.warnings);
        // A graphql body is text, which the post-response scripts can read back.
        let raw = match &built.wire.content {
            Some(BodyBytes::Text(text)) => text.clone(),
            _ => String::new(),
        };
        prepared = Some(built.wire);
        LiveBody::new(Some(parsed.mode.as_str()), raw, Vec::new())
            .with_formdata(edited.formdata().all().to_vec())
    } else {
        if !structured {
            let authored_body = body_source.as_ref().and_then(|b| b.as_object());
            let present = |name: &str| {
                authored_body
                    .and_then(|b| b.get(name))
                    .is_some_and(|v| !crate::js::is_undefined(v))
            };
            if parsed.mode == URLENCODED_MODE && present("urlencoded") && present("content") {
                warnings.push("body.content ignored because body.urlencoded is present".into());
            }
            if !parsed.mode.is_empty() && !parsed.raw.is_empty() && !known_mode(&parsed.mode) {
                warnings.push(format!(
                    "unknown body type \"{}\"; content sent without a generated Content-Type",
                    parsed.mode
                ));
            }
        }
        let raw = resolve_text(edited.raw(), store, BODY_LABEL, pass, options.dynamic)?;
        let mut fields = Vec::new();
        for entry in edited.urlencoded().all() {
            if entry.disabled {
                fields.push(entry.clone());
                continue;
            }
            let label = format!("body field \"{}\"", entry.key);
            fields.push(Property {
                value: resolve_text(&entry.value, store, &label, pass, options.dynamic)?,
                ..entry.clone()
            });
        }
        LiveBody::new(edited.mode(), raw, fields)
    };

    let disabled_query = scripted
        .url()
        .query()
        .all()
        .iter()
        .filter(|entry| entry.disabled)
        .cloned()
        .collect();
    let resolved = LiveRequest::http(
        LiveUrl::parse(url.as_str(), disabled_query)?,
        scripted.method(),
        headers.iter().map(property).collect(),
        body,
    );
    let mut sent = finalise_http_request(&resolved, &target, prepared.as_ref())?;
    warnings.append(&mut sent.warnings);
    sent.warnings = warnings;
    Ok(ResolvedHttpRequest {
        request: resolved,
        sent,
    })
}

/// `finaliseHttpRequest`: a possibly script-edited request as wire values, without
/// interpolating again.
pub fn finalise_http_request(
    request: &LiveRequest,
    target: &HttpTarget,
    prepared: Option<&WireBody>,
) -> Result<BuiltHttpRequest, PremanError> {
    let method = validate_method(request.method())?;
    let shown = request.url().to_string();
    let url = Url::parse(&shown)
        .map_err(|_| PremanError::new(format!("request url \"{shown}\" is not a valid url")))?;
    if !HTTP_SCHEMES.contains(&url.scheme()) {
        return Err(PremanError::new(format!(
            "request url \"{shown}\" uses an unsupported scheme {}:",
            url.scheme()
        ))
        .with_details(["only http and https are supported"]));
    }

    let mut headers: Vec<KeyValue> = request.headers().enabled().map(key_value).collect();
    let live = request.body();
    let wire = match prepared {
        Some(wire) if !live.changed() => wire.clone(),
        _ => WireBody {
            content: live.to_wire().map(BodyBytes::Text),
            content_type: live.content_type().map(str::to_owned),
        },
    };
    let mut warnings = Vec::new();
    if let (Some(_), Some(content_type)) = (&wire.content, &wire.content_type) {
        if content_type.starts_with(MULTIPART_CONTENT_TYPE)
            && find_header(&headers, CONTENT_TYPE).is_some()
        {
            warnings
                .push("explicit Content-Type overrides the generated multipart boundary".into());
        }
        set_header_if_absent(&mut headers, CONTENT_TYPE, content_type);
    }
    let origin = url.origin().ascii_serialization();
    let source = if origin == target.origin {
        target.source.clone()
    } else {
        SCRIPT_TARGET_SOURCE.into()
    };
    let tls = url.scheme() == "https";
    Ok(BuiltHttpRequest {
        url,
        method,
        headers,
        body: wire.content,
        target: HttpTarget {
            origin,
            tls,
            source,
        },
        warnings,
    })
}

/// `buildHttpRequest`: the one-pass build for callers that do not run scripts.
pub fn build_http_request(
    mut options: BuildHttpRequestOptions<'_>,
) -> Result<BuiltHttpRequest, PremanError> {
    let live = build_live(&mut options)?;
    Ok(resolve(&live, &mut options, Pass::Show)?.sent)
}
