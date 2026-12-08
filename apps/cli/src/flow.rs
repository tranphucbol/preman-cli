//! `preman flow`: run, list, lint and describe Postman flows, and read the runs history kept
//! (plan 034, record 105). A run prints a line per firing as it ends, a heartbeat for a node
//! that waits, and why it stopped last; its events go to history and, with `--log`, to a file.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use preman_api::catalog::{NodeKind, build_catalog};
use preman_api::flow_file::{FlowMatch, match_flow};
use preman_api::selection::EnvironmentChoice;
use preman_errors::{Exit, PremanError};
use preman_flow::log::{Names, Reader, Row};
use preman_flow::wire::{FlowEnvelope, FlowView, NodeId};
use preman_flow::{
    Compiled, FlowEventSink, FlowPorts, FlowRunArgs, compile, inspect, kinds, read_flow, run_flow,
};
use preman_history::{FlowRunQuery, History};
use preman_report::{stringify, to_flow_json_report, to_flow_junit_report};
use preman_runner::BodyStore;
use preman_workspace::discover::require_workspace;
use preman_workspace::paths::{FLOW_SUFFIX, node_id_for};
use serde_json::Value;

use crate::args::Parsed;
use crate::cli::{err, out};
use crate::color::{dim, yellow};
use crate::history::{FlowObserver, Recording, reader};
use crate::render::flow::{
    Listed, render_flow_lint, render_flow_list, render_heartbeat, render_kinds, render_log_header,
    render_row, render_runs, render_stop, render_write,
};
use crate::render::to_json;
use crate::reporters::{Reporter, has_human_reporter, resolve_reporter_targets};
use crate::text::utf16_len;

/// A node waiting longer than this prints where the time goes, and again every as long.
const HEARTBEAT: Duration = Duration::from_secs(5);
/// How often the heartbeat looks.
const HEARTBEAT_TICK: Duration = Duration::from_millis(250);
/// The events of a whole run not printed yet: the ones the recorder wrote late, under the
/// numbers they had when they happened.
fn unread(all: Vec<FlowEnvelope>, seen: &HashSet<u64>) -> Vec<FlowEnvelope> {
    all.into_iter()
        .filter(|envelope| !seen.contains(&envelope.seq))
        .collect()
}

/// How often `flow log --follow` reads what history has gained.
const FOLLOW_TICK: Duration = Duration::from_millis(250);
const JSON_INDENT: usize = 2;
const UNTIL_OUTPUT: &str = "output";
const DEFAULT_NOUN: &str = "item";
const RUN_ID_MARK: char = '#';
/// How much of an output's JSON the end of a run quotes.
const OUTPUT_CHARS: usize = 120;
const SUBCOMMANDS: &str = "expected `run`, `list`, `lint`, `kinds`, `runs` or `log`";

/// `preman flow --help`. Kept apart from the global help, whose text is recorded.
pub fn help() -> String {
    let defaults = FlowRunArgs::default();
    format!(
        "preman flow — run Postman flows (postman/flows/*.flow) from the CLI

Usage
  preman flow run <file or name> [options]   run a flow: a line per firing, why it stopped last
  preman flow list                           the workspace's flows, their inputs and scenarios
  preman flow lint [<file or name>]          wire flows without running them; exit 1 on a problem
  preman flow kinds                          the node kinds preman runs
  preman flow runs [<file or name>]          the runs history kept, newest first
  preman flow log <run-id | id | last>       a kept run's log [--node <name>] [--follow]

Run options
  --environment, -e <name>   environment the requests resolve {{{{variables}}}} from
  --input <key=value>        a Start input, over the scenario's value; repeatable
  --scenario <name>          one of the flow's scenarios (its data row)
  --var <key=value>          a variable every request sees; repeatable
  --timeout <ms>             the whole run's budget (default: {timeout})
  --idle <ms>                end once only sources remain, idle this long (default: {idle})
  --until output             end as soon as an Output node has fired
  --timeout-request <ms>     each request's deadline (default: {request})
  --timeout-script <ms>      each script's budget (default: {script})
  --max-loop <n>             the most times a node on a cycle runs (default: {max_loop})
  --no-save                  write no script-set value to the env file, whatever a block allows
  --reporter, -r <names>     cli, json, junit (comma-separated)
  --reporter-json-export <path>, --reporter-junit-export <path>
  --log <file.ndjson>        every event of the run as NDJSON, as it happens
  --json                     JSON for run (the json reporter), list, lint, kinds, runs and log

Exit codes
  0 ok, 1 the flow cannot be read or wired, 2 a transport failure in any node,
  3 a business return_code, 4 a failed test

Runs are kept in the app's history beside its requests; PREMAN_HISTORY=off keeps one out.",
        timeout = defaults.timeout_ms,
        idle = defaults.idle_ms,
        request = defaults.request_timeout_ms,
        script = defaults.script_timeout_ms,
        max_loop = defaults.max_loop,
    )
}

