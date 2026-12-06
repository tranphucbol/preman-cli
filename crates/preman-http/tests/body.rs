//! `test/body.test.ts` ported (ADR 028): `buildBody` for every authored body mode.
//!
//! Adapted rather than skipped:
//! - The TypeScript fakes a `FileReader` whose `read` answers `FILE_BYTES` for any source. The
//!   Rust `FileReader` reads the disk, so each test gets a throwaway directory holding every file
//!   the suite names, each with `FILE_BYTES` as its content.
//! - `givenInterpolatedFileSrc_whenBuild_thenTokenResolvedBeforeRead` spies on `read`. Here the
//!   directory holds `receipt.pdf` and no `{{file}}`, so a build that reads `FILE_BYTES` proves
//!   the token was resolved before the read.
//! - A string `content` reads as `BodyBytes::Text`, a `Buffer` as `BodyBytes::Binary`.
//!
//! Nothing in the suite was skipped.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use preman_errors::PremanError;
use preman_http::body::{BodyBytes, BuildBodyOptions, BuiltBody, WireBody, build_body};
use preman_vars::interpolate::NoGenerators;
use preman_vars::store::{Scope, VariableStore};
use preman_workspace::files::FileReader;
use serde_json::{Value, json};

const FILE_BYTES: [u8; 4] = [0, 1, 2, 255];
const BOUNDARY: &str = "fixed-boundary";
/// Every file a test in this suite names.
const FILE_NAMES: [&str; 3] = ["receipt.pdf", "data.bin", "bad\nname.txt"];

fn store() -> VariableStore {
    VariableStore::new().with_scope(
        Scope::Environment,
        [("value", "a+b"), ("file", "receipt.pdf")],
    )
}

fn work_dir() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "preman-body-test-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    for name in FILE_NAMES {
        std::fs::write(dir.join(name), FILE_BYTES).unwrap();
    }
    dir
}

fn files() -> FileReader {
    FileReader::new(work_dir().to_str().unwrap(), false)
        .unwrap_or_else(|error| panic!("{}", error.message))
}

fn build(
    body: Value,
    boundary: Option<&str>,
    label: Option<&str>,
) -> Result<BuiltBody, PremanError> {
    let files = files();
    build_body(BuildBodyOptions {
        body: Some(&body),
        store: &store(),
        files: Some(&files),
        dynamic: &mut NoGenerators,
        boundary: boundary.map(str::to_owned),
        request_label: label.map(str::to_owned),
    })
}

fn ok(result: Result<BuiltBody, PremanError>) -> BuiltBody {
    result.unwrap_or_else(|error| panic!("{}: {:?}", error.message, error.details))
}

fn failure(result: Result<BuiltBody, PremanError>) -> PremanError {
    match result {
        Ok(built) => panic!("expected a PremanError, got {built:?}"),
        Err(error) => error,
    }
}

fn text(content: &str, content_type: Option<&str>) -> WireBody {
    WireBody {
        content: Some(BodyBytes::Text(content.to_owned())),
        content_type: content_type.map(str::to_owned),
    }
}

/// `content?.toString()`: the bytes as UTF-8, lossily as `Buffer#toString` decodes them.
fn as_string(wire: &WireBody) -> String {
    wire.content
        .as_ref()
        .map(|c| String::from_utf8_lossy(c.as_bytes()).into_owned())
        .unwrap_or_default()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn given_raw_json_body_when_build_then_unchanged_string_and_json_content_type() {
    let result = ok(build(
        json!({ "type": "json", "content": "{\"a\":1}" }),
        None,
        None,
    ));
    assert_eq!(result.wire, text("{\"a\":1}", Some("application/json")));
}

#[test]
fn given_structured_urlencoded_when_build_then_percent_encoded_pairs() {
    let result = ok(build(
        json!({ "type": "urlencoded", "urlencoded": [{ "key": "sig", "value": "{{value}}" }] }),
        None,
        None,
    ));
    assert_eq!(
        result.wire,
        text("sig=a%2Bb", Some("application/x-www-form-urlencoded"))
    );
}

#[test]
fn given_structured_urlencoded_with_disabled_entry_when_build_then_entry_dropped() {
    let result = ok(build(
        json!({
            "type": "urlencoded",
            "urlencoded": [{ "key": "skip", "value": "{{missing}}", "disabled": true }],
        }),
        None,
        None,
    ));
    assert_eq!(result.wire, WireBody::default());
}

#[test]
fn given_urlencoded_with_both_content_and_array_when_build_then_array_wins_with_warning() {
    let result = ok(build(
        json!({ "type": "urlencoded", "content": "old=1", "urlencoded": { "current": "2" } }),
        None,
        None,
    ));
    assert_eq!(
        result.wire.content,
        Some(BodyBytes::Text("current=2".to_owned()))
    );
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w == "body.content ignored because body.urlencoded is present"),
        "{:?}",
        result.warnings
    );
}

