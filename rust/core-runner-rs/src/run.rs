//! `api/run.ts`: resolve what to run, run it, and hand back outcomes plus warnings. Nothing here
//! knows whether a human, a file or a window is on the other end.

use std::sync::{Arc, Mutex};

use core_api_rs::select::{FAIL_ON_AMBIGUITY, SelectionPort};
use core_api_rs::selection::{
    CLI_CERT_LABEL, CONFIG_CERT_LABEL, EnvironmentChoice, NO_ENVIRONMENT_WARNING,
    select_environment, select_target,
};
use core_errors_rs::{Exit, PremanError};
use core_http_rs::port::transport::AbortSignal;
use core_tls_rustls_rs::certs::{TlsCertInput, TlsCertLayer, resolve_tls_certs};
use core_workspace_rs::port::collections::{RunTarget, list_requests};
use core_workspace_rs::port::discover::{load_preman_config, require_workspace};
use core_workspace_rs::port::environments::load_globals;
use core_workspace_rs::port::files::FileReader;
use core_workspace_rs::port::resources::load_resources;
use indexmap::IndexMap;
use protocol::run::RunEvent;
use serde_json::Value;

use crate::bodies::BodyStore;
use crate::emit::wire_exit;
use crate::events::RunEventSink;
use crate::outcome::{GroupRunOutcome, RunOutcome};
use crate::runner::{
    GroupRun, Machine, RequestRun, RunOptions, SINGLE, collection_variables, new_store, run_group,
    run_request,
};

/// A single-request run has exactly one request to report progress against.
const SINGLE_REQUEST_TOTAL: u64 = 1;
/// The run's thread: QuickJS wants at least 2 MiB (RULES), and a deep script gets 8 like a
/// main thread.
const RUN_STACK_BYTES: usize = 8 * 1024 * 1024;
const RUN_THREAD_NAME: &str = "preman-run";

/// `RunSelectionArgs`, less the ports (see [`RunPorts`]).
#[derive(Debug, Clone, Default)]
pub struct RunSelectionArgs {
    pub dir: String,
    pub selector: Option<String>,
    /// `Named` picks that environment; `NoEnvironment` says "none" out loud; `Unchosen` lets a
    /// sole environment be adopted or the selection port ask.
    pub env: EnvironmentChoice,
    pub url: Option<String>,
    pub tls: Option<bool>,
    /// Raw `--ssl-*` and `-k` values; resolved here, where the workspace is known.
    pub tls_certs: TlsCertInput,
    /// Where relative certificate paths are anchored. Distinct from `dir`.
    pub cert_base_dir: String,
    pub timeout_ms: u64,
    pub run_timeout_ms: u64,
    pub script_timeout_ms: u64,
    pub iteration_count: Option<u32>,
    pub iteration_data: Option<String>,
    pub delay_request_ms: u64,
    pub vars: IndexMap<String, String>,
    pub save: bool,
    pub prefer_descriptor: bool,
    /// Stop a collection run at the first request that does not fully succeed.
    pub bail: bool,
    pub working_dir: Option<String>,
    pub insecure_file_read: bool,
    /// Expose `eval` to scripts. Also settable per workspace via `.postman/preman.yaml`.
    pub safe_eval: bool,
}

/// What a front end plugs into a run. All optional: the CLI passes none of them.
#[derive(Clone, Default)]
pub struct RunPorts<'a> {
    /// How to resolve ambiguity. Defaults to refusing and listing the candidates.
    pub select: Option<&'a dyn SelectionPort>,
    /// Report progress as it happens.
    pub sink: Option<Arc<dyn RunEventSink>>,
    /// Where response bodies are deposited so the events can name them, not carry them.
    pub bodies: Option<Arc<Mutex<BodyStore>>>,
    /// Stops the run (decision 051): a window passes the signal of the run it is showing.
    pub signal: Option<AbortSignal>,
}

/// `RunSelectionResult`.
#[derive(Debug, Clone)]
pub struct RunSelectionResult {
    /// Set for a single-request run.
    pub outcome: Option<RunOutcome>,
    /// Set for a collection or folder run.
    pub group: Option<GroupRunOutcome>,
    pub exit_code: Exit,
    /// Advisory messages, unfiltered; the caller decides whether anyone sees them.
    pub warnings: Vec<String>,
}

/// `resolveIterations`.
pub fn resolve_iterations(requested: Option<u32>, rows: usize) -> u32 {
    requested.unwrap_or_else(|| {
        if rows > 0 {
            u32::try_from(rows).unwrap_or(u32::MAX)
        } else {
            SINGLE
        }
    })
}

/// `loadIterationData`'s rows as the data scope holds them.
fn rows_of(data: &Value) -> Vec<IndexMap<String, String>> {
    let Some(Value::Array(rows)) = data.get("rows") else {
        return Vec::new();
    };
    rows.iter()
        .map(|row| match row {
            Value::Object(cells) => cells
                .iter()
                .map(|(key, value)| {
                    let text = match value {
                        Value::String(text) => text.clone(),
                        other => other.to_string(),
                    };
                    (key.clone(), text)
                })
                .collect(),
            _ => IndexMap::new(),
        })
        .collect()
}

/// Runs `work` on a thread of its own, as the sandbox needs, and waits for it.
fn on_run_thread<T: Send>(
    work: impl FnOnce() -> Result<T, PremanError> + Send,
) -> Result<T, PremanError> {
    std::thread::scope(|scope| {
        let spawned = std::thread::Builder::new()
            .name(RUN_THREAD_NAME.to_owned())
            .stack_size(RUN_STACK_BYTES)
            .spawn_scoped(scope, work)
            .map_err(|e| PremanError::new(format!("the run could not start: {e}")))?;
        spawned
            .join()
            .unwrap_or_else(|_| Err(PremanError::new("the run stopped unexpectedly")))
    })
}