pub fn command(
    values: &Parsed,
    dir: &str,
    rest: &[String],
    json: bool,
    verbose: bool,
) -> Result<Exit, PremanError> {
    let Some((sub, rest)) = rest.split_first() else {
        out(&format!("{}\n", help()));
        return Ok(Exit::Cli);
    };
    let given = (!rest.is_empty()).then(|| rest.join(" "));
    match sub.as_str() {
        "run" => {
            let Some(given) = given else {
                return Err(PremanError::new("usage: preman flow run <file or name>")
                    .with_details(["run `preman flow list` to see the workspace's flows"]));
            };
            run(values, dir, &given, json, verbose)
        }
        "list" => {
            let (root, flows) = flows(dir)?;
            let views = views(&root, &flows);
            let listed = listed(&flows, &views);
            out(&format!("{}\n", render_flow_list(&root, &listed, json)));
            Ok(Exit::Ok)
        }
        "lint" => {
            let (root, mut flows) = flows(dir)?;
            if let Some(given) = given {
                flows = vec![resolve(&root, &flows, &given)?];
            }
            let views = views(&root, &flows);
            let listed = listed(&flows, &views);
            out(&format!("{}\n", render_flow_lint(&root, &listed, json)));
            let failed = views
                .iter()
                .any(|view| view.as_ref().map_or(true, |view| !view.problems.is_empty()));
            Ok(if failed { Exit::Cli } else { Exit::Ok })
        }
        "kinds" => {
            out(&format!("{}\n", render_kinds(&kinds(), json)));
            Ok(Exit::Ok)
        }
        "runs" => {
            let (root, flows) = flows(dir)?;
            let file = given
                .map(|given| resolve(&root, &flows, &given).map(|flow| flow.id))
                .transpose()?;
            let history = reader(verbose)?;
            let runs = history.flow_runs(&FlowRunQuery {
                root: root.clone(),
                file,
                limit: None,
            });
            history.close();
            out(&format!(
                "{}\n",
                render_runs(&root, &runs.map_err(PremanError::new)?, json)
            ));
            Ok(Exit::Ok)
        }
        "log" => {
            let Some(given) = given else {
                return Err(
                    PremanError::new("usage: preman flow log <run-id | id | last>")
                        .with_details(["run `preman flow runs` to see the runs history kept"]),
                );
            };
            log(values, dir, &given, json, verbose)
        }
        _ => Err(
            PremanError::new(format!("unknown flow subcommand \"{sub}\""))
                .with_details([SUBCOMMANDS]),
        ),
    }
}

/// A flow file: its id under the root, its name and where it is.
#[derive(Clone)]
struct Chosen {
    id: String,
    name: String,
    file: String,
}

/// The workspace's root and its flows, as the catalog lists them.
fn flows(dir: &str) -> Result<(String, Vec<Chosen>), PremanError> {
    let catalog = build_catalog(dir)?;
    let flows = catalog
        .nodes
        .into_iter()
        .filter(|node| node.kind == NodeKind::Flow)
        .map(|node| Chosen {
            id: node.id,
            name: node.name,
            file: node.file,
        })
        .collect();
    Ok((catalog.root, flows))
}

