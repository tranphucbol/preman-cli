//! `test/http.test.ts` ported (ADR 028): the header, query, target, auth, cookie and request-body
//! helpers of `packages/core/src/http/`.
//!
//! Adapted rather than skipped:
//! - The TypeScript fakes a `FileReader` (`resolve` answers `/work/receipt.txt`, `read` answers
//!   `receipt`). The Rust `FileReader` reads the disk, so the suites that pass `files` get a
//!   throwaway directory holding `receipt.txt` with those bytes.
//! - `Buffer.isBuffer(built.body)` reads as `BodyBytes::Binary`, a string body as `BodyBytes::Text`.
//! - `live.request.<list>.toJSON()` reads as `PropertyList::all()`.
//!
//! Nothing in the suite was skipped.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use indexmap::IndexMap;
use preman_errors::PremanError;
use preman_http::auth::apply_auth;
use preman_http::body::{BodyBytes, read_request_body, render_body};
use preman_http::cookies::CookieJar;
use preman_http::headers::{
    KeyValue, drop_empty_values, find_header, json_to_yaml, normalize_key_values, replace_header,
    set_header_if_absent, to_outgoing_headers,
};
use preman_http::query::merge_query;
use preman_http::request::{
    BuildHttpRequestOptions, BuiltHttpRequest, BuiltLiveHttpRequest, build_http_request,
    build_live_http_request, resolve_http_request,
};
use preman_http::target::{
    HttpTarget, ResolveHttpUrlOptions, ResolvedHttpUrl, path_portion, resolve_http_url, search,
};
use preman_scripts::live::{FormPart, FormSource, NewProperty, Property};
use preman_scripts::send::HeaderValue;
use preman_vars::interpolate::NoGenerators;
use preman_vars::store::{Scope, VariableStore};
use preman_workspace::files::{FileReader, ResolvedAuth, ScriptLevel, ScriptOrigin};
use preman_yaml::value::Value as Yaml;
use serde_json::{Value, json};
use url::Url;

fn kv(key: &str, value: &str) -> KeyValue {
    KeyValue {
        key: key.to_owned(),
        value: value.to_owned(),
        disabled: None,
    }
}

fn kv_disabled(key: &str, value: &str) -> KeyValue {
    KeyValue {
        disabled: Some(true),
        ..kv(key, value)
    }
}

fn pairs(headers: &[KeyValue]) -> IndexMap<String, String> {
    headers
        .iter()
        .map(|h| (h.key.clone(), h.value.clone()))
        .collect()
}

