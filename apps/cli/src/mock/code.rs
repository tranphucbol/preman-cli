//! `preman mock list` and `preman mock endpoints <name>`: Postman 12's code mocks under
//! `postman/mocks/` (record 125), read without running them.

use std::collections::BTreeMap;
use std::sync::Arc;

use preman_api::code_mocks::{
    MockReport, MockSummary, find_code_mock, list_code_mocks, match_code_mock,
};
use preman_api::environments::read_environment;
use preman_api::watch::{DEFAULT_DEBOUNCE, watch_workspace};
use preman_errors::{Exit, PremanError};
use preman_mock::{ScriptNote, Stopped};
use preman_mock_js::{CodeMockHandle, CodeMockOptions, CodeMockServer, MockLog, MockPort};
use preman_workspace::discover::require_workspace;

use super::{METHOD_COLUMN, Printer, counted, invalid, mock_config, until_interrupted};
use crate::args::Parsed;
use crate::cli::{err, out};
use crate::color::{bold, cyan, dim, red, yellow};
use crate::history::MockRecording;
use crate::render::to_json;
use crate::text::{pad_end, utf16_len};

pub const LIST_COMMAND: &str = "list";
pub const ENDPOINTS_COMMAND: &str = "endpoints";

pub fn list(dir: &str, json: bool) -> Result<Exit, PremanError> {
    let report = list_code_mocks(dir)?;
    let text = if json {
        to_json(&report)
    } else {
        render_list(&report)
    };
    out(&format!("{text}\n"));
    Ok(Exit::Ok)
}

pub fn endpoints(dir: &str, rest: &[String], json: bool) -> Result<Exit, PremanError> {
    let [name] = rest else {
        return Err(
            PremanError::new("preman mock endpoints takes one mock name")
                .with_exit_code(Exit::Cli)
                .with_details(["preman mock list names them"]),
        );
    };
    let report = list_code_mocks(dir)?;
    let summary = find_code_mock(&report, name)?;
    let text = if json {
        to_json(&summary.mock.endpoints)
    } else {
        render_endpoints(&report.root, &summary)
    };
    out(&format!("{text}\n"));
    Ok(Exit::Ok)
}