/// `runSelection`. Blocks until the run is over; the work happens on a dedicated thread (the
/// script sandbox needs a deep stack and cannot move), with one sandbox, one cookie jar, one
/// keep-alive pool and one set of gRPC channels for the whole run.
///
/// Cancel with `ports.signal`: the request on the wire ends as a transport failure that says it
/// was cancelled, and a group run enters no further request.
pub fn run_selection(
    args: &RunSelectionArgs,
    ports: RunPorts<'_>,
) -> Result<RunSelectionResult, PremanError> {
    let port = ports.select.unwrap_or(&FAIL_ON_AMBIGUITY);
    let ws = require_workspace(&args.dir)?;
    let files = FileReader::new(
        args.working_dir.as_deref().unwrap_or(&ws.root),
        args.insecure_file_read,
    )?;
    let resources = load_resources(&ws)?;
    let requests = list_requests(&ws)?;
    let rows = match &args.iteration_data {
        Some(path) => Some(rows_of(&core_data_rs::port::load(path)?)),
        None => None,
    };

    let target = select_target(&requests, args.selector.as_deref(), port)?;
    let environment = select_environment(&ws, &args.env, port)?;
    let mut warnings: Vec<String> = match environment {
        None => vec![NO_ENVIRONMENT_WARNING.to_owned()],
        Some(_) => Vec::new(),
    };

    // Highest precedence first: an explicit flag always beats the workspace file.
    let config = load_preman_config(&ws)?;
    let mut layers = vec![TlsCertLayer {
        label: CLI_CERT_LABEL.to_owned(),
        base_dir: args.cert_base_dir.clone(),
        input: args.tls_certs.clone(),
    }];
    if let Some(config) = &config {
        layers.push(TlsCertLayer {
            label: CONFIG_CERT_LABEL.to_owned(),
            base_dir: config.base_dir.clone(),
            input: config.tls_input(),
        });
    }
    let tls_certs = resolve_tls_certs(&layers)?;
    warnings.extend(tls_certs.warnings.iter().cloned());
    let globals = load_globals(&ws)?;

    let options = RunOptions {
        workspace: &ws,
        resources: &resources,
        environment: environment.as_ref(),
        globals: &globals,
        local_vars: &args.vars,
        url_override: args.url.as_deref(),
        tls_override: args.tls,
        tls_certs: Arc::new(tls_certs),
        files: &files,
        timeout_ms: args.timeout_ms,
        script_timeout_ms: args.script_timeout_ms,
        // The flag forces it on; the workspace config opts a checked-out repo in once.
        safe_eval: args.safe_eval || config.as_ref().is_some_and(|config| config.safe_eval),
        prefer_descriptor: args.prefer_descriptor,
        save: args.save,
        sink: ports.sink,
        bodies: ports.bodies,
        signal: ports.signal,
    };
    let rows = rows.unwrap_or_default();

    match target {
        RunTarget::Group(group) => {
            let outcome = on_run_thread(|| {
                let mut machine =
                    Machine::new(Arc::clone(&options.tls_certs), options.signal.clone())?;
                run_group(
                    &mut machine,
                    &options,
                    &GroupRun {
                        entries: &group.requests,
                        group_path: &group.path,
                        bail: args.bail,
                        iteration_count: resolve_iterations(args.iteration_count, rows.len()),
                        data: &rows,
                        delay_request_ms: args.delay_request_ms,
                        run_timeout_ms: args.run_timeout_ms,
                    },
                )
            })?;
            Ok(RunSelectionResult {
                exit_code: outcome.exit_code,
                outcome: None,
                group: Some(outcome),
                warnings,
            })
        }
        RunTarget::Request(entry) => {
            if args.iteration_count.unwrap_or(SINGLE) > SINGLE || rows.len() > 1 {
                return Err(PremanError::new(format!(
                    "iterations require a collection or folder; \"{}\" is a single request",
                    entry.path
                ))
                .with_details(["run its parent collection or folder instead"]));
            }
            // `run_group` owns the run boundary for a group; a lone request has no group to own
            // it, so the seam that decided to run one emits it.
            emit(&options, |run_id| RunEvent::RunStart {
                run_id,
                total: SINGLE_REQUEST_TOTAL,
            });
            let result = on_run_thread(|| {
                let mut machine =
                    Machine::new(Arc::clone(&options.tls_certs), options.signal.clone())?;
                let mut store = new_store(
                    &options,
                    collection_variables(&entry),
                    rows.first().unwrap_or(&IndexMap::new()),
                );
                run_request(
                    &mut machine,
                    &options,
                    RequestRun {
                        entry: &entry,
                        store: &mut store,
                        iteration: 0,
                        iteration_count: SINGLE,
                        save: options.save,
                    },
                )
            });
            let exit_code = result.as_ref().map_or(Exit::Cli, RunOutcome::exit_code);
            emit(&options, |run_id| RunEvent::RunEnd {
                run_id,
                exit_code: wire_exit(exit_code),
            });
            let outcome = result?;
            Ok(RunSelectionResult {
                exit_code,
                outcome: Some(outcome),
                group: None,
                warnings,
            })
        }
    }
}

fn emit(options: &RunOptions<'_>, event: impl FnOnce(String) -> RunEvent) {
    if let Some(sink) = &options.sink {
        sink.emit(event(sink.run_id().to_owned()));
    }
}