fn map(entries: &[(&str, &str)]) -> IndexMap<String, String> {
    entries
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

fn url(text: &str) -> Url {
    Url::parse(text).unwrap()
}

fn ok<T>(result: Result<T, PremanError>) -> T {
    result.unwrap_or_else(|error| panic!("{}: {:?}", error.message, error.details))
}

fn failure<T: std::fmt::Debug>(result: Result<T, PremanError>) -> PremanError {
    match result {
        Ok(value) => panic!("expected a PremanError, got {value:?}"),
        Err(error) => error,
    }
}

fn yaml(value: Value) -> Yaml {
    json_to_yaml(&value).unwrap()
}

// --- normalizeKeyValues ---------------------------------------------------------------------

#[test]
fn given_a_map_when_normalized_then_every_entry_is_kept() {
    let source = json!({ "X-Trace": "abc", "page": 2, "exact": true });
    assert_eq!(
        ok(normalize_key_values(Some(&source), "headers")),
        vec![kv("X-Trace", "abc"), kv("page", "2"), kv("exact", "true")]
    );
}

#[test]
fn given_an_array_when_normalized_then_disabled_entries_are_dropped() {
    let source = json!([
        { "key": "transaction_id", "value": "1", "disabled": true },
        { "key": "start_time", "value": "2" },
        { "key": "no_value" },
    ]);
    assert_eq!(
        ok(normalize_key_values(Some(&source), "query params")),
        vec![kv("start_time", "2"), kv("no_value", "")]
    );
}

#[test]
fn given_a_null_value_when_normalized_then_it_becomes_an_empty_string() {
    let source = json!({ "authorization": null });
    assert_eq!(
        ok(normalize_key_values(Some(&source), "headers")),
        vec![kv("authorization", "")]
    );
}

#[test]
fn given_an_unreadable_source_when_normalized_then_preman_error_explains_both_shapes() {
    assert!(normalize_key_values(Some(&json!("nope")), "headers").is_err());
    let error = failure(normalize_key_values(Some(&json!(7)), "headers"));
    assert!(
        error.message.contains("could not read headers"),
        "{}",
        error.message
    );
    assert!(
        error.details.join(" ").contains("list of {key, value}"),
        "{:?}",
        error.details
    );
}

#[test]
fn given_undefined_when_normalized_then_the_list_is_empty() {
    assert_eq!(ok(normalize_key_values(None, "headers")), Vec::new());
}

// --- header helpers -------------------------------------------------------------------------

fn helper_headers() -> Vec<KeyValue> {
    vec![
        kv("Content-Type", "application/json"),
        kv("authorization", ""),
    ]
}

#[test]
fn given_mixed_case_when_looked_up_then_the_match_is_case_insensitive() {
    let headers = helper_headers();
    assert_eq!(
        find_header(&headers, "content-type").map(|h| h.value.as_str()),
        Some("application/json")
    );
    assert_eq!(find_header(&headers, "missing"), None);
}

#[test]
fn given_a_blank_value_when_dropped_then_the_header_is_unset() {
    assert_eq!(
        drop_empty_values(&helper_headers()),
        vec![kv("Content-Type", "application/json")]
    );
}

#[test]
fn given_an_existing_header_when_set_if_absent_then_the_authors_value_wins() {
    let mut list = vec![kv("Content-Type", "text/plain")];
    set_header_if_absent(&mut list, "content-type", "application/json");
    set_header_if_absent(&mut list, "accept", "application/json");
    assert_eq!(
        pairs(&list),
        map(&[
            ("Content-Type", "text/plain"),
            ("accept", "application/json")
        ])
    );
}

#[test]
fn given_repeated_keys_when_sent_out_then_they_become_an_array() {
    let list = vec![kv("x-tag", "a"), kv("X-Tag", "b"), kv("accept", "*/*")];
    let expected: IndexMap<String, HeaderValue> = [
        (
            "x-tag".to_owned(),
            HeaderValue::Many(vec!["a".to_owned(), "b".to_owned()]),
        ),
        ("accept".to_owned(), HeaderValue::One("*/*".to_owned())),
    ]
    .into_iter()
    .collect();
    assert_eq!(to_outgoing_headers(&list), expected);
}

#[test]
fn given_no_match_when_replace_header_then_nothing_changes() {
    let mut list = vec![kv("accept", "*/*")];
    assert_eq!(
        replace_header(&mut list, "Authorization", "Bearer x"),
        Vec::<String>::new()
    );
    assert_eq!(list, vec![kv("accept", "*/*")]);
}

#[test]
fn given_two_enabled_matches_when_replace_header_then_one_remains_in_the_first_position() {
    let mut list = vec![
        kv("authorization", "one"),
        kv("accept", "*/*"),
        kv("Authorization", "two"),
    ];
    assert_eq!(
        replace_header(&mut list, "Authorization", "Bearer x"),
        vec!["one", "two"]
    );
    assert_eq!(
        list,
        vec![kv("Authorization", "Bearer x"), kv("accept", "*/*")]
    );
}

#[test]
fn given_a_disabled_match_when_replace_header_then_it_survives_untouched() {
    let mut list = vec![kv_disabled("Authorization", "parked")];
    assert_eq!(
        replace_header(&mut list, "Authorization", "Bearer x"),
        Vec::<String>::new()
    );
    assert_eq!(list, vec![kv_disabled("Authorization", "parked")]);
}

// --- mergeQuery -----------------------------------------------------------------------------

#[test]
fn given_a_param_already_in_the_url_when_merged_then_it_is_not_sent_twice() {
    let mut target = url("http://host/api?error_code=20&exact=true");
    let skipped = merge_query(
        &mut target,
        &[kv("error_code", "20"), kv("exact", "true"), kv("page", "2")],
    );
    assert_eq!(skipped, vec!["error_code", "exact"]);
    assert_eq!(search(&target), "?error_code=20&exact=true&page=2");
}

#[test]
fn given_no_params_when_merged_then_the_url_is_untouched() {
    let mut target = url("http://host/api?a=1");
    assert_eq!(merge_query(&mut target, &[]), Vec::<String>::new());
    assert_eq!(search(&target), "?a=1");
}

// --- resolveHttpUrl -------------------------------------------------------------------------

fn resolve(
    raw_url: &str,
    override_url: Option<&str>,
    tls_override: Option<bool>,
) -> Result<ResolvedHttpUrl, PremanError> {
    resolve_http_url(&ResolveHttpUrlOptions {
        raw_url: raw_url.to_owned(),
        override_url: override_url.map(str::to_owned),
        tls_override,
    })
}

#[test]
fn given_an_absolute_url_when_resolved_then_the_origin_comes_from_the_request() {
    let resolved = ok(resolve("https://api.example.com/v1/users?a=1", None, None));
    assert_eq!(
        resolved.url.as_str(),
        "https://api.example.com/v1/users?a=1"
    );
    assert_eq!(
        resolved.target,
        HttpTarget {
            origin: "https://api.example.com".into(),
            tls: true,
            source: "request url".into(),
        }
    );
}

#[test]
fn given_no_scheme_when_resolved_then_http_is_assumed() {
    assert_eq!(
        ok(resolve("localhost:8080/health", None, None))
            .url
            .as_str(),
        "http://localhost:8080/health"
    );
}

#[test]
fn given_an_unresolved_base_variable_when_resolved_then_the_error_names_the_way_out() {
    let error = failure(resolve("/api/v1/login", None, None));
    assert!(
        error.message.contains("could not determine an HTTP origin"),
        "{}",
        error.message
    );
    assert!(
        error.details.join(" ").contains("--url <origin>"),
        "{:?}",
        error.details
    );
}

#[test]
fn given_an_override_when_resolved_then_only_the_origin_is_replaced() {
    let resolved = ok(resolve(
        "{{admin_http_url}}/api/v1/login?a=1",
        Some("127.0.0.1:3000"),
        None,
    ));
    assert_eq!(
        resolved.url.as_str(),
        "http://127.0.0.1:3000/api/v1/login?a=1"
    );
    assert_eq!(resolved.target.source, "--url");
}

#[test]
fn given_an_override_with_a_path_when_resolved_then_the_path_is_ignored_with_a_warning() {
    let resolved = ok(resolve(
        "http://old/api/v1/login",
        Some("http://new/ignored"),
        None,
    ));
    assert_eq!(resolved.url.as_str(), "http://new/api/v1/login");
    assert!(
        resolved.warnings.join(" ").contains("ignored"),
        "{:?}",
        resolved.warnings
    );
}

#[test]
fn given_a_tls_override_when_resolved_then_the_scheme_is_forced() {
    assert_eq!(
        ok(resolve("http://host/x", None, Some(true))).url.scheme(),
        "https"
    );
    assert_eq!(
        ok(resolve("https://host/x", None, Some(false)))
            .url
            .scheme(),
        "http"
    );
}

#[test]
fn given_a_non_http_scheme_when_resolved_then_it_is_rejected() {
    failure(resolve("ws://host/socket", None, None));
}

#[test]
fn given_any_url_when_only_the_path_is_wanted_then_the_origin_is_stripped() {
    assert_eq!(
        path_portion("https://host:8443/api/v1/login?a=1"),
        "/api/v1/login?a=1"
    );
    assert_eq!(path_portion("{{base}}/api"), "/api");
    assert_eq!(path_portion("http://host"), "/");
}

// --- applyAuth ------------------------------------------------------------------------------

fn auth_store() -> VariableStore {
    VariableStore::new().with_scope(
        Scope::Environment,
        [
            ("jwt_token", "tok-1"),
            ("user", "admin"),
            ("pass", "s3cret"),
        ],
    )
}

fn auth(
    block: Value,
    headers: &mut Vec<KeyValue>,
    target: &mut Url,
) -> Result<Vec<String>, PremanError> {
    let block = json_to_yaml(&block);
    apply_auth(
        block.as_ref(),
        headers,
        target,
        &auth_store(),
        &mut NoGenerators,
    )
}

fn host() -> Url {
    url("http://host/x")
}

fn bearer() -> Value {
    json!({ "type": "bearer", "credentials": { "token": "{{jwt_token}}" } })
}

#[test]
fn given_bearer_auth_when_applied_then_the_header_carries_the_token() {
    let mut headers = Vec::new();
    let warnings = ok(auth(bearer(), &mut headers, &mut host()));
    assert_eq!(pairs(&headers), map(&[("Authorization", "Bearer tok-1")]));
    assert_eq!(warnings, Vec::<String>::new());
}

#[test]
fn given_credentials_as_a_list_when_applied_then_they_read_the_same_as_a_map() {
    let mut headers = Vec::new();
    // The shape every migrated request carries: Postman's own model keys credentials by entry.
    ok(auth(
        json!({ "type": "bearer", "credentials": [{ "key": "token", "value": "{{jwt_token}}" }] }),
        &mut headers,
        &mut host(),
    ));
    assert_eq!(pairs(&headers), map(&[("Authorization", "Bearer tok-1")]));
}

#[test]
fn given_basic_auth_when_applied_then_the_credentials_are_base64() {
    let mut headers = Vec::new();
    ok(auth(
        json!({ "type": "basic", "credentials": { "username": "{{user}}", "password": "{{pass}}" } }),
        &mut headers,
        &mut host(),
    ));
    assert_eq!(
        find_header(&headers, "authorization").map(|h| h.value.clone()),
        Some(format!("Basic {}", STANDARD.encode("admin:s3cret")))
    );
}

#[test]
fn given_api_key_in_query_when_applied_then_the_url_carries_it() {
    let mut target = host();
    ok(auth(
        json!({ "type": "apikey", "credentials": { "key": "api_key", "value": "{{jwt_token}}", "in": "query" } }),
        &mut Vec::new(),
        &mut target,
    ));
    assert_eq!(search(&target), "?api_key=tok-1");
}

#[test]
fn given_api_key_in_query_clashing_with_an_authored_param_when_applied_then_the_block_wins() {
    // `searchParams.set` has always replaced, so the query path matched Postman before the
    // header path did. Asserted so the two halves cannot drift apart again.
    let mut target = url("http://host/x?api_key=stale");
    ok(auth(
        json!({ "type": "apikey", "credentials": { "key": "api_key", "value": "{{jwt_token}}", "in": "query" } }),
        &mut Vec::new(),
        &mut target,
    ));
    assert_eq!(search(&target), "?api_key=tok-1");
}

#[test]
fn given_an_authorization_header_and_a_bearer_block_when_applied_then_the_block_replaces_the_header()
 {
    // The configuration a curl paste plus a filled-in Auth tab leaves behind. Postman's signers
    // removeHeader() first, so the block is what goes on the wire and the paste is discarded.
    let mut headers = vec![kv("authorization", "Bearer mine")];
    let warnings = ok(auth(bearer(), &mut headers, &mut host()));
    assert_eq!(pairs(&headers), map(&[("Authorization", "Bearer tok-1")]));
    assert!(
        warnings
            .join(" ")
            .contains("bearer auth replaced request header \"Authorization\""),
        "{warnings:?}"
    );
}

#[test]
fn given_a_lowercase_authorization_header_when_applied_then_the_canonical_name_is_sent() {
    let mut headers = vec![kv("authorization", "Bearer mine")];
    ok(auth(bearer(), &mut headers, &mut host()));
    assert_eq!(headers, vec![kv("Authorization", "Bearer tok-1")]);
}

#[test]
fn given_two_enabled_authorization_headers_when_applied_then_only_the_block_remains() {
    let mut headers = vec![
        kv("X-Trace", "keep"),
        kv("authorization", "Bearer one"),
        kv("Authorization", "Bearer two"),
    ];
    ok(auth(bearer(), &mut headers, &mut host()));
    // The first match keeps its position; the duplicate goes, so the wire carries one.
    assert_eq!(
        headers,
        vec![kv("X-Trace", "keep"), kv("Authorization", "Bearer tok-1")]
    );
}

#[test]
fn given_a_disabled_authorization_header_when_applied_then_it_survives_and_nothing_warns() {
    let mut headers = vec![kv_disabled("Authorization", "Bearer parked")];
    let warnings = ok(auth(bearer(), &mut headers, &mut host()));
    assert_eq!(
        headers,
        vec![
            kv_disabled("Authorization", "Bearer parked"),
            kv("Authorization", "Bearer tok-1"),
        ]
    );
    assert_eq!(warnings, Vec::<String>::new());
}

#[test]
fn given_an_apikey_header_that_clashes_when_applied_then_the_block_replaces_it_and_the_warning_names_apikey()
 {
    let mut headers = vec![kv("X-Api-Key", "stale")];
    let warnings = ok(auth(
        json!({ "type": "apikey", "credentials": { "key": "X-Api-Key", "value": "{{jwt_token}}" } }),
        &mut headers,
        &mut host(),
    ));
    assert_eq!(headers, vec![kv("X-Api-Key", "tok-1")]);
    assert!(
        warnings
            .join(" ")
            .contains("apikey auth replaced request header \"X-Api-Key\""),
        "{warnings:?}"
    );
}

#[test]
fn given_noauth_and_an_authorization_header_when_applied_then_the_header_survives() {
    // Opting out of auth is not the same as deleting a header the file states literally.
    let mut headers = vec![kv("authorization", "Bearer mine")];
    let warnings = ok(auth(json!({ "type": "noauth" }), &mut headers, &mut host()));
    assert_eq!(headers, vec![kv("authorization", "Bearer mine")]);
    assert_eq!(warnings, Vec::<String>::new());
}

#[test]
fn given_an_empty_bearer_token_and_an_authorization_header_when_applied_then_the_header_survives() {
    let mut headers = vec![kv("authorization", "Bearer mine")];
    let warnings = ok(auth(
        json!({ "type": "bearer", "credentials": { "token": "" } }),
        &mut headers,
        &mut host(),
    ));
    assert_eq!(headers, vec![kv("authorization", "Bearer mine")]);
    assert!(
        warnings.join(" ").contains("bearer token is empty"),
        "{warnings:?}"
    );
}

#[test]
fn given_noauth_or_nothing_when_applied_then_no_header_is_added() {
    let mut headers = Vec::new();
    assert_eq!(
        ok(auth(json!({ "type": "noauth" }), &mut headers, &mut host())),
        Vec::<String>::new()
    );
    assert_eq!(
        ok(apply_auth(
            None,
            &mut headers,
            &mut host(),
            &auth_store(),
            &mut NoGenerators
        )),
        Vec::<String>::new()
    );
    assert_eq!(headers, Vec::new());
}

#[test]
fn given_an_empty_bearer_token_when_applied_then_it_warns_instead_of_sending_bearer() {
    let mut headers = Vec::new();
    let warnings = ok(auth(
        json!({ "type": "bearer", "credentials": { "token": "" } }),
        &mut headers,
        &mut host(),
    ));
    assert_eq!(headers, Vec::new());
    assert!(
        warnings.join(" ").contains("bearer token is empty"),
        "{warnings:?}"
    );
}

#[test]
fn given_an_unknown_auth_type_when_applied_then_the_error_lists_the_supported_ones() {
    let error = failure(auth(
        json!({ "type": "oauth2" }),
        &mut Vec::new(),
        &mut host(),
    ));
    assert!(
        error
            .message
            .contains("auth type \"oauth2\" is not supported"),
        "{}",
        error.message
    );
    assert!(
        error
            .details
            .join(" ")
            .contains("noauth, bearer, basic, apikey"),
        "{:?}",
        error.details
    );
}

// --- CookieJar ------------------------------------------------------------------------------

fn set_cookies(headers: &[&str]) -> Vec<String> {
    headers.iter().map(|h| (*h).to_owned()).collect()
}

#[test]
fn given_a_delete_then_set_pair_when_stored_then_the_live_value_is_kept() {
    // The admin backend clears the cookie at a legacy path before setting the real one.
    let mut jar = CookieJar::new();
    jar.store_from(
        &url("http://host/api/v1/login"),
        &set_cookies(&[
            "admin_csrf_token=; Path=/legacy; Max-Age=0",
            "admin_csrf_token=real-value; Path=/api/v1; HttpOnly",
        ]),
    );
    assert_eq!(jar.get("admin_csrf_token").as_deref(), Some("real-value"));
    assert_eq!(
        jar.header_for(&url("http://host/api/v1/auth/refresh"))
            .as_deref(),
        Some("admin_csrf_token=real-value")
    );
}

#[test]
fn given_a_path_scoped_cookie_when_another_path_is_requested_then_it_is_not_sent() {
    let mut jar = CookieJar::new();
    jar.store_from(
        &url("http://host/api/v1/login"),
        &set_cookies(&["sid=abc; Path=/api/v1"]),
    );
    assert_eq!(jar.header_for(&url("http://host/other")), None);
    assert_eq!(
        jar.header_for(&url("http://host/api/v1/users")).as_deref(),
        Some("sid=abc")
    );
}

#[test]
fn given_no_explicit_path_when_stored_then_the_default_is_the_directory() {
    let mut jar = CookieJar::new();
    jar.store_from(&url("http://host/api/v1/login"), &set_cookies(&["sid=abc"]));
    assert_eq!(
        jar.header_for(&url("http://host/api/v1/users")).as_deref(),
        Some("sid=abc")
    );
    assert_eq!(jar.header_for(&url("http://host/")), None);
}

#[test]
fn given_cookies_at_different_paths_when_sent_then_the_longer_path_comes_first() {
    let mut jar = CookieJar::new();
    jar.store_from(&url("http://host/"), &set_cookies(&["a=root; Path=/"]));
    jar.store_from(
        &url("http://host/api/v1/x"),
        &set_cookies(&["b=deep; Path=/api/v1"]),
    );
    assert_eq!(
        jar.header_for(&url("http://host/api/v1/x")).as_deref(),
        Some("b=deep; a=root")
    );
}

#[test]
fn given_another_host_when_requested_then_host_only_cookies_stay_home() {
    let mut jar = CookieJar::new();
    jar.store_from(&url("http://host/x"), &set_cookies(&["sid=abc; Path=/"]));
    assert_eq!(jar.header_for(&url("http://elsewhere/x")), None);
}

#[test]
fn given_an_expired_cookie_when_read_then_it_is_gone() {
    let mut jar = CookieJar::new();
    jar.store_from(
        &url("http://host/"),
        &set_cookies(&["sid=abc; Path=/; Expires=Thu, 01 Jan 1970 00:00:00 GMT"]),
    );
    assert!(!jar.has("sid"));
    assert_eq!(jar.to_object(), map(&[]));
}

#[test]
fn given_several_cookies_when_exposed_to_scripts_then_http_only_is_still_visible() {
    let mut jar = CookieJar::new();
    jar.store_from(
        &url("http://host/"),
        &set_cookies(&["sid=abc; Path=/; HttpOnly", "theme=dark; Path=/"]),
    );
    assert_eq!(jar.to_object(), map(&[("sid", "abc"), ("theme", "dark")]));
    assert!(jar.has("sid"));
    assert_eq!(jar.get("nope"), None);
}

// --- request bodies -------------------------------------------------------------------------

fn body_store() -> VariableStore {
    VariableStore::new().with_scope(Scope::Environment, [("sig", "a+b/c="), ("tenant", "acme")])
}

/// A directory standing in for the TypeScript's fake reader: `receipt.txt` reads as `receipt`.
fn receipt_dir() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "preman-http-test-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("receipt.txt"), b"receipt").unwrap();
    dir
}

