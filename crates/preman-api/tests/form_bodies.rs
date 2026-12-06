//! Url-encoded and form-data bodies as the v3 format writes them: the fields and parts live in
//! `body.content`, and preman's own `body.urlencoded` and `body.formdata` keys are a legacy
//! spelling lint asks to move.

mod support;

use preman_api::command::{CopySelectionArgs, copy_selection};
use preman_api::lint::{LintFinding, lint_workspace_in};
use preman_api::selection::EnvironmentChoice;
use preman_vars::interpolate::NoGenerators;
use preman_workspace::path;
use support::{FIXTURE_HTTP_WS, clone_of, collection_path};

const LEGACY_RULE: &str = "body-parts-legacy";

const FORM: &str = "$kind: http-request
name: Form
url: http://127.0.0.1:1/echo
method: POST
body:
  type: urlencoded
  content:
    - key: appid
      value: \"2554\"
    - key: note
      value: hello
order: 1000
";

const FORM_MAP: &str = "$kind: http-request
name: Form Map
url: http://127.0.0.1:1/echo
method: POST
body:
  type: urlencoded
  content:
    appid: \"2554\"
    note: hello
order: 1001
";

const MULTIPART: &str = "$kind: http-request
name: Multipart
url: http://127.0.0.1:1/echo
method: POST
body:
  type: formdata
  content:
    - key: clientid
      type: text
      value: \"1\"
    - key: receipt
      type: file
      src:
        - receipt.txt
        - second.txt
auth:
  type: noauth
order: 1002
";

const LEGACY_MULTIPART: &str = "$kind: http-request
name: Legacy Multipart
url: http://127.0.0.1:1/echo
method: POST
body:
  type: formdata
  formdata:
    - key: clientid
      type: text
      value: \"1\"
order: 1003
";

fn workspace() -> support::Clone {
    let ws = clone_of(FIXTURE_HTTP_WS);
    for (name, text) in [
        ("Form", FORM),
        ("Form Map", FORM_MAP),
        ("Multipart", MULTIPART),
        ("Legacy Multipart", LEGACY_MULTIPART),
    ] {
        let file = collection_path(&ws.root, &["admin", &format!("{name}.request.yaml")]);
        std::fs::write(file, text).unwrap();
    }
    std::fs::write(path::join(&[&ws.root, "receipt.txt"]), "receipt").unwrap();
    ws
}

fn findings_of(root: &str, name: &str) -> Vec<LintFinding> {
    let shared = tempfile::tempdir().unwrap();
    let report = lint_workspace_in(root, &shared.path().to_string_lossy()).unwrap();
    let suffix = format!("{name}.request.yaml");
    report
        .requests
        .into_iter()
        .find(|request| request.file.ends_with(&format!("/{suffix}")))
        .map(|request| request.findings)
        .unwrap_or_default()
}

fn rules_of(findings: &[LintFinding]) -> Vec<(&str, Option<&str>)> {
    findings
        .iter()
        .map(|finding| (finding.rule, finding.field.as_deref()))
        .collect()
}

#[test]
fn given_urlencoded_fields_under_content_when_linted_then_the_request_is_clean() {
    let ws = workspace();
    assert_eq!(rules_of(&findings_of(&ws.root, "Form")), []);
    assert_eq!(rules_of(&findings_of(&ws.root, "Form Map")), []);
}

#[test]
fn given_form_data_parts_under_content_when_linted_then_only_the_missing_file_is_reported() {
    let ws = workspace();
    let findings = findings_of(&ws.root, "Multipart");
    assert_eq!(
        rules_of(&findings),
        [("body-file-absent", Some("body.content.receipt.src"))]
    );
    assert!(
        findings[0].message.contains("second.txt"),
        "{}",
        findings[0].message
    );
}

#[test]
fn given_the_legacy_formdata_key_when_linted_then_it_is_asked_to_move_to_content() {
    let ws = workspace();
    let findings = findings_of(&ws.root, "Legacy Multipart");
    let legacy = findings
        .iter()
        .find(|finding| finding.rule == LEGACY_RULE)
        .unwrap_or_else(|| panic!("no {LEGACY_RULE} in {findings:?}"));
    assert_eq!(legacy.field.as_deref(), Some("body.formdata"));
    assert_eq!(
        legacy.message,
        "body.formdata is preman's own key; Postman reads the parts from body.content and sends no body"
    );
    assert_eq!(legacy.remedy, "rename body.formdata to body.content");
}

#[test]
fn given_form_data_parts_under_content_when_copied_then_curl_sends_every_part() {
    let ws = workspace();
    std::fs::write(path::join(&[&ws.root, "second.txt"]), "second").unwrap();
    let args = CopySelectionArgs {
        dir: ws.root.clone(),
        selector: Some("admin/Multipart".to_owned()),
        env: EnvironmentChoice::NoEnvironment,
        ..CopySelectionArgs::default()
    };
    let copy = copy_selection(&args, None, &mut NoGenerators)
        .unwrap_or_else(|error| panic!("{}: {:?}", error.message, error.details));
    let words = copy.plan.words;
    assert!(words.iter().any(|word| word == "clientid=1"), "{words:?}");
    let files: Vec<&String> = words
        .iter()
        .filter(|word| word.starts_with("receipt=@"))
        .collect();
    assert_eq!(files.len(), 2, "{words:?}");
}
