//! `preman lint`'s exit code once it reads bodies and scripts (record 123): a script the runner
//! cannot parse is an error, a json body the server may refuse is a warning, which leaves the exit
//! code alone unless `--strict` is given. The built binary against a copy of `tests/fixtures/http-ws`, one file added.

use std::path::Path;
use std::process::{Command, Output};

const BROKEN_SCRIPT: &str = "$kind: http-request
name: Broken Script
url: http://127.0.0.1:1/echo
method: GET
scripts:
  - type: afterResponse
    language: text/javascript
    code: |-
      pm.test(\"ok\", () => {
        pm.response.to.have.status(200));
      });
order: 2000
";

const COMMENTED_BODY: &str = "$kind: http-request
name: Commented Body
url: http://127.0.0.1:1/echo
method: POST
body:
  type: json
  content: |-
    {
      // sent as written
      \"a\": 1
    }
order: 2001
";

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("a target dir");
    for entry in std::fs::read_dir(from).expect("the fixture") {
        let entry = entry.expect("an entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("a file type").is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).expect("a copy");
        }
    }
}

/// `preman lint` over the http fixture with `request` added as `name`.
fn lint_with(name: &str, request: &str, extra: &[&str]) -> Output {
    let dir = tempfile::tempdir().expect("a temp dir");
    let root = dir.path().join("ws");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/http-ws");
    copy(&fixture, &root);
    let file = root
        .join("postman/collections/admin")
        .join(format!("{name}.request.yaml"));
    std::fs::write(file, request).expect("the request");
    let profile = dir.path().join("profile");
    Command::new(env!("CARGO_BIN_EXE_preman"))
        .arg("lint")
        .args(extra)
        .current_dir(&root)
        .env("PREMAN_PROFILE_DIR", &profile)
        .env("NO_COLOR", "1")
        .env_remove("FORCE_COLOR")
        .output()
        .expect("run preman")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn given_a_script_that_does_not_parse_when_linted_then_exit_1() {
    let output = lint_with("Broken Script", BROKEN_SCRIPT, &[]);
    assert_eq!(output.status.code(), Some(1), "{}", stdout(&output));
    assert!(
        stdout(&output).contains(
            "error scripts.afterResponse  scripts.afterResponse does not parse at line 2, column "
        ),
        "{}",
        stdout(&output)
    );
}

#[test]
fn given_only_json_body_warnings_when_not_strict_then_exit_0() {
    let output = lint_with("Commented Body", COMMENTED_BODY, &[]);
    assert_eq!(output.status.code(), Some(0), "{}", stdout(&output));
    assert!(
        stdout(&output)
            .contains("warn  body.content  body.content has a comment at line 2, column 3"),
        "{}",
        stdout(&output)
    );
}