fn files() -> FileReader {
    ok(FileReader::new(receipt_dir().to_str().unwrap(), false))
}

/// `httpRequest(body)`: the parsed request document, `body` omitted when undefined.
fn http_request(body: Option<Value>) -> Value {
    let mut request =
        json!({ "$kind": "http-request", "url": "http://host/pay", "method": "POST" });
    if let Some(body) = body {
        request["body"] = body;
    }
    request
}

fn body_of(request: &Value) -> Option<&Value> {
    request.get("body")
}

fn build(
    request: Value,
    files: Option<&FileReader>,
    boundary: Option<&str>,
) -> Result<BuiltHttpRequest, PremanError> {
    let request = yaml(request);
    let store = body_store();
    build_http_request(BuildHttpRequestOptions {
        request: &request,
        auth: None,
        store: &store,
        url_override: None,
        tls_override: None,
        files,
        boundary: boundary.map(str::to_owned),
        dynamic: &mut NoGenerators,
    })
}

/// What a run hands both builds: the request, its auth and the store, before and after scripts.
struct Run<'a> {
    request: Yaml,
    auth: Option<ResolvedAuth>,
    files: Option<&'a FileReader>,
    url_override: Option<&'a str>,
}

impl<'a> Run<'a> {
    fn new(request: Value) -> Self {
        Self {
            request: yaml(request),
            auth: None,
            files: None,
            url_override: None,
        }
    }

