//! The catalog half of `test/perf.test.ts`: the budgets that are a function call and need no
//! window, held to the same numbers as the TypeScript (`docs/performance.md`).
//!
//! Each case takes the best of three after a discarded first, as the TypeScript does: the minimum
//! is the least noisy estimate of the work, and the first attempt pays for a cold page cache. The
//! clock cases are skipped when `PREMAN_SKIP_PERF=1`, which CI sets (repo ADR 030), and in a debug
//! build, which measures the optimiser's absence: run them with `cargo test --release --test perf`.

use std::path::Path;
use std::time::{Duration, Instant};

use preman_api::catalog::{NodeKind, build_catalog};
use preman_api::host::EngineHost;
use preman_api::protos::{ProtoCache, request_shape};
use preman_api::{TextKind, check_text};
use preman_yaml::parse::{Mode, parse};

/// The workspace that drove the plan: 43 requests across nine collections.
const REAL_WORKSPACE_REQUESTS: usize = 43;
const REAL_WORKSPACE_BUDGET: Duration = Duration::from_millis(50);
const BIG_WORKSPACE_REQUESTS: usize = 1000;
const BIG_WORKSPACE_BUDGET: Duration = Duration::from_millis(400);
const WARM_SWITCH_BUDGET: Duration = Duration::from_millis(100);
/// Opening the Protos pane again: every request stat'd, nothing compiled or parsed.
const WARM_HEALTH_BUDGET: Duration = Duration::from_millis(50);
/// Opening it first: the spec compiled and every gRPC request read once.
const COLD_HEALTH_BUDGET: Duration = Duration::from_millis(400);
const PERF_PROTO: &str = "src/main/proto/perf/perf.proto";
const PERF_PROTO_TEXT: &str = "syntax = \"proto3\";\npackage perf.v1;\nmessage MeasureRequest {\n  string text = 1;\n  string trans_id = 2;\n  int64 amount = 3;\n}\nmessage MeasureReply {\n  string text = 1;\n}\nservice PerfService {\n  rpc Measure (MeasureRequest) returns (MeasureReply);\n}\n";
const PERF_RESOURCES: &str = "workspace:\n  id: 99999999-8888-7777-6666-555555555555\nlocalResources:\n  specs:\n    - ../src/main/proto/perf/perf.proto\n";
/// A message editor's focus asking for its request's shape (record 121).
const SHAPE_BUDGET: Duration = Duration::from_millis(50);
/// Read in place: shaping a request writes nothing.
const FIXTURE_WORKSPACE: &str = "../../tests/fixtures/ws";
const ECHO_REQUEST: &str = "/postman/collections/payment/Echo.request.yaml";
/// An editor's check of what it holds, asked on every idle commit (plan 036).
const CHECK_BUDGET: Duration = Duration::from_millis(50);
const CHECK_BODY_BYTES: usize = 256 * 1024;
const CHECK_SCRIPT_BYTES: usize = 64 * 1024;
const ATTEMPTS: usize = 3;
const SKIP_ENV_VAR: &str = "PREMAN_SKIP_PERF";

/// `tests/support/big-workspace.ts`, file for file, so both suites time the same workspace.
mod big {
    use std::fs;
    use std::path::Path;

