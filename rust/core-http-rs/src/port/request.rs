//! `http/request.ts`: a parsed `http-request` turned into what `invoke_http` sends, in two passes
//! around the pre-request scripts (decision 039).

use core_errors_rs::PremanError;
use core_scripts_rs::live::{
    LiveBody, LiveRequest, NewProperty, Property, PropertyList, Url as LiveUrl,
};
use core_vars_rs::port::interpolate::{DynamicSource, interpolate_strict};
use core_vars_rs::port::store::VariableStore;
use core_vars_rs::port::template::{
    Entry, EntryList, Template, TemplateOptions, resolve_list, resolve_list_again,
};
use core_workspace_rs::port::files::{FileReader, ResolvedAuth, ScriptLevel};
use core_yaml_rs::Value as Yaml;
use indexmap::IndexMap;
use url::Url;

use super::auth::apply_auth;
use super::body::{
    BodyBytes, BuildBodyOptions, FILE_MODE, FORM_DATA_MODE, GRAPHQL_MODE, RAW_MODE,
    URLENCODED_MODE, WireBody, body_content_type, build_body, read_request_body,
};
use super::headers::{
    KeyValue, drop_empty_values, find_header, normalize_properties, set_header_if_absent,
    yaml_to_json,
};
use super::query::merge_query;
use super::target::{HttpTarget, ResolveHttpUrlOptions, path_portion, resolve_http_url};

const DEFAULT_METHOD: &str = "GET";
const CONTENT_TYPE: &str = "content-type";
const SCRIPT_TARGET_SOURCE: &str = "pre-request script";
const HTTP_METHODS: [&str; 7] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];
const STRUCTURED_BODY_MODES: [&str; 3] = [FORM_DATA_MODE, FILE_MODE, GRAPHQL_MODE];
const MULTIPART_CONTENT_TYPE: &str = "multipart/form-data; boundary=";
const HTTP_SCHEMES: [&str; 2] = ["http", "https"];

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

/// The templates `resolveAgain` closes over in the TypeScript.
#[derive(Debug, Clone, Default)]
pub struct ResolveAgain {
    headers: IndexMap<String, Template>,
    fields: IndexMap<String, Template>,
    raw: Option<Template>,
}

/// `BuiltLiveHttpRequest`.
#[derive(Debug, Clone)]
pub struct BuiltLiveHttpRequest {
    pub request: LiveRequest,
    pub target: HttpTarget,
    /// A structured body materialised before scripts, so file selection cannot be scripted. It is
    /// stale once a script edits the body; a script cannot replace the body object in Rust, so
    /// `changed` alone is the TypeScript's identity check.
    pub wire_body: Option<WireBody>,
    pub warnings: Vec<String>,
    pub again: ResolveAgain,
}

/// A `PropertyList` seen as the list `resolve_list_again` writes back to.
struct Entries<'a>(&'a mut PropertyList);

impl EntryList for Entries<'_> {
    fn all(&self) -> Vec<Entry> {
        self.0.all().iter().map(key_value).collect()
    }
    fn upsert(&mut self, entry: Entry) {
        // The list is not frozen before the request is sent, so the upsert cannot fail.
        let _ = self.0.upsert(NewProperty {
            key: Some(entry.key),
            value: entry.value,
            disabled: entry.disabled == Some(true),
        });
    }
}

fn key_value(property: &Property) -> KeyValue {
    KeyValue {
        key: property.key.clone(),
        value: property.value.clone(),
        disabled: property.disabled.then_some(true),
    }
}

fn property(entry: &KeyValue) -> Property {
    Property {
        key: entry.key.clone(),
        value: entry.value.clone(),
        disabled: entry.disabled == Some(true),
    }
}

