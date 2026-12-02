//! Replays `tests/recorded/<module>.jsonl`, written by `record/record.mjs` from the TypeScript:
//! the same fixture clone, the same files and links, the same call, and then the same result or
//! error and the same bytes written.
//!
//! Error text is compared whole for preman's own messages. Where a field holds a library's text
//! (protobufjs against protox), only its presence is compared (ADR-003); `library_text` names
//! those fields.

mod support;

use std::collections::BTreeMap;
use std::path::Path;

use preman_api::PremanError;
use serde_json::{Value, json};
use support::{FIXTURE_HTTP_WS, FIXTURE_WS};

struct Dirs {
    _tmp: tempfile::TempDir,
    tmp: String,
    root: String,
    shared: String,
    out: String,
}

impl Dirs {
    fn place(&self, text: &str) -> String {
        text.replace("$ROOT", &self.root)
            .replace("$SHARED", &self.shared)
            .replace("$OUT", &self.out)
    }

    fn unplace(&self, text: &str) -> String {
        text.replace(&self.root, "$ROOT")
            .replace(&self.shared, "$SHARED")
            .replace(&self.out, "$OUT")
            .replace(&self.tmp, "$TMP")
            .replace(&process_dir(), "$CWD")
            .replace(&cwd(), "$CWD")
    }