    fn with_auth(mut self, auth: Value) -> Self {
        self.auth = Some(ResolvedAuth {
            auth: yaml(auth),
            origin: ScriptOrigin {
                level: ScriptLevel::Request,
                label: "request".into(),
            },
        });
        self
    }

    fn with_files(mut self, files: &'a FileReader) -> Self {
        self.files = Some(files);
        self
    }

    fn with_url_override(mut self, url_override: &'a str) -> Self {
        self.url_override = Some(url_override);
        self
    }

    fn options<'b>(
        &'b self,
        store: &'b VariableStore,
        dynamic: &'b mut NoGenerators,
    ) -> BuildHttpRequestOptions<'b> {
        BuildHttpRequestOptions {
            request: &self.request,
            auth: self.auth.as_ref(),
            store,
            url_override: self.url_override,
            tls_override: None,
            files: self.files,
            boundary: None,
            dynamic,
        }
    }

    fn live(&self, store: &VariableStore) -> Result<BuiltLiveHttpRequest, PremanError> {
        build_live_http_request(self.options(store, &mut NoGenerators))
    }

    fn send(
        &self,
        live: &BuiltLiveHttpRequest,
        store: &VariableStore,
    ) -> Result<BuiltHttpRequest, PremanError> {
        Ok(resolve_http_request(live, self.options(store, &mut NoGenerators))?.sent)
    }
}