#[test]
fn given_form_data_text_parts_when_build_then_boundary_delimited_bytes() {
    let result = ok(build(
        json!({ "type": "formdata", "formdata": [{ "key": "note", "type": "text", "value": "{{value}}" }] }),
        Some(BOUNDARY),
        None,
    ));
    assert_eq!(
        as_string(&result.wire),
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"note\"\r\n\r\na+b\r\n--{BOUNDARY}--\r\n"
        )
    );
    assert_eq!(
        result.wire.content_type.as_deref(),
        Some(format!("multipart/form-data; boundary={BOUNDARY}").as_str())
    );
}

#[test]
fn given_form_data_file_part_when_build_then_filename_and_content_type_headers_present() {
    let result = ok(build(
        json!({ "type": "formdata", "formdata": [{ "key": "receipt", "type": "file", "src": "receipt.pdf" }] }),
        Some(BOUNDARY),
        None,
    ));
    let content = result.wire.content.as_ref().unwrap().as_bytes();
    let tail = format!("\r\n--{BOUNDARY}--\r\n").len();
    let head = String::from_utf8_lossy(&content[..content.len() - FILE_BYTES.len() - tail]);
    assert!(
        head.contains(
            "Content-Disposition: form-data; name=\"receipt\"; filename=\"receipt.pdf\"\r\nContent-Type: application/pdf"
        ),
        "{head}"
    );
    assert!(contains(content, &FILE_BYTES));
}

#[test]
fn given_mixed_form_data_when_build_then_every_wire_byte_matches() {
    let result = ok(build(
        json!({
            "type": "formdata",
            "formdata": [
                { "key": "note", "type": "text", "value": "one" },
                { "key": "receipt", "type": "file", "src": "receipt.pdf" },
            ],
        }),
        Some(BOUNDARY),
        None,
    ));
    let mut expected = Vec::new();
    expected.extend_from_slice(
        format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"note\"\r\n\r\none\r\n")
            .as_bytes(),
    );
    expected.extend_from_slice(
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"receipt\"; filename=\"receipt.pdf\"\r\nContent-Type: application/pdf\r\n\r\n"
        )
        .as_bytes(),
    );
    expected.extend_from_slice(&FILE_BYTES);
    expected.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    assert_eq!(result.wire.content, Some(BodyBytes::Binary(expected)));
}

#[test]
fn given_form_data_file_part_with_explicit_content_type_when_build_then_explicit_type_used() {
    let result = ok(build(
        json!({
            "type": "formdata",
            "formdata": [{ "key": "data", "type": "file", "src": "receipt.pdf", "contentType": "application/x-receipt" }],
        }),
        Some(BOUNDARY),
        None,
    ));
    assert!(as_string(&result.wire).contains("Content-Type: application/x-receipt"));
}

#[test]
fn given_form_data_key_with_quote_when_build_then_escaped_in_disposition() {
    let result = ok(build(
        json!({ "type": "formdata", "formdata": [{ "key": "a\"b\\c", "type": "text", "value": "1" }] }),
        Some(BOUNDARY),
        None,
    ));
    assert!(
        as_string(&result.wire).contains("name=\"a\\\"b\\\\c\""),
        "{}",
        as_string(&result.wire)
    );
}

