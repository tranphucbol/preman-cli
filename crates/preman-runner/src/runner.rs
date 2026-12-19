//! `runner.ts`: one request end to end, and a collection or folder in order.
//!
//! Everything here runs on the run's own thread (see [`crate::run`]): the sandbox cannot leave
//! it, and the keep-alive pool and the gRPC channels belong to the one tokio runtime it owns.

use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::wire::RunEvent;
use indexmap::IndexMap;
use preman_errors::{Exit, PremanError};
use preman_grpc::client::{SharedChannels, StreamDeadline};
use preman_grpc::engine::GrpcEngine;
use preman_grpc::reflection::ReflectionCache;
use preman_http::cookies::CookieJar;
use preman_http::engine::HttpEngine;
use preman_http::invoke::ConnectionPool;
use preman_http::transport::AbortSignal;
use preman_kafka::spill::SpillDir;
use preman_scripts::chain::{RequestScript, ScriptGroup};
use preman_scripts::sandbox::Sandbox;
use preman_scripts::send::HeaderValue;
use preman_tls::certs::TlsCertOptions;
use preman_vars::store::{Scope, VariableStore};
use preman_workspace::collections::RequestEntry;
use preman_workspace::definitions::{GroupDefinition, collection_variables_of};
use preman_workspace::discover::Workspace;
use preman_workspace::environments::{EnvironmentEntry, save_environment_values};
use preman_workspace::files::FileReader;
use preman_workspace::request_file::{
    GRPC_KIND, HTTP_KIND, KAFKA_KIND, Protocol, SQL_KIND, parse_request_document,
    parse_request_file,
};
use preman_workspace::resources::Resources;
use preman_yaml::Value as Yaml;
use serde_json::Value;

use crate::bodies::BodyStore;
use crate::emit::{request_events, wire_exit};
use crate::events::RunEventSink;
use crate::faker::SharedFaker;
use crate::grpc_stream::StreamPort;
use crate::outcome::{
    BailReason, ErrorInfo, GroupRunItem, GroupRunOutcome, ItemStatus, RunOutcome, aggregate_exit,
    aggregate_tests,
};
use crate::schema_override::SchemaOverride;
use crate::{grpc, http, kafka, sql};

/// `RUNNABLE_KINDS`.
const RUNNABLE_KINDS: [&str; 4] = [GRPC_KIND, HTTP_KIND, KAFKA_KIND, SQL_KIND];
/// Business-status field names, per `ReturnCode` in asset-exchange-v2-common.proto.
const RETURN_CODE_FIELDS: [&str; 2] = ["return_code", "returnCode"];
const RETURN_CODE_OK: &str = "OK";
const RETURN_CODE_ONE: &str = "1";
const FIRST_ITERATION: u32 = 0;
const SINGLE_ITERATION: u32 = 1;
const NO_RUN_BUDGET: u64 = 0;

/// `RunOptions`, less what changes per request: what every request of one run shares.
pub struct RunOptions<'a> {
    pub workspace: &'a Workspace,
    pub resources: &'a Resources,
    pub environment: Option<&'a EnvironmentEntry>,
    pub globals: &'a IndexMap<String, String>,
    /// `--var key=value` overrides, highest precedence.
    pub local_vars: &'a IndexMap<String, String>,
    pub url_override: Option<&'a str>,
    pub tls_override: Option<bool>,
    /// Certificate material shared by both transports; resolved once per run.
    pub tls_certs: Arc<TlsCertOptions>,
    pub files: &'a FileReader,
    pub timeout_ms: u64,
    /// Whether `timeout_ms` bounds a whole gRPC stream or only the wait for its headers.
    pub stream_deadline: StreamDeadline,
    /// Wall-clock budget for each pre-request or post-response script.
    pub script_timeout_ms: u64,
    /// Expose `eval` to scripts so they can rehydrate a shared library.
    pub safe_eval: bool,
    pub prefer_descriptor: bool,
    /// `--proto` and `--import-path`, settled.
    pub schema_override: &'a SchemaOverride,
    /// Persist script-mutated environment variables back to the YAML file.
    pub save: bool,
    /// Report progress as it happens. When it is `None` not one event is constructed.
    pub sink: Option<Arc<dyn RunEventSink>>,
    /// Where a response body is deposited so a `response-body` event can name it.
    pub bodies: Option<Arc<Mutex<BodyStore>>>,
    /// Stops the run: the request's own call and any `pm.sendRequest` it waits on.
    pub signal: Option<AbortSignal>,
    /// The document a single-request run sends in place of the request's file.
    pub draft: Option<&'a Yaml>,
    /// Set, a client or bidi stream stays open for messages sent by hand (decision 13).
    pub streams: Option<Arc<dyn StreamPort>>,
    /// What a SQL write's transaction becomes (record 131).
    pub sql_writes: crate::run::SqlWrites,
}