fn text(value: &str) -> Option<BodyBytes> {
    Some(BodyBytes::Text(value.to_owned()))
}

fn property(key: &str, value: &str, disabled: bool) -> Property {
    Property {
        key: key.to_owned(),
        value: value.to_owned(),
        disabled,
        part: None,
    }
}

#[test]
fn given_a_text_body_when_read_then_it_is_kept_verbatim() {
    let request = http_request(Some(json!({ "type": "json", "content": "{\"a\": 1}" })));
    let parsed = ok(read_request_body(body_of(&request), "http://host/pay"));
    assert_eq!(parsed.mode, "json");
    assert_eq!(parsed.raw, "{\"a\": 1}");
    assert_eq!(parsed.urlencoded, None);
    assert_eq!(
        ok(render_body(&parsed, &body_store(), &mut NoGenerators)).as_deref(),
        Some("{\"a\": 1}")
    );
}

#[test]
fn given_a_urlencoded_map_when_read_then_the_fields_keep_their_order() {
    let request = http_request(Some(
        json!({ "type": "urlencoded", "content": { "clientid": "11", "sig": "{{sig}}" } }),
    ));
    let parsed = ok(read_request_body(body_of(&request), "http://host/pay"));
    assert_eq!(
        parsed.urlencoded,
        Some(vec![kv("clientid", "11"), kv("sig", "{{sig}}")])
    );
    assert_eq!(parsed.raw, "");
}

