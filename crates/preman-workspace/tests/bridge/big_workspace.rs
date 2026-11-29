//! The request files of `tests/support/big-workspace.ts`, which `cases.request-header.jsonl` reads:
//! its thousand generated cases were recorded against `writeBigWorkspace(5000)` in a temp
//! directory, and name that workspace `fixtures/generated/ws5000` since. Only the request files
//! are written; the readers those cases exercise open nothing else.

use std::path::Path;

/// `REQUESTS_PER_FOLDER`, `FOLDERS_PER_COLLECTION`, `ORDER_STEP`, `HTTP_EVERY` and `PAD` there.
const REQUESTS_PER_FOLDER: usize = 10;
const FOLDERS_PER_COLLECTION: usize = 5;
const ORDER_STEP: usize = 1000;
const HTTP_EVERY: usize = 2;
const PAD: usize = 4;
const COLLECTIONS_DIR: &str = "postman/collections";
const REQUEST_SUFFIX: &str = ".request.yaml";

/// Writes the first `requests` request files of the generated workspace under `root`, the same
/// bytes at the same paths, replacing whatever an earlier run left there.
pub fn write_requests(root: &Path, requests: usize) {
    for index in 0..requests {
        let name = format!("Request {index:0PAD$}");
        let folder = index / REQUESTS_PER_FOLDER;
        let dir = root.join(COLLECTIONS_DIR).join(format!(
            "Collection {:0PAD$}/Folder {folder:0PAD$}",
            folder / FOLDERS_PER_COLLECTION
        ));
        std::fs::create_dir_all(&dir)
            .unwrap_or_else(|e| panic!("cannot create {}: {e}", dir.display()));
        let order = (index + 1) * ORDER_STEP;
        let text = if index % HTTP_EVERY == 0 {
            grpc_request(&name, order)
        } else {
            http_request(&name, order)
        };
        let file = dir.join(format!("{name}{REQUEST_SUFFIX}"));
        std::fs::write(&file, text)
            .unwrap_or_else(|e| panic!("cannot write {}: {e}", file.display()));
    }
}

fn grpc_request(name: &str, order: usize) -> String {
    format!(
        r#"$kind: grpc-request
name: {name}
url: "{{{{grpc_url}}}}"
methodPath: perf.v1.PerfService.Measure
message:
  content: |-
    {{
      "text": "{{{{greeting}}}}",
      "trans_id": "{{{{trans_id}}}}",
      "amount": "1"
    }}
metadata:
  - key: x-request-id
    value: "{{{{$guid}}}}"
settings: {{}}
schema:
  source: file
  location: ../../../../src/main/proto/perf/perf.proto
scripts:
  - type: beforeInvoke
    language: text/javascript
    code: |-
      pm.environment.set("trans_id", String(Date.now()));
      pm.request.metadata.upsert("x-scripted", "beforeInvoke");
  - type: afterResponse
    language: text/javascript
    code: |-
      pm.test("status is OK", function () {{
          pm.expect(pm.response.code).to.equal(0);
      }});
order: {order}
"#
    )
}

fn http_request(name: &str, order: usize) -> String {
    format!(
        r#"$kind: http-request
name: {name}
method: POST
url: "{{{{http_url}}}}/measure"
header:
  - key: content-type
    value: application/json
body:
  mode: raw
  raw: |-
    {{
      "text": "{{{{greeting}}}}",
      "trans_id": "{{{{trans_id}}}}"
    }}
scripts:
  - type: prerequest
    language: text/javascript
    code: |-
      pm.environment.set("trans_id", String(Date.now()));
  - type: test
    language: text/javascript
    code: |-
      pm.test("status is 200", function () {{
          pm.response.to.have.status(200);
      }});
order: {order}
"#
    )
}