    fn place_value(&self, value: &Value) -> Value {
        match value {
            Value::String(s) => Value::String(self.place(s)),
            Value::Array(items) => {
                Value::Array(items.iter().map(|v| self.place_value(v)).collect())
            }
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(k, v)| (self.place(k), self.place_value(v)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }
}

/// Where a relative path resolves: the crate here, the repository root for the recorder.
fn process_dir() -> String {
    std::env::current_dir()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

/// The repository root, where the recorder ran: `$CWD` in a recording.
fn cwd() -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn set_up(scenario: &Value) -> Dirs {
    let dir = tempfile::tempdir().unwrap();
    let tmp = std::fs::canonicalize(dir.path())
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let dirs = Dirs {
        root: format!("{tmp}/ws"),
        shared: format!("{tmp}/shared"),
        out: format!("{tmp}/out"),
        tmp,
        _tmp: dir,
    };
    match scenario.get("fixture") {
        Some(Value::Null) => std::fs::create_dir(&dirs.root).unwrap(),
        Some(Value::String(name)) if name == "http-ws" => {
            copy_tree(Path::new(FIXTURE_HTTP_WS), Path::new(&dirs.root));
        }
        _ => copy_tree(Path::new(FIXTURE_WS), Path::new(&dirs.root)),
    }
    if let Some(Value::Object(files)) = scenario.get("files") {
        for (place, content) in files {
            let file = if place.starts_with('$') {
                dirs.place(place)
            } else {
                format!("{}/{place}", dirs.root)
            };
            match content {
                Value::Null => {
                    let _ = std::fs::remove_dir_all(&file);
                    let _ = std::fs::remove_file(&file);
                }
                Value::String(text) => {
                    std::fs::create_dir_all(Path::new(&file).parent().unwrap()).unwrap();
                    std::fs::write(&file, dirs.place(text)).unwrap();
                }
                other => panic!("file content {other}"),
            }
        }
    }
    if let Some(Value::Object(links)) = scenario.get("links") {
        for (name, target) in links {
            std::fs::create_dir_all(&dirs.shared).unwrap();
            std::os::unix::fs::symlink(
                dirs.place(target.as_str().unwrap()),
                format!("{}/{name}", dirs.shared),
            )
            .unwrap();
        }
    }
    dirs
}

/// Every file and link under the three roots, as the recorder snapshots them.
fn snapshot(dirs: &Dirs) -> BTreeMap<String, String> {
    fn walk(dir: &Path, files: &mut BTreeMap<String, String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let kind = entry.file_type().unwrap();
            let key = path.to_string_lossy().into_owned();
            if kind.is_symlink() {
                let target = std::fs::read_link(&path).unwrap();
                files.insert(key, format!("-> {}", target.to_string_lossy()));
            } else if kind.is_dir() {
                walk(&path, files);
            } else {
                let bytes = std::fs::read(&path).unwrap();
                files.insert(key, String::from_utf8_lossy(&bytes).into_owned());
            }
        }
    }
    let mut files = BTreeMap::new();
    for root in [&dirs.root, &dirs.shared, &dirs.out] {
        walk(Path::new(root), &mut files);
    }
    files
}

fn changed(
    before: &BTreeMap<String, String>,
    after: &BTreeMap<String, String>,
    dirs: &Dirs,
) -> Value {
    let mut written = BTreeMap::new();
    for (path, content) in after {
        if before.get(path) != Some(content) {
            written.insert(dirs.unplace(path), json!(dirs.unplace(content)));
        }
    }
    for path in before.keys() {
        if !after.contains_key(path) {
            written.insert(dirs.unplace(path), Value::Null);
        }
    }
    Value::Object(written.into_iter().collect())
}

fn error_json(error: &PremanError, dirs: &Dirs) -> Value {
    json!({
        "message": dirs.unplace(&error.message),
        "details": error.details.iter().map(|d| dirs.unplace(d)).collect::<Vec<_>>(),
        "exitCode": error.exit_code.code(),
    })
}

/// A library's own words after preman's `failed to parse <path>: ` or `cannot load <spec>: `
/// (ADR-003).
const LIBRARY_PREFIXES: [&str; 3] = [
    "failed to parse ",
    "cannot load ",
    "request body is not valid JSON: ",
];
const LOAD_WARNING: &str = " does not load: ";

/// Fields holding a library's own text: compared by presence only (ADR-003).
fn mask_library_text(value: &mut Value) {
    match value {
        Value::String(text) if LIBRARY_PREFIXES.iter().any(|p| text.starts_with(p)) => {
            if let Some((preman, _)) = text.split_once(": ") {
                *text = format!("{preman}: <library text>");
            }
        }
        // An import's warning about a `-proto` that does not load: protox's words, not protobufjs's.
        Value::String(text) if text.contains(LOAD_WARNING) => {
            if let Some((preman, _)) = text.split_once(LOAD_WARNING) {
                *text = format!("{preman}{LOAD_WARNING}<library text>");
            }
        }
        Value::Object(map) => {
            for (key, inner) in map.iter_mut() {
                let library = key == "loadError"
                    && inner
                        .as_str()
                        .is_some_and(|text| !text.ends_with(" does not exist"));
                if library {
                    *inner = json!("<library text>");
                } else {
                    mask_library_text(inner);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(mask_library_text),
        _ => {}
    }
}

/// Scenarios whose YAML writes are compared as parsed values, not bytes: the `yaml` package
/// re-prints a document with a flow collection on the edited path, the splice keeps it block
/// (ADR-013).
const PARSED_ONLY: [&str; 1] = ["apply into a flow specs list"];

fn parse_yaml_files(written: &mut Value) {
    let Value::Object(files) = written else {
        return;
    };
    for (path, content) in files.iter_mut() {
        if let (true, Some(text)) = (path.ends_with(".yaml"), content.as_str()) {
            let parsed = preman_yaml::parse::parse(text, preman_yaml::parse::Mode::Strict).unwrap();
            *content = parsed.to_json(&|n| json!(n));
        }
    }
}

type Call = fn(&str, &[Value]) -> Result<Value, PremanError>;

fn to_json<T: serde::Serialize>(value: Result<T, PremanError>) -> Result<Value, PremanError> {
    value.map(|v| serde_json::to_value(v).unwrap())
}

fn s(args: &[Value], i: usize) -> &str {
    args[i].as_str().unwrap()
}

fn opt(args: &[Value], i: usize) -> Option<&str> {
    args.get(i).and_then(Value::as_str)
}

fn strings(args: &[Value], i: usize) -> Vec<String> {
    args[i]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect()
}

fn plan_options(args: &[Value], i: usize) -> preman_api::specs::PlanOptions {
    args.get(i)
        .filter(|v| !v.is_null())
        .map(|v| serde_json::from_value(v.clone()).unwrap())
        .unwrap_or_default()
}

fn call_specs(name: &str, args: &[Value]) -> Result<Value, PremanError> {
    use preman_api::specs::*;
    match name {
        "collectProtoFiles" => Ok(json!(collect_proto_files(s(args, 0)))),
        "isProtoFile" => Ok(json!(is_proto_file(s(args, 0)))),
        other => panic!("no function {other}"),
    }
}

fn call_plain(name: &str, args: &[Value]) -> Result<Value, PremanError> {
    use preman_api::{environments, inspect};
    match name {
        "describeWorkspace" => to_json(inspect::describe_workspace(s(args, 0))),
        "readEnvironment" => to_json(environments::read_environment(s(args, 0), opt(args, 1))),
        "writeEnvironmentValue" => to_json(environments::write_environment_value(
            s(args, 0),
            opt(args, 1),
            s(args, 2),
            s(args, 3),
        )),
        other => panic!("no function {other}"),
    }
}

fn call_protos(name: &str, args: &[Value]) -> Result<Value, PremanError> {
    use preman_api::protos::ProtoCache;
    let mut cache = ProtoCache::new(s(args, 0));
    match name {
        "protoIndex" => to_json(cache.index()),
        "protoSkeleton" => cache
            .skeleton(s(args, 1), &strings(args, 2))
            .map(Value::String),
        "protoIndexTwice" => {
            let before = cache.index()?;
            let later =
                std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_893_456_000);
            for (file, content) in args[1].as_object().unwrap() {
                std::fs::write(file, content.as_str().unwrap()).unwrap();
                std::fs::File::options()
                    .write(true)
                    .open(file)
                    .and_then(|f| f.set_modified(later))
                    .unwrap();
            }
            Ok(json!({ "before": to_json(Ok(before))?, "after": to_json(cache.index())? }))
        }
        other => panic!("no function {other}"),
    }
}

fn import_args(args: &[Value]) -> preman_api::import::PlanImportArgs {
    preman_api::import::PlanImportArgs {
        root: s(args, 0).to_owned(),
        text: s(args, 1).to_owned(),
        format: args
            .get(2)
            .filter(|v| !v.is_null())
            .map(|v| serde_json::from_value(v.clone()).unwrap()),
        parent_dir: opt(args, 3).map(str::to_owned),
    }
}

fn call_import(name: &str, args: &[Value]) -> Result<Value, PremanError> {
    use preman_api::import::*;
    let shared = shared();
    let plan = plan_import_in(&import_args(args), &shared);
    match name {
        "planImport" => to_json(plan),
        "planAndApplyImport" => {
            let plan = plan?;
            let file = apply_import_plan(s(args, 0), s(args, 3), &plan, opt(args, 4))?;
            Ok(json!({ "plan": to_json(Ok(plan))?, "file": file }))
        }
        other => panic!("no function {other}"),
    }
}

/// The recorder's table proxy: `"service path"` to a payload or a refusal, every call logged.
struct TableProxy {
    routes: serde_json::Map<String, Value>,
    calls: std::sync::Mutex<Vec<String>>,
}

impl preman_postman::proxy::ProxyClient for TableProxy {
    fn call(
        &self,
        call: preman_postman::proxy::ProxyCall,
    ) -> futures::future::BoxFuture<'_, Result<preman_api::Value, PremanError>> {
        let key = format!("{} {}", call.service, call.path);
        let logged = match &call.entity_type {
            Some(entity) => format!("{key} {entity}"),
            None => key.clone(),
        };
        self.calls.lock().unwrap().push(logged);
        let answer = match self.routes.get(&key) {
            None => Err(PremanError::new(format!("no route for {key}"))
                .with_exit_code(preman_errors::Exit::Transport)),
            Some(route) => match route.get("error") {
                Some(error) => {
                    let exit = match error["exitCode"].as_u64() {
                        Some(2) => preman_errors::Exit::Transport,
                        _ => preman_errors::Exit::Cli,
                    };
                    Err(PremanError::new(error["message"].as_str().unwrap())
                        .with_exit_code(exit)
                        .with_details(strings(std::slice::from_ref(&error["details"]), 0)))
                }
                None => Ok(preman_api::Value::from_json(&route["payload"])),
            },
        };
        Box::pin(std::future::ready(answer))
    }
}

const LIVENESS_INTERVAL: u64 = 25;

/// A migration's progress less what the scheduler decides. Eight walks run at once, and how
/// their reads interleave is the event loop's in TypeScript and tokio's here, so the read count
/// a report carries, and where an every-25th liveness report falls, are not the port's to match.
/// What stays: every phase report in order, and how many liveness reports there were.
fn scheduler_free(value: &mut Value) {
    let Some(Value::Array(progress)) = value.pointer_mut("/result/progress") else {
        return;
    };
    let state = |p: &Value| (p["phase"].clone(), p["done"].clone(), p["total"].clone());
    let mut kept = Vec::new();
    let mut liveness = 0;
    let mut last = None;
    for report in progress.iter() {
        let calls = report["calls"].as_u64().unwrap();
        if calls > 0 && calls % LIVENESS_INTERVAL == 0 && last == Some(state(report)) {
            liveness += 1;
            continue;
        }
        last = Some(state(report));
        kept.push(
            json!({ "phase": report["phase"], "done": report["done"], "total": report["total"] }),
        );
    }
    *progress = kept;
    value["result"]["liveness"] = json!(liveness);
}

fn call_migrate(name: &str, args: &[Value]) -> Result<Value, PremanError> {
    use preman_api::migrate::*;
    assert_eq!(name, "migrateThroughProxy");
    let proxy = TableProxy {
        routes: args[1].as_object().unwrap().clone(),
        calls: std::sync::Mutex::new(Vec::new()),
    };
    let reports = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = std::sync::Arc::clone(&reports);
    let args = MigrateArgs {
        target: s(args, 0).to_owned(),
        workspace: s(args, 2).to_owned(),
        dry_run: args[3].as_bool().unwrap(),
        on_progress: Some(Box::new(move |p| {
            sink.lock().unwrap().push(json!({
                "phase": p.phase.as_str(),
                "done": p.done,
                "total": p.total,
                "calls": p.calls,
            }));
        })),
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let outcome = runtime.block_on(migrate_through_proxy(&proxy, args))?;
    let mut calls = proxy.calls.into_inner().unwrap();
    // `Array.prototype.sort`: UTF-16 order, which is byte order for these ASCII keys.
    calls.sort();
    let progress = reports.lock().unwrap().clone();
    Ok(json!({ "outcome": to_json(Ok(outcome))?, "progress": progress, "calls": calls }))
}

fn text_of(options: &Value, key: &str) -> Option<String> {
    options.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn copy_args(args: &[Value]) -> preman_api::command::CopySelectionArgs {
    use preman_api::selection::EnvironmentChoice;
    let dir = s(args, 0).to_owned();
    let options = args.get(1).cloned().unwrap_or(Value::Null);
    let certs = options.get("tlsCerts").cloned().unwrap_or(Value::Null);
    preman_api::command::CopySelectionArgs {
        selector: text_of(&options, "selector"),
        env: match options.get("env") {
            None => EnvironmentChoice::Unchosen,
            Some(Value::Null) => EnvironmentChoice::NoEnvironment,
            Some(name) => EnvironmentChoice::Named(name.as_str().unwrap().to_owned()),
        },
        url: text_of(&options, "url"),
        tls: options.get("tls").and_then(Value::as_bool),
        tls_certs: preman_tls::certs::TlsCertInput {
            extra_ca_certs: text_of(&certs, "extraCaCerts"),
            client_cert: text_of(&certs, "clientCert"),
            client_key: text_of(&certs, "clientKey"),
            client_passphrase: text_of(&certs, "clientPassphrase"),
            insecure: certs.get("insecure").and_then(Value::as_bool),
        },
        cert_base_dir: text_of(&options, "certBaseDir").unwrap_or_else(|| dir.clone()),
        vars: options
            .get("vars")
            .and_then(Value::as_object)
            .map(|vars| {
                vars.iter()
                    .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_owned()))
                    .collect()
            })
            .unwrap_or_default(),
        working_dir: text_of(&options, "workingDir"),
        insecure_file_read: options
            .get("insecureFileRead")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        draft: options.get("draft").map(preman_yaml::Value::from_json),
        dir,
    }
}

fn call_command(name: &str, args: &[Value]) -> Result<Value, PremanError> {
    use preman_vars::interpolate::NoGenerators;
    match name {
        "copySelection" => to_json(preman_api::command::copy_selection(
            &copy_args(args),
            None,
            &mut NoGenerators,
        )),
        other => panic!("no function {other}"),
    }
}

// The shared root a scenario's call reads: a thread-local stand-in for the environment, since
// the `_in` twins take it as an argument.
thread_local! {
    static SHARED: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

fn replay(module: &str, call: Call) {
    let file = format!(
        "{}/tests/recorded/{module}.jsonl",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(&file).unwrap();
    let known = known_diffs(module);
    let mut known_used = 0;
    let mut failures = Vec::new();
    let mut count = 0;
    for line in text.lines().filter(|l| !l.is_empty()) {
        let scenario: Value = serde_json::from_str(line).unwrap();
        let name = scenario["name"].as_str().unwrap().to_string();
        let dirs = set_up(&scenario);
        SHARED.with(|s| *s.borrow_mut() = dirs.shared.clone());
        let function = scenario["call"]["fn"].as_str().unwrap();
        let args: Vec<Value> = scenario["call"]["args"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|v| dirs.place_value(v))
            .collect();
        let before = snapshot(&dirs);
        let outcome = call(function, &args);
        let written = changed(&before, &snapshot(&dirs), &dirs);

        let mut actual = match &outcome {
            Ok(result) => {
                json!({ "result": serde_json::from_str::<Value>(&dirs.unplace(&result.to_string())).unwrap() })
            }
            Err(error) => json!({ "error": error_json(error, &dirs) }),
        };
        let mut expected = match scenario.get("error") {
            Some(error) => json!({ "error": error }),
            None => json!({ "result": scenario["result"] }),
        };
        // A known difference may also name what the call writes now; without one, it writes
        // what the recording wrote.
        let mut expected_written = scenario["written"].clone();
        let accepted = known
            .get(&known_key(&name, Some(fixture_of(&scenario))))
            .or_else(|| known.get(&known_key(&name, None)));
        if let Some(accepted) = accepted {
            let mut outcome = accepted.clone();
            if let Some(written) = outcome
                .as_object_mut()
                .and_then(|map| map.remove("written"))
            {
                expected_written = written;
            }
            assert!(
                expected != outcome || expected_written != scenario["written"],
                "{name}: a known difference that no longer differs from the recording"
            );
            expected = outcome;
            known_used += 1;
        }
        mask_library_text(&mut actual);
        mask_library_text(&mut expected);
        scheduler_free(&mut actual);
        scheduler_free(&mut expected);
        actual["written"] = written;
        expected["written"] = expected_written;
        if PARSED_ONLY.contains(&name.as_str()) {
            parse_yaml_files(&mut actual["written"]);
            parse_yaml_files(&mut expected["written"]);
        }
        count += 1;
        if actual != expected {
            failures.push(format!(
                "{name}\n  expected: {expected}\n  actual:   {actual}"
            ));
        }
    }
    assert!(count > 0, "{file} holds no scenarios");
    assert!(
        failures.is_empty(),
        "{module}: {} of {count} differ\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert_eq!(
        known_used,
        known.len(),
        "{module}: a known difference names no recorded scenario"
    );
}

/// `tests/recorded/<module>.known-diffs.jsonl`: scenarios preman now answers differently on
/// purpose, by name, with the outcome that replaces the recorded one (`{"error": ...}` or
/// `{"result": ...}`). Each passes only with that outcome; a missing file is none.
///
/// Two recordings may share a name across fixtures; a row that adds `"fixture"` names only the
/// one recorded on that fixture.
fn known_diffs(module: &str) -> std::collections::HashMap<String, Value> {
    let file = format!(
        "{}/tests/recorded/{module}.known-diffs.jsonl",
        env!("CARGO_MANIFEST_DIR")
    );
    let Ok(text) = std::fs::read_to_string(&file) else {
        return std::collections::HashMap::new();
    };
    text.lines()
        .filter(|l| !l.is_empty())
        .map(|line| {
            let row: Value = serde_json::from_str(line).unwrap();
            let name = known_key(row["name"].as_str().unwrap(), row["fixture"].as_str());
            let mut outcome = row.clone();
            if let Value::Object(map) = &mut outcome {
                map.retain(|key, _| key == "error" || key == "result" || key == "written");
            }
            (name, outcome)
        })
        .collect()
}

const DEFAULT_FIXTURE: &str = "ws";
const NO_FIXTURE: &str = "none";

/// The fixture a scenario was recorded on, as `set_up` reads it.
fn fixture_of(scenario: &Value) -> &str {
    match scenario.get("fixture") {
        Some(Value::Null) => NO_FIXTURE,
        Some(Value::String(name)) => name,
        _ => DEFAULT_FIXTURE,
    }
}

fn known_key(name: &str, fixture: Option<&str>) -> String {
    match fixture {
        Some(fixture) => format!("{name}\u{0}{fixture}"),
        None => name.to_owned(),
    }
}

fn shared() -> String {
    SHARED.with(|s| s.borrow().clone())
}

fn call_with_shared(name: &str, args: &[Value]) -> Result<Value, PremanError> {
    use preman_api::specs::*;
    let shared = shared();
    let shared = shared.as_str();
    match name {
        "describeSpecs" => to_json(describe_specs_in(s(args, 0), shared)),
        "linkCheckout" => to_json(link_checkout_in(
            s(args, 0),
            s(args, 1),
            args[2].as_bool().unwrap(),
            shared,
        )),
        "planSpecs" => to_json(plan_specs_in(
            s(args, 0),
            &strings(args, 1),
            &plan_options(args, 2),
            shared,
        )),
        "planSpecConversion" => to_json(plan_spec_conversion_in(
            s(args, 0),
            &plan_options(args, 1),
            shared,
        )),
        "removeSpec" => to_json(remove_spec_in(s(args, 0), s(args, 1), shared)),
        "planAndApplySpecs" => plan_specs_in(
            s(args, 0),
            &strings(args, 1),
            &plan_options(args, 2),
            shared,
        )
        .and_then(|plan| to_json(apply_spec_plan(s(args, 0), &plan))),
        "convertAndApplySpecs" => {
            plan_spec_conversion_in(s(args, 0), &plan_options(args, 1), shared)
                .and_then(|plan| to_json(apply_spec_plan(s(args, 0), &plan)))
        }
        "lintWorkspace" => to_json(preman_api::lint::lint_workspace_in(s(args, 0), shared)),
        _ => call_specs(name, args),
    }
}

#[test]
fn lint_matches_the_typescript() {
    replay("lint", call_with_shared);
}

#[test]
fn specs_match_the_typescript() {
    replay("specs", call_with_shared);
}

#[test]
fn inspect_matches_the_typescript() {
    replay("inspect", call_plain);
}

#[test]
fn environments_match_the_typescript() {
    replay("environments", call_plain);
}

#[test]
fn protos_match_the_typescript() {
    replay("protos", call_protos);
}

#[test]
fn import_matches_the_typescript() {
    replay("import", call_import);
}

#[test]
fn given_grpcurl_without_proto_when_planned_then_the_warning_quotes_the_error_sending_raises() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_string_lossy().into_owned();
    let plan = preman_api::import::plan_import(&preman_api::import::PlanImportArgs {
        root: root.clone(),
        text: "grpcurl -plaintext localhost:50051 pkg.S/M".to_owned(),
        format: None,
        parent_dir: None,
    })
    .unwrap();
    let method_path = plan.request["methodPath"].as_str().unwrap();

    let error = preman_grpc::schema::resolve_method(&preman_grpc::schema::ResolveMethodOptions {
        request_file_path: &format!("{root}/M.request.yaml"),
        schema_location: None,
        method_descriptor: None,
        method_path,
        include_dirs_for: &|_| Vec::new(),
        prefer_descriptor: false,
    })
    .err()
    .unwrap();

    let predicted = format!("sending this will fail with \"{}\"", error.message);
    assert!(
        plan.warnings.iter().any(|w| w.ends_with(&predicted)),
        "{:?} does not predict {:?}",
        plan.warnings,
        error.message
    );
}

#[test]
fn command_matches_the_typescript() {
    replay("command", call_command);
}

#[test]
fn migrate_matches_the_typescript() {
    replay("migrate", call_migrate);
}