#[test]
fn given_a_urlencoded_list_when_read_then_disabled_fields_remain_inspectable_but_are_not_rendered()
{
    let request = http_request(Some(json!({
        "type": "urlencoded",
        "content": [
            { "key": "keep", "value": "1" },
            { "key": "skip", "value": "2", "disabled": true },
        ],
    })));
    let parsed = ok(read_request_body(body_of(&request), "http://host/pay"));
    assert_eq!(
        parsed.urlencoded,
        Some(vec![kv("keep", "1"), kv_disabled("skip", "2")])
    );
    assert_eq!(
        ok(render_body(&parsed, &body_store(), &mut NoGenerators)).as_deref(),
        Some("keep=1")
    );
}

#[test]
fn given_a_urlencoded_field_when_rendered_then_the_resolved_value_is_percent_encoded() {
    let request = http_request(Some(
        json!({ "type": "urlencoded", "content": { "sig": "{{sig}}", "to": "{{tenant}}" } }),
    ));
    let parsed = ok(read_request_body(body_of(&request), "http://host/pay"));
    assert_eq!(
        ok(render_body(&parsed, &body_store(), &mut NoGenerators)).as_deref(),
        Some("sig=a%2Bb%2Fc%3D&to=acme")
    );
}

#[test]
fn given_no_urlencoded_fields_when_rendered_then_there_is_no_body() {
    let request = http_request(Some(json!({ "type": "urlencoded", "content": {} })));
    let parsed = ok(read_request_body(body_of(&request), "http://host/pay"));
    assert_eq!(
        ok(render_body(&parsed, &body_store(), &mut NoGenerators)),
        None
    );
}

#[test]
fn given_only_disabled_urlencoded_fields_when_rendered_then_there_is_no_body() {
    let request = http_request(Some(json!({
        "type": "urlencoded",
        "content": [{ "key": "skip", "value": "{{missing}}", "disabled": true }],
    })));
    let parsed = ok(read_request_body(body_of(&request), "http://host/pay"));
    assert_eq!(
        ok(render_body(&parsed, &body_store(), &mut NoGenerators)),
        None
    );
}

#[test]
fn given_a_structured_body_that_is_not_urlencoded_when_read_then_preman_error() {
    let request = http_request(Some(json!({ "type": "json", "content": { "a": "1" } })));
    let error = failure(read_request_body(body_of(&request), "http://host/pay"));
    assert!(error.message.contains("urlencoded"), "{}", error.message);
}

#[test]
fn given_a_urlencoded_body_when_built_then_the_form_content_type_is_set() {
    let built = ok(build(
        http_request(Some(
            json!({ "type": "urlencoded", "content": { "sig": "{{sig}}" } }),
        )),
        None,
        None,
    ));
    assert_eq!(built.body, text("sig=a%2Bb%2Fc%3D"));
    assert_eq!(
        pairs(&built.headers)
            .get("content-type")
            .map(String::as_str),
        Some("application/x-www-form-urlencoded")
    );
}

#[test]
fn given_multipart_body_when_build_request_then_content_type_carries_boundary() {
    let files = files();
    let built = ok(build(
        http_request(Some(json!({
            "type": "formdata",
            "formdata": [{ "key": "note", "type": "text", "value": "one" }],
        }))),
        Some(&files),
        Some("test-boundary"),
    ));
    assert!(
        matches!(built.body, Some(BodyBytes::Binary(_))),
        "{:?}",
        built.body
    );
    assert_eq!(
        pairs(&built.headers)
            .get("content-type")
            .map(String::as_str),
        Some("multipart/form-data; boundary=test-boundary")
    );
}

#[test]
fn given_explicit_content_type_with_form_data_when_build_request_then_warns_about_boundary() {
    let files = files();
    let mut request = http_request(Some(json!({
        "type": "formdata",
        "formdata": [{ "key": "note", "type": "text", "value": "one" }],
    })));
    request["headers"] = json!({ "Content-Type": "multipart/form-data; boundary=authored" });
    let built = ok(build(request, Some(&files), Some("generated")));
    assert_eq!(
        pairs(&built.headers)
            .get("Content-Type")
            .map(String::as_str),
        Some("multipart/form-data; boundary=authored")
    );
    assert!(
        built
            .warnings
            .iter()
            .any(|w| w == "explicit Content-Type overrides the generated multipart boundary"),
        "{:?}",
        built.warnings
    );
}

#[test]
fn given_raw_body_when_build_request_then_it_does_not_warn_about_an_unknown_type() {
    let built = ok(build(
        http_request(Some(json!({ "type": "raw", "content": "raw bytes" }))),
        None,
        None,
    ));
    assert_eq!(built.body, text("raw bytes"));
    assert_eq!(built.warnings, Vec::<String>::new());
}

#[test]
fn given_body_without_type_when_build_request_then_it_does_not_warn_about_an_unknown_type() {
    let built = ok(build(
        http_request(Some(json!({ "content": "raw bytes" }))),
        None,
        None,
    ));
    assert_eq!(built.body, text("raw bytes"));
    assert_eq!(built.warnings, Vec::<String>::new());
}