fn assert_control_character_rejected(entry: Value) {
    let error = failure(build(
        json!({ "type": "formdata", "formdata": [entry] }),
        Some(BOUNDARY),
        None,
    ));
    assert!(
        error.message.contains("control character"),
        "{}",
        error.message
    );
}

#[test]
fn given_control_character_in_field_name_when_build_then_rejected() {
    assert_control_character_rejected(
        json!({ "key": "bad\r\nname", "type": "text", "value": "1" }),
    );
}

#[test]
fn given_control_character_in_filename_when_build_then_rejected() {
    assert_control_character_rejected(
        json!({ "key": "file", "type": "file", "src": "bad\nname.txt" }),
    );
}

#[test]
fn given_control_character_in_content_type_when_build_then_rejected() {
    assert_control_character_rejected(json!({
        "key": "file",
        "type": "file",
        "src": "receipt.pdf",
        "contentType": "text/plain\r\nX-Bad: yes",
    }));
}

#[test]
fn given_form_data_all_entries_disabled_when_build_then_no_body() {
    let result = ok(build(
        json!({
            "type": "formdata",
            "formdata": [{ "key": "skip", "type": "text", "value": "{{missing}}", "disabled": true }],
        }),
        None,
        None,
    ));
    assert_eq!(result.wire, WireBody::default());
}

#[test]
fn given_file_body_when_build_then_raw_bytes_and_type_from_extension() {
    let result = ok(build(
        json!({ "type": "file", "file": { "src": "receipt.pdf" } }),
        None,
        None,
    ));
    assert_eq!(
        result.wire,
        WireBody {
            content: Some(BodyBytes::Binary(FILE_BYTES.to_vec())),
            content_type: Some("application/pdf".to_owned()),
        }
    );
}

#[test]
fn given_file_body_unknown_extension_when_build_then_octet_stream() {
    let result = ok(build(
        json!({ "type": "file", "file": { "src": "data.bin" } }),
        None,
        None,
    ));
    assert_eq!(
        result.wire.content_type.as_deref(),
        Some("application/octet-stream")
    );
}

#[test]
fn given_graphql_body_when_build_then_query_and_variables_json() {
    let result = ok(build(
        json!({ "type": "graphql", "graphql": { "query": "query Q { thing }", "variables": "{\"id\":7}" } }),
        None,
        None,
    ));
    assert_eq!(
        result.wire,
        text(
            "{\"query\":\"query Q { thing }\",\"variables\":{\"id\":7}}",
            Some("application/json")
        )
    );
}

/// preman parses these to build the payload, so a comment in them is not data — decision 047.
/// The raw body two tests down is the other side of that line and keeps its comments.
#[test]
fn given_graphql_variables_with_comments_when_build_then_the_comments_are_dropped() {
    let result = ok(build(
        json!({
            "type": "graphql",
            "graphql": { "query": "query Q", "variables": "{\n  \"id\": 7,\n  // \"draft\": true,\n  \"n\": \"//x\"\n}" },
        }),
        None,
        None,
    ));
    assert_eq!(
        result.wire.content,
        Some(BodyBytes::Text(
            "{\"query\":\"query Q\",\"variables\":{\"id\":7,\"n\":\"//x\"}}".to_owned()
        ))
    );
}

#[test]
fn given_graphql_variables_that_are_all_comments_when_build_then_no_variables_are_sent() {
    let result = ok(build(
        json!({ "type": "graphql", "graphql": { "query": "query Q", "variables": "// none for now\n" } }),
        None,
        None,
    ));
    assert_eq!(
        result.wire.content,
        Some(BodyBytes::Text("{\"query\":\"query Q\"}".to_owned()))
    );
}