fn render_list(report: &MockReport) -> String {
    let mut lines = vec![dim(&format!("workspace {}", report.root)), String::new()];
    if report.mocks.is_empty() {
        lines.push(yellow("no code mocks under postman/mocks"));
    } else {
        lines.push(bold("code mocks"));
        let name_width = widest(report, |s| utf16_len(&s.mock.name));
        let title_width = widest(report, |s| utf16_len(&s.mock.title));
        for summary in &report.mocks {
            let mock = &summary.mock;
            let what = match summary.needs_node.first() {
                Some(site) => yellow(&format!(
                    "needs Node: require(\"{}\") at {}:{}",
                    site.module, site.file, site.line
                )),
                None => format!(
                    "{} endpoints, scenarios {}",
                    mock.endpoints.len(),
                    mock.scenarios
                        .iter()
                        .map(|s| s.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            };
            lines.push(format!(
                "  {}  {}  {}  {}",
                cyan(&pad_end(&mock.name, name_width)),
                pad_end(&mock.title, title_width),
                what,
                dim(&mock.folder)
            ));
        }
    }
    if !report.problems.is_empty() {
        lines.push(String::new());
        lines.push(bold("skipped"));
        for problem in &report.problems {
            lines.push(format!(
                "  {}  {}",
                yellow(&problem.message),
                dim(&problem.file)
            ));
        }
    }
    lines.join("\n")
}

fn widest(report: &MockReport, width: impl Fn(&MockSummary) -> usize) -> usize {
    report.mocks.iter().map(width).max().unwrap_or(0)
}

fn render_endpoints(root: &str, summary: &MockSummary) -> String {
    let mock = &summary.mock;
    let file = &mock.default_scenario().file;
    let mut lines = vec![
        dim(&format!("workspace {root}")),
        String::new(),
        format!("{}  {}", bold(&mock.name), dim(file)),
    ];
    if mock.endpoints.is_empty() {
        lines.push(yellow(
            "  no // @endpoint METHOD /path comments in the default scenario",
        ));
    }
    let path_width = mock
        .endpoints
        .iter()
        .map(|e| utf16_len(&e.path))
        .max()
        .unwrap_or(0);
    for endpoint in &mock.endpoints {
        lines.push(format!(
            "  {}{}  {}",
            cyan(&pad_end(&endpoint.method, METHOD_COLUMN)),
            pad_end(&endpoint.path, path_width),
            dim(&format!("line {}", endpoint.line))
        ));
    }
    lines.join("\n")
}

/// The options only a code mock reads.
pub const CODE_ONLY: [&str; 2] = ["scenario", "seed"];
/// The example mock's options, which a code mock's script makes moot.
const EXAMPLE_ONLY: [&str; 3] = ["delay", "unmatched", "unmatched-body"];
const KIND_COLUMN: usize = 6;
const NOTE_INDENT: &str = "          ";

/// The code mock `name` means, or `None` when it names none and may name requests.
pub fn named(dir: &str, name: &str) -> Result<Option<MockSummary>, PremanError> {
    let Ok(report) = list_code_mocks(dir) else {
        return Ok(None);
    };
    match_code_mock(&report, name)
}

/// `preman mock <mock>`: the code mock on its port until Ctrl-C, one line per call and the lines
/// its script wrote under it.
pub fn serve(
    values: &Parsed,
    dir: &str,
    summary: MockSummary,
    json: bool,
) -> Result<Exit, PremanError> {
    for flag in EXAMPLE_ONLY {
        if values.string(flag).is_some() {
            return Err(PremanError::new(format!(
                "--{flag} is for the example mock; a code mock's script answers every call"
            ))
            .with_exit_code(Exit::Cli));
        }
    }
    let ws = require_workspace(dir)?;
    let root = ws.root.clone();
    let mock = summary.mock;
    let environment = match values.string("env") {
        Some(name) => read_environment(dir, Some(name))?
            .values
            .into_iter()
            .collect(),
        None => BTreeMap::new(),
    };
    let base = mock_config(values)?;
    let port = match (values.string("port"), base.port) {
        (None, _) => MockPort::Manifest,
        (Some(_), None) => MockPort::Any,
        (Some(_), Some(port)) => MockPort::Fixed(port),
    };
    let seed = match values.string("seed") {
        None => None,
        Some(raw) => Some(
            raw.parse::<u64>()
                .map_err(|_| invalid("--seed", raw, "expected a whole number, such as 42"))?,
        ),
    };
    let options = CodeMockOptions {
        host: base.host,
        port,
        scenario: values.string("scenario").map(str::to_string),
        seed,
        environment,
        log: Arc::new(Stderr),
        ..CodeMockOptions::default()
    };
    let recording = MockRecording::open(&root, values.flag("verbose")).map(Arc::new);
    let handle = CodeMockServer::start(
        &root,
        &mock,
        options,
        Arc::new(Printer {
            json,
            recording: recording.clone(),
        }),
    )?;
    let handle = Arc::new(handle);
    let watch = {
        let handle = Arc::clone(&handle);
        let key = mock.key.clone();
        let folder = mock.folder.clone();
        let dir = dir.to_string();
        watch_workspace(
            &root,
            &[],
            DEFAULT_DEBOUNCE,
            move |changed| {
                if changed.iter().any(|path| path.contains(&folder)) {
                    reload(&dir, &key, &handle);
                }
            },
            |degraded| err(&format!("{}\n", yellow(&format!("warn: {degraded}")))),
        )
    };
    let reachable = if base.host.is_loopback() {
        String::new()
    } else {
        ", reachable from the network".to_string()
    };
    err(&format!(
        "listening on http://{} (code mock {}, scenario {}, {}){reachable}\n",
        handle.address(),
        mock.name,
        handle.default_scenario(),
        counted(mock.endpoints.len(), "endpoint")
    ));
    let exit = until_interrupted(move |drain| {
        drop(watch);
        match Arc::try_unwrap(handle) {
            Ok(handle) => handle.stop(drain),
            Err(_) => Stopped::default(),
        }
    });
    if let Some(recording) = recording {
        recording.finish();
    }
    exit
}

/// A save in the mock's folder makes its realm again; a file that does not load keeps the one
/// that runs.
fn reload(dir: &str, key: &str, handle: &CodeMockHandle) {
    let found = list_code_mocks(dir).ok().and_then(|report| {
        report
            .mocks
            .into_iter()
            .find(|summary| summary.mock.key == key)
    });
    let Some(summary) = found else {
        err(&format!(
            "{}\n",
            red(&format!(
                "mock \"{}\" not reloaded: its manifest is gone",
                handle.name()
            ))
        ));
        return;
    };
    match handle.reload(&summary.mock) {
        Ok(()) => err(&format!(
            "{}\n",
            dim(&format!("mock \"{}\" reloaded", handle.name()))
        )),
        Err(error) => err(&format!("{}\n", red(&error.message))),
    }
}

/// One line the script wrote: `          log    added A1`.
pub fn note_line(note: &ScriptNote) -> String {
    let kind = pad_end(&note.kind, KIND_COLUMN);
    let text = match note.kind.as_str() {
        "error" | "failed" => red(&note.text),
        "warn" => yellow(&note.text),
        _ => note.text.clone(),
    };
    format!("{NOTE_INDENT}{}  {text}", dim(&kind))
}

/// What the script wrote outside a call: as it loaded, in its timers, on a reload.
struct Stderr;

impl MockLog for Stderr {
    fn note(&self, note: &ScriptNote) {
        err(&format!("{}\n", note_line(note).trim_start()));
    }
}
