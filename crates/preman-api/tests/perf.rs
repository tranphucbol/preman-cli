//! The catalog half of `test/perf.test.ts`: the budgets that are a function call and need no
//! window, held to the same numbers as the TypeScript (`docs/performance.md`).
//!
//! Each case takes the best of three after a discarded first, as the TypeScript does: the minimum
//! is the least noisy estimate of the work, and the first attempt pays for a cold page cache. The
//! clock cases are skipped when `PREMAN_SKIP_PERF=1`, which CI sets (repo ADR 030), and in a debug
//! build, which measures the optimiser's absence: run them with `cargo test --release --test perf`.

use std::path::Path;
use std::time::{Duration, Instant};

use core_api_rs::catalog::{NodeKind, build_catalog};
use core_api_rs::host::EngineHost;

/// The workspace that drove the plan: 43 requests across nine collections.
const REAL_WORKSPACE_REQUESTS: usize = 43;
const REAL_WORKSPACE_BUDGET: Duration = Duration::from_millis(50);
const BIG_WORKSPACE_REQUESTS: usize = 1000;
const BIG_WORKSPACE_BUDGET: Duration = Duration::from_millis(400);
const WARM_SWITCH_BUDGET: Duration = Duration::from_millis(100);
const ATTEMPTS: usize = 3;
const SKIP_ENV_VAR: &str = "PREMAN_SKIP_PERF";

/// `test/support/big-workspace.ts`, file for file, so both suites time the same workspace.
mod big {
    use std::fs;
    use std::path::Path;

    const REQUESTS_PER_FOLDER: usize = 10;
    const FOLDERS_PER_COLLECTION: usize = 5;
    const ORDER_STEP: usize = 1000;
    const WORKSPACE_ID: &str = "99999999-8888-7777-6666-555555555555";
    const ENVIRONMENT_NAME: &str = "PERF";
    const HTTP_EVERY: usize = 2;

    pub struct Generated {
        pub dir: tempfile::TempDir,
        pub nodes: usize,
    }

    fn group_definition(name: &str, order: usize) -> String {
        format!("$kind: collection\nname: {name}\norder: {order}\n")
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

    const ENVIRONMENT: &str = "name: PERF
values:
  - key: grpc_url
    value: 127.0.0.1:19099
  - key: http_url
    value: http://127.0.0.1:19099
  - key: greeting
    value: hello
  - key: trans_id
    value: ''
";

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn pad(index: usize) -> String {
        format!("{index:04}")
    }

    pub fn workspace(requests: usize) -> Generated {
        let dir = tempfile::Builder::new()
            .prefix("preman-perf-")
            .tempdir()
            .unwrap();
        let root = dir.path();
        let folders = requests.div_ceil(REQUESTS_PER_FOLDER);
        let collections = folders.div_ceil(FOLDERS_PER_COLLECTION);
        let collections_dir = root.join("postman/collections");
        write(
            &root.join(".postman/resources.yaml"),
            &format!("workspace:\n  id: {WORKSPACE_ID}\nlocalResources:\n  specs: []\n"),
        );
        write(
            &root.join(format!(
                "postman/environments/{ENVIRONMENT_NAME}.environment.yaml"
            )),
            ENVIRONMENT,
        );
        let collection = |index: usize| format!("Collection {}", pad(index));
        for index in 0..collections {
            let name = collection(index);
            write(
                &collections_dir
                    .join(&name)
                    .join(".resources/definition.yaml"),
                &group_definition(&name, (index + 1) * ORDER_STEP),
            );
        }
        for index in 0..folders {
            let name = format!("Folder {}", pad(index));
            let parent = collection(index / FOLDERS_PER_COLLECTION);
            write(
                &collections_dir
                    .join(parent)
                    .join(&name)
                    .join(".resources/definition.yaml"),
                &group_definition(&name, (index + 1) * ORDER_STEP),
            );
        }
        for index in 0..requests {
            let name = format!("Request {}", pad(index));
            let folder = index / REQUESTS_PER_FOLDER;
            let file = collections_dir
                .join(collection(folder / FOLDERS_PER_COLLECTION))
                .join(format!("Folder {}", pad(folder)))
                .join(format!("{name}.request.yaml"));
            let order = (index + 1) * ORDER_STEP;
            let text = if index % HTTP_EVERY == 0 {
                grpc_request(&name, order)
            } else {
                http_request(&name, order)
            };
            write(&file, &text);
        }
        Generated {
            dir,
            nodes: requests + folders + collections,
        }
    }
}

fn clock_skipped() -> bool {
    if std::env::var(SKIP_ENV_VAR).as_deref() == Ok("1") {
        eprintln!("skipped: {SKIP_ENV_VAR}=1");
        return true;
    }
    if cfg!(debug_assertions) {
        eprintln!("skipped: a debug build; run `cargo test --release --test perf`");
        return true;
    }
    false
}

fn best(mut run: impl FnMut()) -> Duration {
    run();
    (0..ATTEMPTS)
        .map(|_| {
            let started = Instant::now();
            run();
            started.elapsed()
        })
        .min()
        .unwrap()
}

fn root(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[test]
fn given_real_sized_workspace_when_build_catalog_then_under_fifty_ms() {
    if clock_skipped() {
        return;
    }
    let generated = big::workspace(REAL_WORKSPACE_REQUESTS);
    let root = root(generated.dir.path());
    let catalog = build_catalog(&root).unwrap();
    let requests = catalog
        .nodes
        .iter()
        .filter(|node| node.kind == NodeKind::Request)
        .count();
    assert_eq!(requests, REAL_WORKSPACE_REQUESTS);

    let elapsed = best(|| {
        build_catalog(&root).unwrap();
    });
    eprintln!("build_catalog({REAL_WORKSPACE_REQUESTS}): {elapsed:?}");
    assert!(
        elapsed <= REAL_WORKSPACE_BUDGET,
        "{elapsed:?} > {REAL_WORKSPACE_BUDGET:?}"
    );
}

#[test]
fn given_thousand_request_workspace_when_build_catalog_then_under_four_hundred_ms() {
    if clock_skipped() {
        return;
    }
    let generated = big::workspace(BIG_WORKSPACE_REQUESTS);
    let root = root(generated.dir.path());
    assert_eq!(build_catalog(&root).unwrap().nodes.len(), generated.nodes);

    let elapsed = best(|| {
        build_catalog(&root).unwrap();
    });
    eprintln!("build_catalog({BIG_WORKSPACE_REQUESTS}): {elapsed:?}");
    assert!(
        elapsed <= BIG_WORKSPACE_BUDGET,
        "{elapsed:?} > {BIG_WORKSPACE_BUDGET:?}"
    );
}

/// What switching back to an open workspace costs the engine: the catalog it holds, serialized
/// as the desktop's `catalog` command answers it. Fails the moment `ensure_catalog` re-reads disk.
#[test]
fn given_warm_host_when_switching_workspace_then_under_one_hundred_ms() {
    if clock_skipped() {
        return;
    }
    let generated = big::workspace(BIG_WORKSPACE_REQUESTS);
    let host = EngineHost::new(&root(generated.dir.path()), |_| {});
    assert_eq!(host.catalog().unwrap().nodes.len(), generated.nodes);

    let elapsed = best(|| {
        serde_json::to_vec(&host.catalog().unwrap()).unwrap();
    });
    eprintln!("warm catalog({BIG_WORKSPACE_REQUESTS}): {elapsed:?}");
    assert!(
        elapsed <= WARM_SWITCH_BUDGET,
        "{elapsed:?} > {WARM_SWITCH_BUDGET:?}"
    );
}
