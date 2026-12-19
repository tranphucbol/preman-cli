//! runSelection end to end against what the TypeScript recorded on the same inputs
//! (`record/run-selection.ts` -> `fixtures/run-selection.jsonl`): every scenario in
//! `fixtures/scenarios.json` runs here against Rust servers that answer as the recorder's did,
//! and the events, the result digest, the thrown error and the written environment files must
//! match after the shared normalisation.
#![allow(non_snake_case)]

mod support;

use std::path::Path;
use std::sync::{Arc, Mutex};

use preman_runner::{
    AbortSignal, BodyStore, EnvironmentChoice, RunPorts, RunSelectionArgs, run_selection,
};
use serde_json::{Map, Value, json};
use support::{Clone, Collect, Failure, digest, first_difference, normalise, servers, text};

const TIMEOUT_MS: u64 = 5_000;
const RECORDED: &str = include_str!("../fixtures/run-selection.jsonl");
const SCENARIOS: &str = include_str!("../fixtures/scenarios.json");

struct Servers {
    context: Map<String, Value>,
    _runtime: tokio::runtime::Runtime,
}

fn start_servers() -> Result<Servers, Failure> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let ws = support::fixture_ws();
    let (http, stream, grpc) = runtime.block_on(async {
        Ok::<_, Failure>((
            servers::start_http().await?,
            servers::start_stream().await?,
            servers::start_grpc(&ws).await?,
        ))
    })?;
    let mut context = Map::new();
    context.insert("http".into(), json!(http));
    context.insert("stream".into(), json!(stream));
    context.insert("grpc".into(), json!(grpc));
    context.insert(
        "data".into(),
        json!(text(&support::fixtures().join("data"))),
    );
    Ok(Servers {
        context,
        _runtime: runtime,
    })
}

fn fill(value: &Value, context: &Map<String, Value>) -> Value {
    match value {
        Value::String(text) => {
            let mut out = text.clone();
            for (key, with) in context {
                if let Some(with) = with.as_str() {
                    out = out.replace(&format!("{{{{{key}}}}}"), with);
                }
            }
            json!(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(|v| fill(v, context)).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), fill(v, context)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn selection_args(dir: &str, args: &Value) -> RunSelectionArgs {
    let env = match args.get("env") {
        None => EnvironmentChoice::Unchosen,
        Some(Value::Null) => EnvironmentChoice::NoEnvironment,
        Some(name) => EnvironmentChoice::Named(name.as_str().unwrap_or_default().to_owned()),
    };
    let text = |key: &str| args[key].as_str().map(str::to_owned);
    RunSelectionArgs {
        dir: dir.to_owned(),
        selector: text("selector"),
        env,
        url: text("url"),
        cert_base_dir: dir.to_owned(),
        timeout_ms: args["timeoutMs"].as_u64().unwrap_or(TIMEOUT_MS),
        run_timeout_ms: args["runTimeoutMs"].as_u64().unwrap_or(0),
        script_timeout_ms: TIMEOUT_MS,
        iteration_count: args["iterationCount"].as_u64().map(|n| n as u32),
        iteration_data: text("iterationData"),
        delay_request_ms: args["delayRequestMs"].as_u64().unwrap_or(0),
        vars: args["vars"]
            .as_object()
            .map(|vars| {
                vars.iter()
                    .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_owned()))
                    .collect()
            })
            .unwrap_or_default(),
        save: args["save"].as_bool().unwrap_or(false),
        bail: args["bail"].as_bool().unwrap_or(false),
        ..RunSelectionArgs::default()
    }
}

fn environment_files(root: &Path) -> Result<Map<String, Value>, Failure> {
    let dir = root.join("postman/environments");
    let mut names: Vec<_> = std::fs::read_dir(&dir)?
        .filter_map(|entry| {
            entry
                .ok()
                .map(|e| e.file_name().to_string_lossy().into_owned())
        })
        .collect();
    names.sort();
    let mut files = Map::new();
    for name in names {
        let body = std::fs::read_to_string(dir.join(&name))?;
        files.insert(format!("postman/environments/{name}"), json!(body));
    }
    Ok(files)
}

fn run_scenario(scenario: &Value, servers: &Servers) -> Result<Value, Failure> {
    let name = scenario["name"].as_str().unwrap_or_default();
    let source = if scenario["workspace"] == "ws" {
        support::fixture_ws()
    } else {
        support::fixture_http_ws()
    };
    let cloned = scenario["clone"].as_bool().unwrap_or(false);
    let clone = if cloned {
        Some(Clone::of(&source)?)
    } else {
        None
    };
    let root = clone.as_ref().map_or_else(|| text(&source), Clone::root);
    let mut context = servers.context.clone();
    context.insert("ws".into(), json!(root));
    if let Some(files) = scenario["files"].as_object() {
        for (path, body) in files {
            let target = Path::new(&root).join(path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(target, fill(body, &context).as_str().unwrap_or_default())?;
        }
    }
    let sink = Collect::new(name);
    let signal = AbortSignal::new();
    if scenario["aborted"].as_bool().unwrap_or(false) {
        signal.abort();
    }
    let args = selection_args(&root, &fill(&scenario["args"], &context));
    let ports = RunPorts {
        select: None,
        sink: Some(sink.clone()),
        bodies: Some(Arc::new(Mutex::new(BodyStore::new()))),
        signal: Some(signal),
        streams: None,
        reflections: None,
    };
    let (result, error) = match run_selection(&args, ports) {
        Ok(result) => (digest(&result), Value::Null),
        Err(error) => (
            Value::Null,
            json!({
                "message": error.message,
                "details": error.details,
                "exitCode": error.exit_code.code(),
            }),
        ),
    };
    let files = if cloned {
        environment_files(Path::new(&root))?
    } else {
        Map::new()
    };
    Ok(json!({
        "name": name,
        "context": context,
        "events": sink.json(),
        "result": result,
        "error": error,
        "files": files,
    }))
}

#[test]
fn givenEveryRecordedScenario_whenRunInRust_thenEventsResultsAndFilesMatchTypeScript()
-> Result<(), Failure> {
    let servers = start_servers()?;
    let scenarios: Vec<Value> = serde_json::from_str(SCENARIOS)?;
    let recorded: Vec<Value> = RECORDED
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?;
    let only = std::env::var("REPLAY_ONLY").ok();
    let mut failures = Vec::new();
    for scenario in &scenarios {
        let name = scenario["name"].as_str().unwrap_or_default();
        if only.as_deref().is_some_and(|only| only != name) {
            continue;
        }
        let expected = recorded
            .iter()
            .find(|record| record["name"] == name)
            .ok_or_else(|| format!("{name} was never recorded"))?;
        let actual = run_scenario(scenario, &servers)?;
        let (expected, actual) = (normalise(expected), normalise(&actual));
        if let Ok(dir) = std::env::var("REPLAY_DUMP") {
            let dump = |side: &str, value: &Value| {
                std::fs::write(
                    Path::new(&dir).join(format!("{name}.{side}.json")),
                    serde_json::to_string_pretty(value).unwrap_or_default(),
                )
            };
            dump("ts", &expected)?;
            dump("rust", &actual)?;
        }
        if let Some(difference) = first_difference("", &expected, &actual) {
            failures.push(format!("{name}: {difference}"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} scenario(s) differ from TypeScript:\n{}",
        failures.len(),
        failures.join("\n")
    );
    Ok(())
}