/// `<file or name>`: a path to a `.flow` file, a flow's id, its file name, or its name. A name two
/// flows share is an error that lists them; nothing is guessed.
fn resolve(root: &str, flows: &[Chosen], given: &str) -> Result<Chosen, PremanError> {
    let as_path = PathBuf::from(given);
    if given.ends_with(FLOW_SUFFIX) && as_path.is_file() {
        let absolute = std::path::absolute(&as_path).unwrap_or(as_path);
        let id = node_id_for(root, &absolute.to_string_lossy());
        if let Some(node) = flows.iter().find(|node| node.id == id) {
            return Ok(node.clone());
        }
        return Ok(Chosen {
            id,
            name: absolute
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default(),
            file: absolute.to_string_lossy().into_owned(),
        });
    }
    let pairs: Vec<(&str, &str)> = flows
        .iter()
        .map(|node| (node.id.as_str(), node.name.as_str()))
        .collect();
    match match_flow(&pairs, given) {
        FlowMatch::One(at) => Ok(flows[at].clone()),
        FlowMatch::None => Err(
            PremanError::new(format!("no flow \"{given}\" in this workspace")).with_details(
                if flows.is_empty() {
                    vec!["postman/flows has no .flow files".to_owned()]
                } else {
                    flows
                        .iter()
                        .map(|node| format!("{} ({})", node.id, node.name))
                        .collect()
                },
            ),
        ),
        FlowMatch::Many(many) => {
            Err(
                PremanError::new(format!("\"{given}\" names {} flows", many.len())).with_details(
                    many.iter()
                        .map(|&at| format!("{} ({})", flows[at].id, flows[at].name)),
                ),
            )
        }
    }
}

fn views(root: &str, flows: &[Chosen]) -> Vec<Result<FlowView, String>> {
    let workspace = require_workspace(root);
    flows
        .iter()
        .map(|flow| {
            let workspace = workspace.as_ref().map_err(|e| e.message.clone())?;
            let raw = read_flow(Path::new(&flow.file)).map_err(|e| e.message)?;
            Ok(inspect(&raw, workspace))
        })
        .collect()
}

fn listed<'a>(flows: &'a [Chosen], views: &'a [Result<FlowView, String>]) -> Vec<Listed<'a>> {
    flows
        .iter()
        .zip(views)
        .map(|(flow, view)| Listed {
            id: &flow.id,
            view: view.as_ref().map_err(String::as_str),
        })
        .collect()
}

fn key_values(entries: &[String], flag: &str) -> Result<IndexMap<String, String>, PremanError> {
    let mut pairs = IndexMap::new();
    for entry in entries {
        match entry.find('=') {
            Some(at) if at > 0 => {
                pairs.insert(entry[..at].to_owned(), entry[at + 1..].to_owned());
            }
            _ => {
                return Err(PremanError::new(format!(
                    "invalid {flag} \"{entry}\"; expected key=value"
                )));
            }
        }
    }
    Ok(pairs)
}

fn milliseconds(values: &Parsed, name: &str, fallback: u64) -> Result<u64, PremanError> {
    let Some(raw) = values.string(name) else {
        return Ok(fallback);
    };
    match raw.trim().parse::<u64>() {
        Ok(ms) if ms > 0 && ms.to_string() == raw.trim() => Ok(ms),
        _ => Err(PremanError::new(format!(
            "invalid --{name} \"{raw}\"; expected a positive integer"
        ))),
    }
}