#[test]
fn given_graphql_variables_that_fail_for_another_reason_when_build_then_the_authors_line_is_named()
{
    // The comment above the fault must not shift the line it is reported on.
    let error = failure(build(
        json!({ "type": "graphql", "graphql": { "query": "query Q", "variables": "{\n  // one\n  \"a\": 1,\n}" } }),
        None,
        Some("Admin Query"),
    ));
    assert!(
        error.details.iter().any(|d| d == "  line 4: }"),
        "{:?}",
        error.details
    );
}

#[test]
fn given_graphql_body_with_invalid_variables_when_build_then_throws_preman_error() {
    let error = failure(build(
        json!({ "type": "graphql", "graphql": { "query": "query Q", "variables": "{" } }),
        None,
        Some("Admin Query"),
    ));
    assert!(error.message.contains("Admin Query"), "{}", error.message);
}

#[test]
fn given_unknown_body_type_when_build_then_content_sent_with_warning() {
    let result = ok(build(
        json!({ "type": "custom", "content": "bytes" }),
        None,
        None,
    ));
    assert_eq!(result.wire, text("bytes", None));
    assert!(
        result
            .warnings
            .first()
            .is_some_and(|w| w.contains("unknown body type \"custom\"")),
        "{:?}",
        result.warnings
    );
}

#[test]
fn given_raw_body_when_build_then_no_unknown_type_warning() {
    let result = ok(build(
        json!({ "type": "raw", "content": "bytes" }),
        None,
        None,
    ));
    assert_eq!(result.wire, text("bytes", None));
    assert_eq!(result.warnings, Vec::<String>::new());
}

#[test]
fn given_interpolated_file_src_when_build_then_token_resolved_before_read() {
    let result = ok(build(
        json!({ "type": "file", "file": { "src": "{{file}}" } }),
        None,
        None,
    ));
    assert_eq!(
        result.wire.content,
        Some(BodyBytes::Binary(FILE_BYTES.to_vec()))
    );
}

#[test]
fn given_form_data_parts_under_content_when_build_then_sent_as_multipart() {
    let result = ok(build(
        json!({ "type": "formdata", "content": [{ "key": "note", "type": "text", "value": "{{value}}" }] }),
        Some(BOUNDARY),
        None,
    ));
    assert_eq!(
        as_string(&result.wire),
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"note\"\r\n\r\na+b\r\n--{BOUNDARY}--\r\n"
        )
    );
    assert_eq!(result.warnings, Vec::<String>::new());
}

#[test]
fn given_form_data_under_both_content_and_formdata_when_build_then_formdata_wins_with_warning() {
    let result = ok(build(
        json!({
            "type": "formdata",
            "content": [{ "key": "old", "type": "text", "value": "1" }],
            "formdata": [{ "key": "current", "type": "text", "value": "2" }],
        }),
        Some(BOUNDARY),
        None,
    ));
    let sent = as_string(&result.wire);
    assert!(sent.contains("name=\"current\""), "{sent}");
    assert!(!sent.contains("name=\"old\""), "{sent}");
    assert_eq!(
        result.warnings,
        ["body.content ignored because body.formdata is present"]
    );
}

#[test]
fn given_a_file_part_with_a_list_of_sources_when_build_then_one_part_per_file() {
    let result = ok(build(
        json!({ "type": "formdata", "content": [{ "key": "docs", "type": "file", "src": ["receipt.pdf", "data.bin"] }] }),
        Some(BOUNDARY),
        None,
    ));
    let sent = as_string(&result.wire);
    assert!(
        sent.contains("name=\"docs\"; filename=\"receipt.pdf\""),
        "{sent}"
    );
    assert!(
        sent.contains("name=\"docs\"; filename=\"data.bin\""),
        "{sent}"
    );
    assert_eq!(sent.matches(&format!("--{BOUNDARY}\r\n")).count(), 2);
}

#[test]
fn given_a_file_part_with_an_empty_list_of_sources_when_build_then_no_file_source_error() {
    let error = failure(build(
        json!({ "type": "formdata", "content": [{ "key": "docs", "type": "file", "src": [] }] }),
        Some(BOUNDARY),
        None,
    ));
    assert_eq!(error.message, "formdata field \"docs\" has no file source");
}