/// What a run owns for as long as it runs: the sandbox its scripts share (so a library one
/// script loaded is there for the next), the cookie jar, the keep-alive pool and the gRPC
/// channels, all on one runtime.
pub struct Machine {
    pub(crate) runtime: tokio::runtime::Runtime,
    pub(crate) sandbox: Sandbox,
    pub(crate) pool: ConnectionPool,
    pub(crate) grpc: GrpcEngine,
    pub(crate) jar: Arc<Mutex<CookieJar>>,
    pub(crate) http: Rc<HttpEngine>,
    /// The certificates the pool's sockets were opened with.
    pool_certs: Arc<TlsCertOptions>,
    /// When the run began, epoch milliseconds: where a Kafka read from `run-start` starts.
    pub(crate) started_ms: i64,
    /// Where this run's Kafka reads keep whole records, made by the first read and deleted
    /// with the run (record 124).
    pub(crate) spill: Option<SpillDir>,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}

/// What may outlive one run on a long-lived run thread (ADR-039): the runtime, the sandbox and
/// its module cache, and the keep-alive pool. Node keeps the same three for the life of the
/// process. The cookie jar and the gRPC channels stay per run, as `runSelection` makes them.
pub(crate) struct Warm {
    runtime: tokio::runtime::Runtime,
    sandbox: Sandbox,
    pool: ConnectionPool,
    pool_certs: Arc<TlsCertOptions>,
}

impl Warm {
    /// Must be made on the thread that runs the requests: the sandbox cannot move.
    pub(crate) fn new(tls_certs: &Arc<TlsCertOptions>) -> Result<Self, PremanError> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| PremanError::new(format!("the run could not start: {e}")))?;
        Ok(Self {
            runtime,
            sandbox: Sandbox::with_dynamic_source(Box::new(SharedFaker))?,
            pool: ConnectionPool::new(),
            pool_certs: Arc::clone(tls_certs),
        })
    }
}

impl Machine {
    /// Must be made on the thread that runs the requests: the sandbox cannot move.
    pub fn new(
        tls_certs: Arc<TlsCertOptions>,
        signal: Option<AbortSignal>,
    ) -> Result<Self, PremanError> {
        Ok(Self::with(Warm::new(&tls_certs)?, tls_certs, signal))
    }

    /// A run on what an earlier run left warm. The pool is keyed by origin alone, so a socket
    /// opened under other certificates is not offered to this run: the pool starts over.
    pub(crate) fn with(
        warm: Warm,
        tls_certs: Arc<TlsCertOptions>,
        signal: Option<AbortSignal>,
    ) -> Self {
        let (pool, pool_certs) = if *warm.pool_certs == *tls_certs {
            (warm.pool, warm.pool_certs)
        } else {
            (ConnectionPool::new(), Arc::clone(&tls_certs))
        };
        let jar = Arc::new(Mutex::new(CookieJar::new()));
        let http = Rc::new(HttpEngine::new(
            Arc::clone(&jar),
            tls_certs,
            signal,
            Box::new(SharedFaker),
        ));
        Self {
            runtime: warm.runtime,
            sandbox: warm.sandbox,
            pool,
            grpc: GrpcEngine::new(Arc::new(SharedChannels::default())),
            jar,
            http,
            pool_certs,
            started_ms: now_ms(),
            spill: None,
        }
    }

    /// Keeps reflected schemas in `reflections`, which outlives the run, rather than in the run's
    /// own cache (decision 19 of plan 037).
    pub(crate) fn reflecting(mut self, reflections: Option<&Arc<ReflectionCache>>) -> Self {
        if let Some(reflections) = reflections {
            self.grpc = self.grpc.with_reflections(Arc::clone(reflections));
        }
        self
    }

    /// What the next run on this thread may keep.
    pub(crate) fn into_warm(self) -> Warm {
        Warm {
            runtime: self.runtime,
            sandbox: self.sandbox,
            pool: self.pool,
            pool_certs: self.pool_certs,
        }
    }
}

/// What changes from one request of a run to the next.
pub struct RequestRun<'a> {
    pub entry: &'a RequestEntry,
    pub store: &'a mut VariableStore,
    pub iteration: u32,
    pub iteration_count: u32,
    pub save: bool,
}