fn run_args(values: &Parsed) -> Result<FlowRunArgs, PremanError> {
    let defaults = FlowRunArgs::default();
    let until_output = match values.string("until") {
        None => false,
        Some(UNTIL_OUTPUT) => true,
        Some(other) => {
            return Err(PremanError::new(format!(
                "invalid --until \"{other}\"; expected \"{UNTIL_OUTPUT}\""
            )));
        }
    };
    let environment = values
        .string("environment")
        .or_else(|| values.string("env"))
        .map_or(EnvironmentChoice::Unchosen, |name| {
            EnvironmentChoice::Named(name.to_owned())
        });
    Ok(FlowRunArgs {
        environment,
        inputs: key_values(values.strings("input"), "--input")?
            .into_iter()
            .map(|(key, value)| (key, Value::String(value)))
            .collect(),
        scenario: values.string("scenario").map(str::to_owned),
        timeout_ms: milliseconds(values, "timeout", defaults.timeout_ms)?,
        idle_ms: milliseconds(values, "idle", defaults.idle_ms)?,
        until_output,
        vars: key_values(values.strings("var"), "--var")?,
        request_timeout_ms: milliseconds(values, "timeout-request", defaults.request_timeout_ms)?,
        script_timeout_ms: milliseconds(values, "timeout-script", defaults.script_timeout_ms)?,
        max_loop: u32::try_from(milliseconds(values, "max-loop", defaults.max_loop.into())?)
            .map_err(|_| {
                PremanError::new(format!(
                    "invalid --max-loop \"{}\"; expected a positive integer",
                    values.string("max-loop").unwrap_or_default()
                ))
            })?,
        save: !values.flag("no-save"),
    })
}

/// The titles and the item nouns of a compiled flow's nodes.
struct Titles {
    titles: HashMap<NodeId, String>,
    nouns: HashMap<NodeId, String>,
    width: usize,
}

impl Titles {
    fn of(compiled: &Compiled) -> Self {
        let titles: HashMap<NodeId, String> = compiled
            .nodes
            .iter()
            .map(|node| (node.id.clone(), node.title.clone()))
            .collect();
        let nouns = compiled
            .nodes
            .iter()
            .filter_map(|node| {
                let noun = node.kind.and_then(|kind| kind.item_noun.as_deref())?;
                Some((node.id.clone(), noun.to_owned()))
            })
            .collect();
        let width = titles
            .values()
            .map(|title| utf16_len(title))
            .max()
            .unwrap_or(0);
        Self {
            titles,
            nouns,
            width,
        }
    }
}

impl Names for Titles {
    fn node(&self, id: &str) -> String {
        self.titles
            .get(id)
            .cloned()
            .unwrap_or_else(|| id.to_owned())
    }
}

/// What the terminal shows of a run in flight.
struct Printer {
    reader: Reader,
    started: Instant,
    /// The last heartbeat each running firing printed, in whole seconds waited.
    beats: HashMap<(NodeId, u32), u64>,
    human: bool,
}

struct Sink {
    run_id: String,
    titles: Titles,
    printer: Mutex<Printer>,
    history: Option<FlowObserver>,
    log: Option<Mutex<BufWriter<File>>>,
    log_failed: Mutex<Option<String>>,
    done: Mutex<bool>,
    wake: Condvar,
}

impl FlowEventSink for Sink {
    fn run_id(&self) -> &str {
        &self.run_id
    }

    fn emit(&self, envelope: FlowEnvelope) {
        if let Some(log) = &self.log {
            let mut file = log.lock().unwrap_or_else(PoisonError::into_inner);
            let line = serde_json::to_string(&envelope).unwrap_or_default();
            let written = writeln!(file, "{line}").and_then(|()| file.flush());
            if let Err(cause) = written {
                self.log_failed
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get_or_insert(cause.to_string());
            }
        }
        if let Some(history) = &self.history {
            history(std::slice::from_ref(&envelope));
        }
        let mut printer = self.printer.lock().unwrap_or_else(PoisonError::into_inner);
        let row = printer.reader.push(&envelope);
        if let Some(row) = row.filter(|row| printer.human && row.firing.is_some()) {
            self.print(&row);
            // What its scripts set in the environment, saved or not, under the row (record 115).
            let writes = row
                .firing
                .and_then(|firing| printer.reader.digest.numbered(&row.node, firing))
                .map(|firing| firing.writes.clone())
                .unwrap_or_default();
            for write in writes {
                out(&format!("{}\n", render_write(&write)));
            }
        }
    }
}