    const REQUESTS_PER_FOLDER: usize = 10;
    const FOLDERS_PER_COLLECTION: usize = 5;
    const ORDER_STEP: usize = 1000;
    const WORKSPACE_ID: &str = "99999999-8888-7777-6666-555555555555";
    const ENVIRONMENT_NAME: &str = "PERF";
    pub const HTTP_EVERY: usize = 2;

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

/// The big workspace with the proto its gRPC requests name, written and declared.
fn with_perf_proto(root: &Path) {
    let proto = root.join(PERF_PROTO);
    std::fs::create_dir_all(proto.parent().unwrap()).unwrap();
    std::fs::write(proto, PERF_PROTO_TEXT).unwrap();
    std::fs::write(root.join(".postman/resources.yaml"), PERF_RESOURCES).unwrap();
}

/// What the Protos pane's first opening costs the engine: the declared spec compiled and every
/// gRPC request read for the spec it names.
#[test]
fn given_thousand_request_workspace_when_proto_health_is_cold_then_under_four_hundred_ms() {
    if clock_skipped() {
        return;
    }
    let generated = big::workspace(BIG_WORKSPACE_REQUESTS);
    with_perf_proto(generated.dir.path());
    let root = root(generated.dir.path());
    let catalog = build_catalog(&root).unwrap();
    let health = ProtoCache::new(&root).health(Some(&catalog)).unwrap();
    assert_eq!(
        health[0].used_by.len(),
        BIG_WORKSPACE_REQUESTS / big::HTTP_EVERY
    );

    let elapsed = best(|| {
        ProtoCache::new(&root).health(Some(&catalog)).unwrap();
    });
    eprintln!("cold proto health({BIG_WORKSPACE_REQUESTS}): {elapsed:?}");
    assert!(
        elapsed <= COLD_HEALTH_BUDGET,
        "{elapsed:?} > {COLD_HEALTH_BUDGET:?}"
    );
}

/// Every later opening: a stat per spec and per request. Fails the moment an unchanged file is
/// compiled or parsed again.
#[test]
fn given_warm_proto_cache_when_proto_health_is_asked_then_under_fifty_ms() {
    if clock_skipped() {
        return;
    }
    let generated = big::workspace(BIG_WORKSPACE_REQUESTS);
    with_perf_proto(generated.dir.path());
    let root = root(generated.dir.path());
    let catalog = build_catalog(&root).unwrap();
    let mut cache = ProtoCache::new(&root);
    assert_eq!(cache.health(Some(&catalog)).unwrap()[0].methods, 1);

    let elapsed = best(|| {
        cache.health(Some(&catalog)).unwrap();
    });
    eprintln!("warm proto health({BIG_WORKSPACE_REQUESTS}): {elapsed:?}");
    assert!(
        elapsed <= WARM_HEALTH_BUDGET,
        "{elapsed:?} > {WARM_HEALTH_BUDGET:?}"
    );
}

/// A message editor asking again on focus: the request's schema resolved and its input shaped,
/// with nothing held between asks, so the budget is the whole of what a focus costs the engine.
#[test]
fn given_the_echo_request_when_its_shape_is_asked_again_then_under_fifty_ms() {
    if clock_skipped() {
        return;
    }
    let ws = Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE_WORKSPACE);
    let root = root(&ws);
    let file = root.clone() + ECHO_REQUEST;
    let text = std::fs::read_to_string(&file).unwrap();
    let request = parse(&text, Mode::Strict).unwrap();
    assert_eq!(
        request_shape(&root, &file, &request)
            .unwrap()
            .messages
            .len(),
        1
    );

    let elapsed = best(|| {
        request_shape(&root, &file, &request).unwrap();
    });
    eprintln!("request_shape(Echo): {elapsed:?}");
    assert!(elapsed <= SHAPE_BUDGET, "{elapsed:?} > {SHAPE_BUDGET:?}");
}

/// A json body near the size an editor still underlines, built from fields with tokens so the
/// template mask and the comment mask both walk every byte before the parse does.
fn big_json_body() -> String {
    let mut body = String::from("{\n");
    let mut index = 0;
    while body.len() < CHECK_BODY_BYTES {
        body.push_str(&format!(
            "  \"field_{index}\": {{ \"id\": {{{{id_{index}}}}}, \"name\": \"{{{{name}}}} {index}\", \"tags\": [1, 2, 3] }},\n"
        ));
        index += 1;
    }
    body.push_str("  \"last\": true\n}\n");
    body
}

fn big_script() -> String {
    let mut script = String::new();
    let mut index = 0;
    while script.len() < CHECK_SCRIPT_BYTES {
        script.push_str(&format!(
            "const value_{index} = pm.response.json().items[{index}];\npm.test(\"item {index}\", () => {{ pm.expect(value_{index}.id).to.eql({index}); }});\n"
        ));
        index += 1;
    }
    script
}

/// The editor asks this on every idle commit (plan 036), so it is held to a keystroke-adjacent
/// budget even at a size a hand-written body rarely reaches.
#[test]
fn given_a_256_kib_json_body_when_checked_then_under_fifty_ms() {
    if clock_skipped() {
        return;
    }
    let body = big_json_body();
    assert!(check_text(TextKind::HttpJsonBody, &body).is_empty());

    let elapsed = best(|| {
        check_text(TextKind::HttpJsonBody, &body);
    });
    eprintln!("check_text(json body, {} bytes): {elapsed:?}", body.len());
    assert!(elapsed <= CHECK_BUDGET, "{elapsed:?} > {CHECK_BUDGET:?}");
}

#[test]
fn given_a_64_kib_script_when_checked_then_under_fifty_ms() {
    if clock_skipped() {
        return;
    }
    let script = big_script();
    assert!(check_text(TextKind::Script, &script).is_empty());

    let elapsed = best(|| {
        check_text(TextKind::Script, &script);
    });
    eprintln!("check_text(script, {} bytes): {elapsed:?}", script.len());
    assert!(elapsed <= CHECK_BUDGET, "{elapsed:?} > {CHECK_BUDGET:?}");
}