/// `extractReturnCode`: the response's business status, if the message carries one.
pub fn extract_return_code(response: Option<&Value>) -> Option<String> {
    let Some(Value::Object(record)) = response else {
        return None;
    };
    RETURN_CODE_FIELDS
        .iter()
        .find_map(|field| match record.get(*field) {
            Some(Value::String(text)) => Some(text.clone()),
            Some(Value::Number(number)) => Some(preman_http::js::number_to_string(
                number.as_f64().unwrap_or(f64::NAN),
            )),
            _ => None,
        })
}

/// `isBusinessSuccess`: only an explicit `OK` (or its enum number) is a success; an absent or
/// `RETURN_CODE_UNSPECIFIED` value carries no meaning.
pub fn is_business_success(return_code: Option<&str>) -> bool {
    matches!(return_code, Some(RETURN_CODE_OK | RETURN_CODE_ONE))
}

/// `collection` is filled from the definition and never written back: only the environment
/// has a writeback.
pub fn new_store(
    options: &RunOptions<'_>,
    collection: IndexMap<String, String>,
    data: &IndexMap<String, String>,
) -> VariableStore {
    VariableStore::new()
        .with_scope(Scope::Globals, options.globals.clone())
        .with_scope(Scope::Collection, collection)
        .with_scope(Scope::Data, data.clone())
        .with_scope(
            Scope::Environment,
            options
                .environment
                .map(|environment| environment.values.clone())
                .unwrap_or_default(),
        )
        .with_scope(Scope::Local, options.local_vars.clone())
}

/// The collection variables a request's ancestors declare.
pub fn collection_variables(entry: &RequestEntry) -> IndexMap<String, String> {
    let ancestors: Vec<GroupDefinition> = entry
        .ancestors
        .iter()
        .map(|ancestor| GroupDefinition::clone(ancestor))
        .collect();
    collection_variables_of(&ancestors)
}

/// `Persisted`.
pub(crate) struct Persisted {
    pub(crate) saved_vars: IndexMap<String, String>,
    pub(crate) saved_to: Option<String>,
    pub(crate) unsaved_vars: IndexMap<String, String>,
}

/// `persist`: writes back the environment variables the scripts changed.
pub(crate) fn persist(
    save: bool,
    environment: Option<&EnvironmentEntry>,
    store: &VariableStore,
) -> Result<Persisted, PremanError> {
    let Some(environment) = environment.filter(|_| save && store.has_changes(Scope::Environment))
    else {
        return Ok(Persisted {
            saved_vars: IndexMap::new(),
            saved_to: None,
            unsaved_vars: store.changes(Scope::Environment),
        });
    };
    let saved_vars = store.changes(Scope::Environment);
    let updates: Vec<(String, String)> = saved_vars
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    save_environment_values(&environment.file_path, &updates)?;
    Ok(Persisted {
        saved_vars,
        saved_to: Some(environment.file_path.clone()),
        unsaved_vars: IndexMap::new(),
    })
}

fn script_of(value: &Yaml) -> Option<RequestScript> {
    let Yaml::Map(map) = value else {
        return None;
    };
    Some(RequestScript {
        script_type: map.get("type").and_then(Yaml::as_str)?.to_owned(),
        code: map.get("code").and_then(Yaml::as_str).map(str::to_owned),
    })
}

/// `request.scripts`, as the chain reads them.
pub(crate) fn request_scripts(request: &Yaml) -> Option<Vec<RequestScript>> {
    match field(request, "scripts") {
        Some(Yaml::Seq(scripts)) => Some(scripts.iter().filter_map(script_of).collect()),
        _ => None,
    }
}

/// `entry.ancestors`, as the chain reads them.
pub(crate) fn ancestor_scripts(entry: &RequestEntry) -> Vec<ScriptGroup> {
    entry
        .ancestors
        .iter()
        .map(|group| ScriptGroup {
            kind: group.kind,
            name: group.name.clone(),
            scripts: group.scripts.iter().filter_map(script_of).collect(),
        })
        .collect()
}

pub(crate) fn field<'a>(value: &'a Yaml, name: &str) -> Option<&'a Yaml> {
    match value {
        Yaml::Map(map) => map.get(name),
        _ => None,
    }
}

/// `groupProperties`: repeated keys gathered into one array.
pub(crate) fn group_properties<'a>(
    entries: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> IndexMap<String, HeaderValue> {
    let mut grouped: IndexMap<String, HeaderValue> = IndexMap::new();
    for (key, value) in entries {
        match grouped.get_mut(key) {
            None => {
                grouped.insert(key.to_owned(), HeaderValue::One(value.to_owned()));
            }
            Some(HeaderValue::Many(values)) => values.push(value.to_owned()),
            Some(existing @ HeaderValue::One(_)) => {
                let HeaderValue::One(first) =
                    std::mem::replace(existing, HeaderValue::Many(Vec::new()))
                else {
                    continue;
                };
                *existing = HeaderValue::Many(vec![first, value.to_owned()]);
            }
        }
    }
    grouped
}