impl Sink {
    fn print(&self, row: &Row) {
        out(&format!(
            "{}\n",
            render_row(row, &self.titles.node(&row.node), self.titles.width)
        ));
    }

    /// Prints a heartbeat for each firing that has waited another [`HEARTBEAT`].
    fn beat(&self) {
        let mut printer = self.printer.lock().unwrap_or_else(PoisonError::into_inner);
        if !printer.human {
            return;
        }
        let now_ms = printer.started.elapsed().as_secs_f64() * 1000.0;
        let step = HEARTBEAT.as_secs();
        let mut lines = Vec::new();
        for firing in printer.reader.digest.running() {
            let waited = ((now_ms - firing.started_ms).max(0.0) / 1000.0) as u64;
            let due = waited / step * step;
            let key = (firing.node.clone(), firing.firing);
            if due == 0 || printer.beats.get(&key).is_some_and(|last| *last >= due) {
                continue;
            }
            let seen = printer.reader.digest.seen.get(&firing.node).map(|seen| {
                (
                    seen.items,
                    seen.matched,
                    self.titles
                        .nouns
                        .get(&firing.node)
                        .map_or(DEFAULT_NOUN, String::as_str),
                )
            });
            let pass = preman_flow::wire::pass(&firing.frame);
            lines.push((
                key,
                due,
                render_heartbeat(&self.titles.node(&firing.node), due, seen, pass.as_deref()),
            ));
        }
        for (key, due, line) in lines {
            printer.beats.insert(key, due);
            out(&format!("{line}\n"));
        }
    }

    fn heartbeat(self: &Arc<Self>) -> std::thread::JoinHandle<()> {
        let sink = Arc::clone(self);
        std::thread::spawn(move || {
            let mut done = sink.done.lock().unwrap_or_else(PoisonError::into_inner);
            while !*done {
                done = sink
                    .wake
                    .wait_timeout(done, HEARTBEAT_TICK)
                    .map_or_else(|e| e.into_inner().0, |(guard, _)| guard);
                if *done {
                    break;
                }
                drop(done);
                sink.beat();
                done = sink.done.lock().unwrap_or_else(PoisonError::into_inner);
            }
        })
    }

    fn stop(&self) {
        *self.done.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.wake.notify_all();
    }
}

fn open_log(path: &str) -> Result<BufWriter<File>, PremanError> {
    File::create(path).map(BufWriter::new).map_err(|cause| {
        PremanError::new(format!("could not write the run log to \"{path}\""))
            .with_details([cause.to_string()])
    })
}