impl ResolveAgain {
    /// `resolveAgain`: the request's own templates resolved a second time, after the scripts.
    pub fn apply(
        &mut self,
        request: &mut LiveRequest,
        store: &VariableStore,
        dynamic: &mut dyn DynamicSource,
    ) -> Result<(), PremanError> {
        resolve_list_again(
            &mut Entries(request.headers_mut()),
            &mut self.headers,
            store,
            dynamic,
        )?;
        let body = request.body_mut();
        resolve_list_again(
            &mut Entries(body.urlencoded_mut()),
            &mut self.fields,
            store,
            dynamic,
        )?;
        if let Some(template) = &mut self.raw {
            let raw = template.send(body.raw(), store, dynamic)?;
            body.set_raw(&raw)?;
        }
        Ok(())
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

fn known_mode(mode: &str) -> bool {
    mode == RAW_MODE || body_content_type(mode).is_some() || STRUCTURED_BODY_MODES.contains(&mode)
}

/// `buildLiveHttpRequest`: interpolate, resolve the target and render auth into the object
/// scripts edit. Order matters: the query merges before auth, so an `apikey` in the query lands
/// after the request's own params.
pub fn build_live_http_request(
    options: BuildHttpRequestOptions<'_>,
) -> Result<BuiltLiveHttpRequest, PremanError> {
    let BuildHttpRequestOptions {
        request,
        auth,
        store,
        url_override,
        tls_override,
        files,
        boundary,
        dynamic,
    } = options;
    let mut warnings = Vec::new();
    let method =
        validate_method(&text(request, "method").unwrap_or_else(|| DEFAULT_METHOD.into()))?;
    let raw_url = text(request, "url").unwrap_or_default();

    let has_override = url_override.is_some_and(|o| !o.trim().is_empty());
    // With --url the origin is replaced outright, so an unresolvable {{admin_http_url}} must not
    // block the run; only the path still has to resolve.
    let resolved_raw = if has_override {
        strict(&path_portion(&raw_url), store, "url path", dynamic)?
    } else {
        strict(&raw_url, store, "url", dynamic)?
    };
    let resolved = resolve_http_url(&ResolveHttpUrlOptions {
        raw_url: resolved_raw,
        override_url: url_override.map(str::to_owned),
        tls_override,
    })?;
    warnings.extend(resolved.warnings);
    let mut url = resolved.url;

    let header_source = field(request, "headers").map(yaml_to_json);
    let authored_headers = resolve_list(
        &normalize_properties(header_source.as_ref(), &format!("headers in {raw_url}"))?,
        store,
        |key| format!("header \"{key}\""),
        dynamic,
    )?;
    let mut headers = drop_empty_values(&authored_headers.entries);

    let query_source = field(request, "queryParams").map(yaml_to_json);
    let mut params = Vec::new();
    for param in normalize_properties(query_source.as_ref(), &format!("queryParams in {raw_url}"))?
    {
        let value = if param.disabled == Some(true) {
            param.value
        } else {
            strict(
                &param.value,
                store,
                &format!("query param \"{}\"", param.key),
                dynamic,
            )?
        };
        params.push(KeyValue { value, ..param });
    }
    let (disabled, enabled): (Vec<KeyValue>, Vec<KeyValue>) =
        params.into_iter().partition(|p| p.disabled == Some(true));
    let duplicated = merge_query(&mut url, &enabled);
    if !duplicated.is_empty() {
        warnings.push(format!(
            "query params already in the url were not appended twice: {}",
            duplicated.join(", ")
        ));
    }

    let auth_warnings = apply_auth(
        auth.map(|a| &a.auth),
        &mut headers,
        &mut url,
        store,
        dynamic,
    )?;
    // Silent inherited auth is exactly how a stale token turns into an unexplained 401.
    if let Some(auth) = auth.filter(|a| a.origin.level != ScriptLevel::Request) {
        warnings.push(format!("auth inherited from {}", auth.origin.label));
    }
    warnings.extend(auth_warnings);

    let body_source = field(request, "body").map(yaml_to_json);
    let parsed = read_request_body(body_source.as_ref(), &raw_url)?;
    let mut structured = None;
    if STRUCTURED_BODY_MODES.contains(&parsed.mode.as_str()) {
        let built = build_body(BuildBodyOptions {
            body: body_source.as_ref(),
            store,
            files,
            dynamic: &mut *dynamic,
            boundary,
            request_label: Some(text(request, "name").unwrap_or_else(|| raw_url.clone())),
        })?;
        structured = Some(built.wire);
        warnings.extend(built.warnings);
    } else {
        let authored = body_source.as_ref().and_then(|b| b.as_object());
        let present = |name: &str| {
            authored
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
    let structured_raw = match structured.as_ref().and_then(|w| w.content.as_ref()) {
        Some(BodyBytes::Text(text)) => text.clone(),
        _ => String::new(),
    };
    // A graphql body is materialised, not templated, so it has no template to resolve again.
    let raw_template = if parsed.mode == GRAPHQL_MODE || parsed.raw.is_empty() {
        None
    } else {
        Some(Template::new(
            &parsed.raw,
            store,
            "request body",
            TemplateOptions::default(),
            dynamic,
        )?)
    };
    let raw = if parsed.mode == GRAPHQL_MODE {
        structured_raw
    } else {
        raw_template
            .as_ref()
            .map(|t| t.resolved().to_owned())
            .unwrap_or_default()
    };
    let authored_fields = resolve_list(
        parsed.urlencoded.as_deref().unwrap_or_default(),
        store,
        |key| format!("body field \"{key}\""),
        dynamic,
    )?;
    let live_url = LiveUrl::parse(url.as_str(), disabled.iter().map(property).collect())?;
    let body = LiveBody::new(
        Some(parsed.mode.as_str()),
        raw,
        authored_fields.entries.iter().map(property).collect(),
    );
    let live = LiveRequest::http(
        live_url,
        method,
        headers.iter().map(property).collect(),
        body,
    );
    Ok(BuiltLiveHttpRequest {
        request: live,
        target: resolved.target,
        wire_body: structured,
        warnings,
        again: ResolveAgain {
            headers: authored_headers.templates,
            fields: authored_fields.templates,
            raw: raw_template,
        },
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
    options: BuildHttpRequestOptions<'_>,
) -> Result<BuiltHttpRequest, PremanError> {
    let built = build_live_http_request(options)?;
    let mut finalised =
        finalise_http_request(&built.request, &built.target, built.wire_body.as_ref())?;
    let mut warnings = built.warnings;
    warnings.append(&mut finalised.warnings);
    finalised.warnings = warnings;
    Ok(finalised)
}