/// `runRequest`: one request end to end. Request templates and auth are resolved before the
/// scripts, matching Postman's live `pm.request`.
pub fn run_request(
    machine: &mut Machine,
    options: &RunOptions<'_>,
    run: RequestRun<'_>,
) -> Result<RunOutcome, PremanError> {
    let events = request_events(
        options.sink.as_ref(),
        options.bodies.as_ref(),
        &options.workspace.root,
        run.entry,
    );
    // Announced before the file is even parsed, so a request that cannot be read still appears
    // in a live run list rather than silently never starting.
    if let Some(events) = &events {
        events.start(&run.entry.name, run.iteration);
    }

    let parsed = match options.draft {
        Some(document) => parse_request_document(document, run.entry),
        None => parse_request_file(run.entry),
    };
    let result = parsed.and_then(|parsed| match parsed.protocol {
        Protocol::Grpc => grpc::run_grpc_request(machine, options, run, &parsed.request, &events),
        Protocol::Http => http::run_http_request(machine, options, run, &parsed.request, &events),
        Protocol::Kafka => {
            kafka::run_kafka_request(machine, options, run, &parsed.request, &events)
        }
        Protocol::Sql => sql::run_sql_request(machine, options, run, &parsed.request, &events),
    });
    match result {
        Ok(outcome) => {
            if let Some(events) = &events {
                events.end(outcome.exit_code(), outcome.return_code());
            }
            Ok(outcome)
        }
        Err(error) => {
            // The error still propagates and the CLI prints it on the way out. A window has no
            // such exit path: without the failure event it would show an exit code and no reason.
            if let Some(events) = &events {
                events.build_failure(&error);
                events.end(Exit::Cli, None);
            }
            Err(error)
        }
    }
}

/// `GroupRunOptions`, less what [`RunOptions`] already says.
pub struct GroupRun<'a> {
    /// Requests to run, in order.
    pub entries: &'a [RequestEntry],
    /// Collection or folder path, for reporting.
    pub group_path: &'a str,
    /// Stop after the first request that does not fully succeed.
    pub bail: bool,
    pub iteration_count: u32,
    pub data: &'a [IndexMap<String, String>],
    pub delay_request_ms: u64,
    /// Whole-run budget. Zero means unbounded.
    pub run_timeout_ms: u64,
}

fn run_budget_exhausted(run_timeout_ms: u64, started: Instant) -> bool {
    run_timeout_ms != NO_RUN_BUDGET && started.elapsed() >= Duration::from_millis(run_timeout_ms)
}

fn cancelled(signal: Option<&AbortSignal>) -> bool {
    signal.is_some_and(AbortSignal::aborted)
}

/// `rowFor`: the iteration's data row, cycling when there are fewer rows than iterations.
fn row_for(rows: &[IndexMap<String, String>], iteration: u32) -> Option<&IndexMap<String, String>> {
    if rows.is_empty() {
        return None;
    }
    rows.get(usize::try_from(iteration).unwrap_or(usize::MAX) % rows.len())
}

/// `replaceData`: the transient data layer replaced without disturbing the shared scopes.
fn replace_data(store: &mut VariableStore, data: Option<&IndexMap<String, String>>) {
    for key in store.snapshot(Scope::Data).keys() {
        store.unset(Scope::Data, key);
    }
    for (key, value) in data.into_iter().flatten() {
        store.set(Scope::Data, key, value.clone());
    }
}

/// Why the loop stopped, if it did.
fn stop_reason(
    group: &GroupRun<'_>,
    options: &RunOptions<'_>,
    started: Instant,
) -> Option<BailReason> {
    if cancelled(options.signal.as_ref()) {
        Some(BailReason::Cancelled)
    } else if run_budget_exhausted(group.run_timeout_ms, started) {
        Some(BailReason::Timeout)
    } else {
        None
    }
}

fn emit_run_event(options: &RunOptions<'_>, event: impl FnOnce(String) -> RunEvent) {
    if let Some(sink) = &options.sink {
        sink.emit(event(sink.run_id().to_owned()));
    }
}