#[test]
fn given_script_replacing_structured_body_when_resolved_then_script_body_wins() {
    let files = files();
    let run = Run::new(http_request(Some(
        json!({ "type": "file", "file": { "src": "receipt.txt" } }),
    )))
    .with_files(&files);
    let store = body_store();
    let mut live = ok(run.live(&store));
    let body = live.request.body_mut();
    ok(body.set_mode(Some("text")));
    ok(body.set_raw("replacement"));

    let built = ok(run.send(&live, &store));
    assert_eq!(built.body, text("replacement"));
    assert_eq!(
        pairs(&built.headers)
            .get("content-type")
            .map(String::as_str),
        Some("text/plain")
    );
}

fn form_parts_request() -> Value {
    http_request(Some(json!({
        "type": "formdata",
        "content": [
            { "key": "clientid", "type": "text", "value": "1" },
            { "key": "receipt", "type": "file", "src": "receipt.txt" },
        ],
    })))
}

#[test]
fn given_form_data_parts_under_content_when_read_then_no_error() {
    let request = form_parts_request();
    let parsed = ok(read_request_body(body_of(&request), "http://host/pay"));
    assert_eq!(parsed.mode, "formdata");
    assert_eq!(parsed.raw, "");
}

#[test]
fn given_a_form_data_map_under_content_when_read_then_the_error_asks_for_a_list() {
    let request = http_request(Some(json!({ "type": "formdata", "content": { "a": "1" } })));
    let error = failure(read_request_body(body_of(&request), "http://host/pay"));
    assert_eq!(
        error.message,
        "body.content in http://host/pay must be a list of parts when body.type is formdata"
    );
}

#[test]
fn given_form_data_parts_under_content_when_built_live_then_scripts_see_each_part() {
    let files = files();
    let run = Run::new(form_parts_request()).with_files(&files);
    let live = ok(run.live(&body_store()));
    let parts = live.request.body().formdata().all();
    assert_eq!(
        parts
            .iter()
            .map(|part| (part.key.as_str(), part.value.as_str()))
            .collect::<Vec<_>>(),
        [("clientid", "1"), ("receipt", "")]
    );
    let file = parts[1]
        .part
        .as_ref()
        .expect("the file part keeps its type");
    assert_eq!(file.kind.as_deref(), Some("file"));
    assert_eq!(file.src, Some(FormSource::One("receipt.txt".to_owned())));
}

#[test]
fn given_a_script_upserting_a_form_data_part_when_resolved_then_the_multipart_sends_it() {
    let files = files();
    let run = Run::new(form_parts_request()).with_files(&files);
    let store = body_store();
    let mut live = ok(run.live(&store));
    ok(live.request.body_mut().formdata_mut().upsert(NewProperty {
        part: Some(FormPart {
            kind: Some("text".to_owned()),
            ..FormPart::default()
        }),
        ..new_property("clientid", "2")
    }));

    let built = ok(run.send(&live, &store));
    let sent = String::from_utf8_lossy(built.body.as_ref().unwrap().as_bytes()).into_owned();
    assert!(sent.contains("name=\"clientid\"\r\n\r\n2\r\n"), "{sent}");
    assert!(
        sent.contains("name=\"receipt\"; filename=\"receipt.txt\""),
        "{sent}"
    );
    assert!(
        pairs(&built.headers)
            .get("content-type")
            .is_some_and(|value| value.starts_with("multipart/form-data; boundary=")),
        "{:?}",
        built.headers
    );
}

#[test]
fn given_disabled_authored_entries_when_built_live_then_scripts_see_them_but_the_wire_does_not() {
    let mut request = http_request(Some(json!({
        "type": "urlencoded",
        "content": [
            { "key": "keep", "value": "1" },
            { "key": "skip-form", "value": "2", "disabled": true },
        ],
    })));
    request["headers"] = json!([
        { "key": "X-Keep", "value": "yes" },
        { "key": "X-Skip", "value": "no", "disabled": true },
    ]);
    request["queryParams"] = json!([
        { "key": "keep", "value": "yes" },
        { "key": "skip-query", "value": "no", "disabled": true },
    ]);
    let run = Run::new(request);
    let store = body_store();
    let live = ok(run.live(&store));

    assert!(
        live.request
            .headers()
            .all()
            .contains(&property("X-Skip", "no", true)),
        "{:?}",
        live.request.headers().all()
    );
    assert!(
        live.request
            .url()
            .query()
            .all()
            .contains(&property("skip-query", "no", true)),
        "{:?}",
        live.request.url().query().all()
    );
    assert!(
        live.request
            .body()
            .urlencoded()
            .all()
            .contains(&property("skip-form", "2", true)),
        "{:?}",
        live.request.body().urlencoded().all()
    );

    let built = ok(run.send(&live, &store));
    assert_eq!(
        built.headers,
        vec![
            kv("X-Keep", "yes"),
            kv("content-type", "application/x-www-form-urlencoded"),
        ]
    );
    assert_eq!(built.url.as_str(), "http://host/pay?keep=yes");
    assert_eq!(built.body, text("keep=1"));
}

#[test]
fn given_script_rewritten_origin_when_resolved_then_target_matches_the_final_url() {
    let run = Run::new(http_request(None));
    let store = body_store();
    let mut live = ok(run.live(&store));
    ok(live.request.set_url("https://other.example:8443/pay"));

    assert_eq!(
        ok(run.send(&live, &store)).target,
        HttpTarget {
            origin: "https://other.example:8443".into(),
            tls: true,
            source: "pre-request script".into(),
        }
    );
}