fn run(
    values: &Parsed,
    dir: &str,
    given: &str,
    json: bool,
    verbose: bool,
) -> Result<Exit, PremanError> {
    let mut names = values.strings("reporter").to_vec();
    if json {
        names.push(Reporter::Json.name().to_owned());
    }
    let reporters = resolve_reporter_targets(
        &names,
        &[
            (
                Reporter::Json,
                values.string("reporter-json-export").map(str::to_owned),
            ),
            (
                Reporter::Junit,
                values.string("reporter-junit-export").map(str::to_owned),
            ),
        ],
    )?;
    let human = has_human_reporter(&reporters);
    let args = run_args(values)?;
    let (root, flows) = flows(dir)?;
    let flow = resolve(&root, &flows, given)?;
    let workspace = require_workspace(&root)?;
    let raw = read_flow(Path::new(&flow.file))?;
    let compiled = compile(&raw, &workspace)?;
    let log = values.string("log").map(open_log).transpose()?;

    let environment = match &args.environment {
        EnvironmentChoice::Named(name) => Some(name.clone()),
        _ => None,
    };
    let recording = Recording::open_flow(&root, environment, verbose);
    let bodies = recording.as_ref().map_or_else(
        || Arc::new(Mutex::new(BodyStore::new())),
        |recording| Arc::clone(&recording.bodies),
    );
    let run_id = recording.as_ref().map_or_else(
        || format!("flow-cli-{}", std::process::id()),
        |recording| recording.run_id().to_owned(),
    );
    let sink = Arc::new(Sink {
        run_id,
        titles: Titles::of(&compiled),
        printer: Mutex::new(Printer {
            reader: Reader::default(),
            started: Instant::now(),
            beats: HashMap::new(),
            human,
        }),
        history: recording.as_ref().map(Recording::flow_observer),
        log: log.map(Mutex::new),
        log_failed: Mutex::new(None),
        done: Mutex::new(false),
        wake: Condvar::new(),
    });
    let heartbeat = sink.heartbeat();
    let ports = FlowPorts {
        sink: Some(Arc::clone(&sink) as Arc<dyn FlowEventSink>),
        bodies: Some(bodies),
        ..FlowPorts::default()
    };
    let outcome = run_flow(&compiled, &args, ports);
    sink.stop();
    let _ = heartbeat.join();
    if let Some(recording) = recording {
        recording.flow_done(outcome.as_ref().err());
        recording.finish();
    }
    let outcome = outcome?;
    if let Some(cause) = sink
        .log_failed
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
    {
        err(&format!(
            "{}\n",
            yellow(&format!("warn: the run log is incomplete: {cause}"))
        ));
    }

    // On stderr whatever the reporter: `--json` and a file-only reporter keep stdout their own.
    for warning in &outcome.warnings {
        err(&format!("{}\n", yellow(&format!("warn: {warning}"))));
    }
    if human {
        for (key, value) in &outcome.outputs {
            let text = serde_json::to_string(value).unwrap_or_default();
            out(&format!(
                "{}\n",
                dim(&format!("output {key} = {}", clip(&text, OUTPUT_CHARS)))
            ));
        }
        out(&format!(
            "{}\n",
            render_stop(&outcome.stop, outcome.exit_code == Exit::Ok)
        ));
    }
    for resolved in &reporters {
        let content = match resolved.reporter {
            Reporter::Cli => continue,
            Reporter::Json => stringify(
                &to_flow_json_report(&outcome.events, &sink.titles),
                JSON_INDENT,
            ),
            Reporter::Junit => to_flow_junit_report(&outcome.events, &sink.titles),
        };
        match &resolved.export_path {
            None => out(&format!("{content}\n")),
            Some(path) => crate::nodefs::write_file(path, &content).map_err(|cause| {
                PremanError::new(format!("could not write reporter output to \"{path}\""))
                    .with_details([cause])
            })?,
        }
    }
    Ok(outcome.exit_code)
}

fn clip(text: &str, chars: usize) -> String {
    if text.chars().count() <= chars {
        return text.to_owned();
    }
    let mut clipped: String = text.chars().take(chars - 1).collect();
    clipped.push('…');
    clipped
}

/// The flow a kept run was of, as it is now, for its node titles; ids when it no longer reads.
fn names_of(root: &str, file: &str) -> Option<FlowView> {
    let workspace = require_workspace(root).ok()?;
    let raw = read_flow(&Path::new(root).join(file)).ok()?;
    Some(inspect(&raw, &workspace))
}

fn title_width(view: Option<&FlowView>) -> usize {
    view.map_or(0, |view| {
        view.nodes
            .iter()
            .map(|node| utf16_len(&node.title))
            .max()
            .unwrap_or(0)
    })
}

fn log(
    values: &Parsed,
    dir: &str,
    given: &str,
    json: bool,
    verbose: bool,
) -> Result<Exit, PremanError> {
    let workspace = require_workspace(dir)?;
    let root = workspace.root.clone();
    let history = reader(verbose)?;
    let answer = read_log(&history, &root, values, given, json);
    history.close();
    answer
}