/// `runGroup`: every request of a collection or folder, in Postman `order`. All share one
/// variable store and one cookie jar, so a value or a session cookie one request produced is
/// visible to the later ones; the environment writeback is deferred to the end so the file is
/// rewritten once.
pub fn run_group(
    machine: &mut Machine,
    options: &RunOptions<'_>,
    group: &GroupRun<'_>,
) -> Result<GroupRunOutcome, PremanError> {
    let Some(first) = group.entries.first() else {
        return Err(PremanError::new(format!(
            "\"{}\" contains no requests",
            group.group_path
        )));
    };
    let total =
        u64::try_from(group.entries.len()).unwrap_or(u64::MAX) * u64::from(group.iteration_count);
    emit_run_event(options, |run_id| RunEvent::RunStart { run_id, total });

    // Every entry of a group run sits in the same collection, so the first one's is everyone's.
    let mut store = new_store(options, collection_variables(first), &IndexMap::new());
    let started = Instant::now();
    let mut items: Vec<GroupRunItem> = Vec::new();
    let mut bail_reason = None;
    let mut iterations = 0;
    let mut attempted_request = false;

    'iterations: for iteration in FIRST_ITERATION..group.iteration_count {
        iterations += 1;
        let data = row_for(group.data, iteration);
        replace_data(&mut store, data);

        for entry in group.entries {
            // The request already on the wire is aborted by the signal itself; this is what
            // stops the run entering the next one.
            if let Some(reason) = stop_reason(group, options, started) {
                bail_reason = Some(reason);
                break 'iterations;
            }

            let unsupported = (!RUNNABLE_KINDS.contains(&entry.kind.as_str()))
                .then(|| format!("{} is not supported yet", entry.kind));
            if let Some(message) = unsupported {
                items.push(GroupRunItem {
                    entry: entry.clone(),
                    iteration,
                    status: ItemStatus::Skipped,
                    outcome: None,
                    error: Some(ErrorInfo {
                        message,
                        details: Vec::new(),
                    }),
                });
                // A skipped request never reaches `run_request`, so its row is opened and
                // closed here; otherwise the live list would miss an entry the report has.
                let skipped = request_events(
                    options.sink.as_ref(),
                    options.bodies.as_ref(),
                    &options.workspace.root,
                    entry,
                );
                if let Some(skipped) = skipped {
                    skipped.start(&entry.name, iteration);
                    skipped.end(Exit::Ok, None);
                }
                continue;
            }

            if attempted_request && group.delay_request_ms > 0 {
                std::thread::sleep(Duration::from_millis(group.delay_request_ms));
            }
            // Re-checked after the delay: waiting out a long `--delay-request` before honouring
            // a cancel is the same lie as not honouring it at all.
            if let Some(reason) = stop_reason(group, options, started) {
                bail_reason = Some(reason);
                break 'iterations;
            }
            attempted_request = true;

            let run = RequestRun {
                entry,
                store: &mut store,
                iteration,
                iteration_count: group.iteration_count,
                save: false,
            };
            match run_request(machine, options, run) {
                Ok(outcome) => items.push(GroupRunItem {
                    entry: entry.clone(),
                    iteration,
                    status: ItemStatus::of(&outcome),
                    outcome: Some(outcome),
                    error: None,
                }),
                Err(error) => {
                    items.push(GroupRunItem {
                        entry: entry.clone(),
                        iteration,
                        status: ItemStatus::Error,
                        outcome: None,
                        error: Some(ErrorInfo::of(&error)),
                    });
                    if error.aborts_group {
                        // Checked before the bail flag so the reason names the real culprit.
                        bail_reason = Some(BailReason::InheritedScript);
                        break 'iterations;
                    }
                }
            }

            let status = items.last().map_or(ItemStatus::Ok, |item| item.status);
            if group.bail && status != ItemStatus::Ok {
                bail_reason = Some(BailReason::BailFlag);
                break 'iterations;
            }
        }
    }

    let persisted = persist(options.save, options.environment, &store)?;
    let item_exit = aggregate_exit(&items);
    let exit_code = if bail_reason == Some(BailReason::Timeout) && item_exit != Exit::Cli {
        Exit::Transport
    } else {
        item_exit
    };
    emit_run_event(options, |run_id| RunEvent::RunEnd {
        run_id,
        exit_code: wire_exit(exit_code),
    });

    Ok(GroupRunOutcome {
        group_path: group.group_path.to_owned(),
        tests: aggregate_tests(&items),
        items,
        bailed: bail_reason.is_some(),
        bail_reason,
        iterations,
        saved_vars: persisted.saved_vars,
        saved_to: persisted.saved_to,
        duration_ms: started.elapsed().as_secs_f64() * 1000.0,
        exit_code,
    })
}

pub(crate) const SINGLE: u32 = SINGLE_ITERATION;