#[test]
fn given_script_rewritten_url_on_the_same_host_when_resolved_then_target_names_the_file() {
    let run = Run::new(http_request(None));
    let store = body_store();
    let mut live = ok(run.live(&store));
    ok(live.request.set_url("http://host/pay?rewritten=true"));

    assert_eq!(
        ok(run.send(&live, &store)).target,
        HttpTarget {
            origin: "http://host".into(),
            tls: false,
            source: "request url".into(),
        }
    );
}

#[test]
fn given_url_override_superseded_by_script_when_resolved_then_target_names_the_script() {
    let run = Run::new(http_request(None)).with_url_override("http://override.example");
    let store = body_store();
    let mut live = ok(run.live(&store));
    ok(live.request.set_url("https://script.example/pay"));

    assert_eq!(
        ok(run.send(&live, &store)).target,
        HttpTarget {
            origin: "https://script.example".into(),
            tls: true,
            source: "pre-request script".into(),
        }
    );
}

fn new_property(key: &str, value: &str) -> NewProperty {
    NewProperty {
        key: Some(key.to_owned()),
        value: value.to_owned(),
        disabled: false,
        part: None,
    }
}

fn templated_request() -> Value {
    json!({
        "url": "{{base}}/pay?inurl={{nonce}}",
        "method": "POST",
        "headers": { "X-Nonce": "{{nonce}}" },
        "queryParams": [{ "key": "nonce", "value": "{{nonce}}" }],
        "body": { "type": "urlencoded", "content": { "nonce": "{{nonce}}" } },
    })
}

fn templated_store() -> VariableStore {
    VariableStore::new().with_scope(
        Scope::Environment,
        [("base", "http://host"), ("nonce", "previous")],
    )
}

#[test]
fn given_templates_when_built_live_then_scripts_see_them_unresolved() {
    let run = Run::new(templated_request()).with_auth(bearer());
    let live = ok(run.live(&templated_store()));

    assert_eq!(
        live.request.url().to_string(),
        "{{base}}/pay?inurl={{nonce}}&nonce={{nonce}}"
    );
    assert_eq!(
        live.request.headers().all(),
        vec![property("X-Nonce", "{{nonce}}", false)]
    );
    assert_eq!(
        live.request.body().urlencoded().all(),
        vec![property("nonce", "{{nonce}}", false)]
    );
}

#[test]
fn given_a_variable_a_script_set_when_resolved_then_every_field_sends_the_new_value() {
    let run = Run::new(templated_request());
    let mut store = templated_store();
    let live = ok(run.live(&store));
    store.set(Scope::Environment, "nonce", "fresh");

    let built = ok(run.send(&live, &store));
    assert_eq!(
        built.url.as_str(),
        "http://host/pay?inurl=fresh&nonce=fresh"
    );
    assert_eq!(
        pairs(&built.headers).get("X-Nonce").map(String::as_str),
        Some("fresh")
    );
    assert_eq!(built.body, text("nonce=fresh"));
}

#[test]
fn given_a_query_param_a_script_added_when_resolved_then_it_follows_the_authored_ones() {
    let run = Run::new(templated_request());
    let store = templated_store();
    let mut live = ok(run.live(&store));
    live.request
        .url_mut()
        .query_mut()
        .add(new_property("signed", "{{nonce}}"))
        .unwrap();

    assert_eq!(
        ok(run.send(&live, &store)).url.as_str(),
        "http://host/pay?inurl=previous&nonce=previous&signed=previous"
    );
}

#[test]
fn given_a_token_a_script_set_when_resolved_then_the_auth_block_sends_it() {
    let run = Run::new(http_request(None)).with_auth(bearer());
    let mut store = body_store();
    let live = ok(run.live(&store));
    assert_eq!(live.request.headers().all(), Vec::new());
    store.set(Scope::Environment, "jwt_token", "fetched");

    let built = ok(run.send(&live, &store));
    assert_eq!(
        pairs(&built.headers)
            .get("Authorization")
            .map(String::as_str),
        Some("Bearer fetched")
    );
}

#[test]
fn given_an_authorization_header_a_script_set_when_resolved_then_the_auth_block_replaces_it() {
    let run = Run::new(http_request(None)).with_auth(bearer());
    let mut store = body_store();
    store.set(Scope::Environment, "jwt_token", "authored");
    let mut live = ok(run.live(&store));
    live.request
        .headers_mut()
        .upsert(new_property("Authorization", "Bearer scripted"))
        .unwrap();

    let built = ok(run.send(&live, &store));
    assert_eq!(
        pairs(&built.headers)
            .get("Authorization")
            .map(String::as_str),
        Some("Bearer authored")
    );
    assert_eq!(
        built.warnings,
        [
            "bearer auth replaced request header \"Authorization\"; delete the auth block to send the header instead"
        ]
    );
}

#[test]
fn given_an_unresolved_variable_when_resolved_then_it_fails_but_a_shown_build_keeps_it() {
    let mut request = http_request(Some(json!({ "type": "raw", "content": "{{missing}}" })));
    request["headers"] = json!({ "X-Missing": "{{missing}}" });
    let run = Run::new(request.clone());
    let store = body_store();
    let live = ok(run.live(&store));
    let error = failure(run.send(&live, &store));
    assert!(
        error.message.contains("header \"X-Missing\""),
        "{}",
        error.message
    );

    let shown = ok(build(request, None, None));
    assert_eq!(shown.body, text("{{missing}}"));
}