fn read_log(
    history: &History,
    root: &str,
    values: &Parsed,
    given: &str,
    json: bool,
) -> Result<Exit, PremanError> {
    let reference = given.strip_prefix(RUN_ID_MARK).unwrap_or(given);
    let id = history
        .find_flow_run(root, reference)
        .map_err(PremanError::new)?
        .ok_or_else(|| {
            PremanError::new(format!(
                "no flow run \"{given}\" in this workspace's history"
            ))
            .with_details(["run `preman flow runs` to see the runs history kept"])
        })?;
    if json {
        let record = history.flow_run(id).map_err(PremanError::new)?;
        out(&format!("{}\n", to_json(&record)));
        return Ok(Exit::Ok);
    }
    let Some(row) = history.flow_run_row(id).map_err(PremanError::new)? else {
        return Err(PremanError::new(format!(
            "flow run {id} is gone from history"
        )));
    };
    let view = names_of(root, &row.file);
    let width = title_width(view.as_ref());
    let title = |node: &str| match &view {
        Some(view) => view.node(node),
        None => node.to_owned(),
    };
    let only = values.string("node");
    let follow = values.flag("follow");
    out(&format!("{}\n", render_log_header(&row)));
    let mut reader = Reader::default();
    let mut after: Option<u64> = None;
    // The recorder writes a source's last missed items and its `dropped` count when the run
    // ends, under the numbers they had: the end reads the run again for those.
    let mut seen: HashSet<u64> = HashSet::new();
    let mut late = false;
    loop {
        let events = if late {
            unread(
                history.flow_events(id, None).map_err(PremanError::new)?,
                &seen,
            )
        } else {
            history.flow_events(id, after).map_err(PremanError::new)?
        };
        for envelope in &events {
            after = after.max(Some(envelope.seq));
            seen.insert(envelope.seq);
            let Some(row) = reader.push(envelope) else {
                continue;
            };
            let name = title(&row.node);
            if only.is_some_and(|only| only != row.node && only != name) {
                continue;
            }
            out(&format!(
                "{}\n",
                render_row(&row, &name, width.max(utf16_len(&name)))
            ));
        }
        let current = history.flow_run_row(id).map_err(PremanError::new)?;
        let ended = current
            .as_ref()
            .and_then(|row| row.exit_code.map(|code| (row, code)));
        if let Some((row, code)) = ended {
            if !events.is_empty() || !late {
                late = true;
                continue;
            }
            let record = history.flow_run(id).map_err(PremanError::new)?;
            match record.and_then(|record| record.stop_reason) {
                Some(stop) => out(&format!("{}\n", render_stop(&stop, code == 0))),
                None => out(&format!("{}\n", row.stop.clone().unwrap_or_default())),
            }
            return Ok(Exit::Ok);
        }
        if !follow {
            out(&format!(
                "{}\n",
                yellow("still running; `--follow` reads it as it goes")
            ));
            return Ok(Exit::Ok);
        }
        std::thread::sleep(FOLLOW_TICK);
    }
}

#[cfg(test)]
mod tests {
    use preman_flow::wire::{DropKind, FlowEvent};

    use super::*;

    fn dropped(seq: u64) -> FlowEnvelope {
        FlowEnvelope {
            run_id: "flow-1".to_owned(),
            seq,
            t_ms: 0.0,
            event: FlowEvent::Dropped {
                node: "s0urce01".to_owned(),
                what: DropKind::Items,
                count: 3,
            },
        }
    }

    #[test]
    fn given_events_written_late_under_older_numbers_when_followed_to_the_end_then_they_are_read() {
        let seen: HashSet<u64> = [0, 1, 2, 5, 6].into_iter().collect();
        let all = (0..7).map(dropped).collect();
        let late: Vec<u64> = unread(all, &seen).iter().map(|event| event.seq).collect();
        assert_eq!(late, [3, 4]);
    }
}
