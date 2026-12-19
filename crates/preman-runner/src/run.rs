//! `api/run.ts`: resolve what to run, run it, and hand back outcomes plus warnings. Nothing here
//! knows whether a human, a file or a window is on the other end.

use std::sync::{Arc, Mutex, mpsc};

use crate::wire::{KafkaTopic, RunEvent};
use indexmap::IndexMap;
use preman_api::protos::{
    MessageShape, MessageTemplate, ProtoMethod, reflected_methods, reflected_shape,
    reflected_skeleton,
};
use preman_api::select::{FAIL_ON_AMBIGUITY, SelectionPort};
use preman_api::selection::{
    CLI_CERT_LABEL, CONFIG_CERT_LABEL, EnvironmentChoice, NO_ENVIRONMENT_WARNING,
    select_environment, select_target,
};
use preman_errors::{Exit, PremanError};
use preman_grpc::client::{SharedChannels, StreamDeadline};
use preman_grpc::engine::GrpcEngine;
use preman_grpc::reflection::{ReflectError, ReflectOptions, ReflectionCache};
use preman_grpc::schema::split_method_path;
use preman_grpc::target::GrpcTarget;
use preman_http::headers::KeyValue;
use preman_http::transport::AbortSignal;
use preman_protobuf::Schema;
use preman_tls::certs::{TlsCertInput, TlsCertLayer, TlsCertOptions, resolve_tls_certs};
use preman_workspace::collections::{RunTarget, entry_at, list_requests};
use preman_workspace::discover::{Workspace, load_preman_config, require_workspace};
use preman_workspace::environments::{EnvironmentEntry, load_globals};
use preman_workspace::files::FileReader;
use preman_workspace::request_file::{Protocol, parse_request_document, parse_request_file};
use preman_workspace::resources::{Resources, load_resources_file};
use serde_json::Value;

use crate::bodies::BodyStore;
use crate::emit::wire_exit;
use crate::events::RunEventSink;
use crate::grpc_stream::StreamPort;
use crate::outcome::{GroupRunOutcome, RunOutcome};
use crate::runner::{
    GroupRun, Machine, RequestRun, RunOptions, SINGLE, Warm, collection_variables, new_store,
    run_group, run_request,
};
use crate::schema_override::{SchemaOverride, resolve_schema_override};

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
    /// `--proto`: read this `.proto` for every gRPC request instead of its `schema.location`.
    /// Relative to `cert_base_dir`, then to each import path. Nothing is written back.
    pub proto: Option<String>,
    /// `--import-path`: searched for imports before the derived roots. Relative to
    /// `cert_base_dir`.
    pub import_paths: Vec<String>,
    /// `--reflect`: ask each gRPC call's server for its schema instead of reading the request's.
    /// Nothing is written back (decision 18 of plan 037; record 006).
    pub reflect: bool,
    /// Stop a collection run at the first request that does not fully succeed.
    pub bail: bool,
    pub working_dir: Option<String>,
    pub insecure_file_read: bool,
    /// Expose `eval` to scripts. Also settable per workspace via `.postman/preman.yaml`.
    pub safe_eval: bool,
    /// Run this document instead of the request's file, which is neither read nor written.
    pub draft: Option<RunDraft>,
    /// What `timeout_ms` bounds on a streaming gRPC call (decision 8 of plan 037).
    pub stream_deadline: StreamDeadline,
    /// What becomes of a SQL request's write once it ran (record 131).
    pub sql_writes: SqlWrites,
}

/// What a SQL request with `settings.mutationsEnabled` does with the transaction its statement
/// ran in. A request without it is read-only whatever this says (record 131).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SqlWrites {
    /// Rolled back once the statement and the scripts ran: the command line without `--commit`.
    #[default]
    RollBack,
    /// Committed: `--commit`.
    Commit,
    /// Held open for the window's Commit or Roll back, rolled back by itself after 60 s.
    Hold,
    /// Refused before it reaches the server, as a read-only request is: an agent over MCP.
    Refuse,
}

/// A request's document held outside its file: an agent's draft the app keeps until the user
/// saves it (record 100).
#[derive(Debug, Clone)]
pub struct RunDraft {
    pub document: preman_yaml::Value,
    /// Where the request would be written. Set, it places a request no file holds yet and the
    /// selector is not consulted; unset, the selector names the request the draft stands in for.
    pub file_path: Option<String>,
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
    /// Keeps a client or bidi stream open for messages sent by hand: the window's Send passes
    /// one, and nothing else does (decision 13).
    pub streams: Option<Arc<dyn StreamPort>>,
    /// Where reflected schemas are kept beyond the run: the window's engine keeps one per process
    /// (decision 19). Without it each run asks the server afresh.
    pub reflections: Option<Arc<ReflectionCache>>,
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
        let spawned = run_thread()
            .spawn_scoped(scope, work)
            .map_err(could_not_start)?;
        spawned.join().unwrap_or_else(|_| Err(stopped()))
    })
}

fn run_thread() -> std::thread::Builder {
    std::thread::Builder::new()
        .name(RUN_THREAD_NAME.to_owned())
        .stack_size(RUN_STACK_BYTES)
}

fn could_not_start(error: std::io::Error) -> PremanError {
    PremanError::new(format!("the run could not start: {error}"))
}

fn stopped() -> PremanError {
    PremanError::new("the run stopped unexpectedly")
}

/// Everything `run_selection` resolves before a request runs, owned, so it can be handed to a
/// run thread that outlives the call.
struct Prepared {
    ws: Workspace,
    resources: Resources,
    files: FileReader,
    environment: Option<EnvironmentEntry>,
    globals: IndexMap<String, String>,
    vars: IndexMap<String, String>,
    url: Option<String>,
    tls: Option<bool>,
    tls_certs: Arc<TlsCertOptions>,
    timeout_ms: u64,
    stream_deadline: StreamDeadline,
    script_timeout_ms: u64,
    safe_eval: bool,
    prefer_descriptor: bool,
    schema_override: SchemaOverride,
    save: bool,
    sink: Option<Arc<dyn RunEventSink>>,
    bodies: Option<Arc<Mutex<BodyStore>>>,
    signal: Option<AbortSignal>,
    streams: Option<Arc<dyn StreamPort>>,
    reflections: Option<Arc<ReflectionCache>>,
    sql_writes: SqlWrites,
    target: RunTarget,
    rows: Vec<IndexMap<String, String>>,
    iteration_count: Option<u32>,
    bail: bool,
    delay_request_ms: u64,
    run_timeout_ms: u64,
    warnings: Vec<String>,
    draft: Option<preman_yaml::Value>,
}

impl Prepared {
    fn options(&self) -> RunOptions<'_> {
        RunOptions {
            workspace: &self.ws,
            resources: &self.resources,
            environment: self.environment.as_ref(),
            globals: &self.globals,
            local_vars: &self.vars,
            url_override: self.url.as_deref(),
            tls_override: self.tls,
            tls_certs: Arc::clone(&self.tls_certs),
            files: &self.files,
            timeout_ms: self.timeout_ms,
            stream_deadline: self.stream_deadline,
            script_timeout_ms: self.script_timeout_ms,
            safe_eval: self.safe_eval,
            prefer_descriptor: self.prefer_descriptor,
            schema_override: &self.schema_override,
            save: self.save,
            sink: self.sink.clone(),
            bodies: self.bodies.clone(),
            signal: self.signal.clone(),
            draft: self.draft.as_ref(),
            streams: self.streams.clone(),
            sql_writes: self.sql_writes,
        }
    }
}

/// The caller's half of `runSelection`: read the workspace and settle what runs, against which
/// environment, before any thread is involved. Every error here is one nothing was emitted for.
fn prepare(args: &RunSelectionArgs, ports: RunPorts<'_>) -> Result<Prepared, PremanError> {
    let port = ports.select.unwrap_or(&FAIL_ON_AMBIGUITY);
    let schema_override = resolve_schema_override(
        args.proto.as_deref(),
        &args.import_paths,
        args.prefer_descriptor,
        args.reflect,
        &args.cert_base_dir,
    )?;
    let ws = require_workspace(&args.dir)?;
    let files = FileReader::new(
        args.working_dir.as_deref().unwrap_or(&ws.root),
        args.insecure_file_read,
    )?;
    // `preman.yaml` is read below, after the selection, so its include dirs join there: a file
    // that does not parse must not hide a selector that matches nothing.
    let mut resources = load_resources_file(&ws)?;
    let requests = list_requests(&ws)?;
    let rows = match &args.iteration_data {
        Some(path) => Some(rows_of(&preman_data::load(path)?)),
        None => None,
    };

    let target = match &args.draft {
        Some(RunDraft {
            document,
            file_path: Some(file_path),
        }) => RunTarget::Request(entry_at(&ws, file_path, document)?),
        _ => select_target(&requests, args.selector.as_deref(), port)?,
    };
    if let (Some(_), RunTarget::Group(group)) = (&args.draft, &target) {
        return Err(PremanError::new(format!(
            "a draft stands in for one request; \"{}\" is a folder",
            group.path
        ))
        .with_details(["send the request the draft belongs to"]));
    }
    let environment = select_environment(&ws, &args.env, port)?;
    let mut warnings: Vec<String> = match environment {
        None => vec![NO_ENVIRONMENT_WARNING.to_owned()],
        Some(_) => Vec::new(),
    };

    // Highest precedence first: an explicit flag always beats the workspace file.
    let config = load_preman_config(&ws)?;
    resources.declare_include_dirs(&ws)?;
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
    let rows = rows.unwrap_or_default();

    if let RunTarget::Request(entry) = &target
        && (args.iteration_count.unwrap_or(SINGLE) > SINGLE || rows.len() > 1)
    {
        return Err(PremanError::new(format!(
            "iterations require a collection or folder; \"{}\" is a single request",
            entry.path
        ))
        .with_details(["run its parent collection or folder instead"]));
    }

    Ok(Prepared {
        // The flag forces it on; the workspace config opts a checked-out repo in once.
        safe_eval: args.safe_eval || config.as_ref().is_some_and(|config| config.safe_eval),
        ws,
        resources,
        files,
        environment,
        globals,
        vars: args.vars.clone(),
        url: args.url.clone(),
        tls: args.tls,
        tls_certs: Arc::new(tls_certs),
        timeout_ms: args.timeout_ms,
        stream_deadline: args.stream_deadline,
        script_timeout_ms: args.script_timeout_ms,
        prefer_descriptor: args.prefer_descriptor,
        schema_override,
        save: args.save,
        sink: ports.sink,
        bodies: ports.bodies,
        signal: ports.signal,
        streams: ports.streams,
        reflections: ports.reflections,
        sql_writes: args.sql_writes,
        target,
        rows,
        iteration_count: args.iteration_count,
        bail: args.bail,
        delay_request_ms: args.delay_request_ms,
        run_timeout_ms: args.run_timeout_ms,
        warnings,
        draft: args.draft.as_ref().map(|draft| draft.document.clone()),
    })
}

/// The run thread's half: run what `prepare` settled on `machine`, or report why there is none.
fn execute(
    prepared: &Prepared,
    machine: Result<&mut Machine, PremanError>,
) -> Result<RunSelectionResult, PremanError> {
    let options = prepared.options();
    let warnings = prepared.warnings.clone();
    match &prepared.target {
        RunTarget::Group(group) => {
            let outcome = run_group(
                machine?,
                &options,
                &GroupRun {
                    entries: &group.requests,
                    group_path: &group.path,
                    bail: prepared.bail,
                    iteration_count: resolve_iterations(
                        prepared.iteration_count,
                        prepared.rows.len(),
                    ),
                    data: &prepared.rows,
                    delay_request_ms: prepared.delay_request_ms,
                    run_timeout_ms: prepared.run_timeout_ms,
                },
            )?;
            Ok(RunSelectionResult {
                exit_code: outcome.exit_code,
                outcome: None,
                group: Some(outcome),
                warnings,
            })
        }
        RunTarget::Request(entry) => {
            // `run_group` owns the run boundary for a group; a lone request has no group to own
            // it, so the seam that decided to run one emits it.
            emit(&options, |run_id| RunEvent::RunStart {
                run_id,
                total: SINGLE_REQUEST_TOTAL,
            });
            let result = machine.and_then(|machine| {
                let mut store = new_store(
                    &options,
                    collection_variables(entry),
                    prepared.rows.first().unwrap_or(&IndexMap::new()),
                );
                run_request(
                    machine,
                    &options,
                    RequestRun {
                        entry,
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
    let prepared = prepare(args, ports)?;
    on_run_thread(|| {
        let mut machine = Machine::new(Arc::clone(&prepared.tls_certs), prepared.signal.clone())
            .map(|machine| machine.reflecting(prepared.reflections.as_ref()));
        execute(&prepared, machine.as_mut().map_err(|error| error.clone()))
    })
}

/// The topics of the cluster the selected Kafka request names, for the window's topic picker: the
/// request as `args` selects it, draft included, against the environment it would run with.
pub fn kafka_topics(
    args: &RunSelectionArgs,
    signal: Option<AbortSignal>,
) -> Result<Vec<KafkaTopic>, PremanError> {
    let prepared = prepare(
        args,
        RunPorts {
            signal,
            ..RunPorts::default()
        },
    )?;
    let RunTarget::Request(entry) = &prepared.target else {
        return Err(PremanError::new(
            "select one Kafka request to list its topics",
        ));
    };
    let options = prepared.options();
    let store = new_store(&options, collection_variables(entry), &IndexMap::new());
    let parsed = match options.draft {
        Some(document) => parse_request_document(document, entry),
        None => parse_request_file(entry),
    }?;
    if parsed.protocol != Protocol::Kafka {
        return Err(PremanError::new(format!(
            "\"{}\" is not a Kafka request",
            entry.name
        )));
    }
    crate::kafka::list_topics(&options, entry, &parsed.request, &store)
}

/// What a gRPC request's server reflects, for the window's method picker: where it was asked,
/// and the methods of every service it serves, or why it did not answer.
#[derive(Debug)]
pub struct ServerReflection {
    pub authority: String,
    pub methods: Result<Vec<ProtoMethod>, PremanError>,
}

/// A reflection question for the request `args` selects, settled before anything is asked.
struct ReflectionAsk {
    target: GrpcTarget,
    metadata: Vec<KeyValue>,
    method_path: String,
    timeout_ms: u64,
    tls_certs: Arc<TlsCertOptions>,
    signal: Option<AbortSignal>,
    engine: GrpcEngine,
}

impl ReflectionAsk {
    fn new(
        args: &RunSelectionArgs,
        reflections: &Arc<ReflectionCache>,
        signal: Option<AbortSignal>,
    ) -> Result<Self, PremanError> {
        let prepared = prepare(
            args,
            RunPorts {
                signal,
                ..RunPorts::default()
            },
        )?;
        let RunTarget::Request(entry) = &prepared.target else {
            return Err(PremanError::new(
                "select one gRPC request to ask its server",
            ));
        };
        let options = prepared.options();
        let store = new_store(&options, collection_variables(entry), &IndexMap::new());
        let parsed = match options.draft {
            Some(document) => parse_request_document(document, entry),
            None => parse_request_file(entry),
        }?;
        if parsed.protocol != Protocol::Grpc {
            return Err(PremanError::new(format!(
                "\"{}\" is not a gRPC request",
                entry.name
            )));
        }
        let (target, metadata, method_path) =
            crate::grpc::reflection_target(&options, entry, &parsed.request, &store)?;
        Ok(Self {
            target,
            metadata,
            method_path,
            timeout_ms: prepared.timeout_ms,
            tls_certs: Arc::clone(&prepared.tls_certs),
            signal: prepared.signal.clone(),
            engine: GrpcEngine::new(Arc::new(SharedChannels::default()))
                .with_reflections(Arc::clone(reflections)),
        })
    }

    fn options(&self) -> ReflectOptions<'_> {
        ReflectOptions {
            authority: &self.target.authority,
            tls: self.target.tls,
            metadata: &self.metadata,
            timeout_ms: self.timeout_ms,
            tls_certs: &self.tls_certs,
            signal: self.signal.as_ref(),
        }
    }

    /// The reflected schema of the request's own service.
    fn schema(&self) -> Result<Schema, PremanError> {
        let (service, _) = split_method_path(&self.method_path)?;
        let schema = reflection_runtime()?
            .block_on(self.engine.reflect(self.options(), &service))
            .map_err(PremanError::from)?;
        Ok(Schema::clone(&schema))
    }
}

fn reflection_runtime() -> Result<tokio::runtime::Runtime, PremanError> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| PremanError::new(format!("the reflection could not start: {e}")))
}

/// Every method the selected gRPC request's server reflects, asked with the request's target,
/// metadata and auth as Send resolves them (no script runs) and kept in `reflections`. `fresh`
/// forgets what that server answered before, so it is asked again. An error is the request's
/// own; the server's failure is in [`ServerReflection::methods`].
pub fn reflect_methods(
    args: &RunSelectionArgs,
    reflections: &Arc<ReflectionCache>,
    fresh: bool,
    signal: Option<AbortSignal>,
) -> Result<ServerReflection, PremanError> {
    let ask = ReflectionAsk::new(args, reflections, signal)?;
    if fresh {
        ask.engine.forget_reflection(&ask.target.authority);
    }
    let methods = reflection_runtime()?
        .block_on(async {
            let services = ask.engine.served(ask.options()).await?;
            let mut methods = Vec::new();
            for service in services.iter() {
                let schema = ask.engine.reflect(ask.options(), service).await?;
                methods.extend(reflected_methods(&schema, service));
            }
            Ok::<_, ReflectError>(methods)
        })
        .map_err(PremanError::from);
    Ok(ServerReflection {
        authority: ask.target.authority,
        methods,
    })
}

/// The input message of the selected request's method, from the schema its server reflects.
pub fn reflected_message_shape(
    args: &RunSelectionArgs,
    reflections: &Arc<ReflectionCache>,
    signal: Option<AbortSignal>,
) -> Result<MessageShape, PremanError> {
    let ask = ReflectionAsk::new(args, reflections, signal)?;
    reflected_shape(ask.schema()?, &ask.method_path)
}

/// The selected request's message template, from the schema its server reflects.
pub fn reflected_message_skeleton<S: AsRef<str>>(
    args: &RunSelectionArgs,
    reflections: &Arc<ReflectionCache>,
    tokens: &[S],
    signal: Option<AbortSignal>,
) -> Result<MessageTemplate, PremanError> {
    let ask = ReflectionAsk::new(args, reflections, signal)?;
    reflected_skeleton(ask.schema()?, &ask.method_path, tokens)
}

/// A job for a warm thread: it is handed what the last run left, and leaves the same for the next.
type Job = Box<dyn FnOnce(&mut Option<Warm>) + Send>;

/// A run thread between runs, waiting for the next one.
struct Worker {
    jobs: mpsc::Sender<Job>,
}

impl Worker {
    fn spawn() -> Result<Self, PremanError> {
        let (jobs, inbox) = mpsc::channel::<Job>();
        run_thread()
            .spawn(move || {
                let mut warm = None;
                while let Ok(job) = inbox.recv() {
                    job(&mut warm);
                }
            })
            .map_err(could_not_start)?;
        Ok(Self { jobs })
    }
}

/// `run_selection` for a front end that runs many times in one process: the desktop engine
/// keeps one per workspace (ADR-039). A run's thread keeps its runtime, sandbox and keep-alive
/// pool for the next run, as Node keeps its module cache and agent; the cookie jar and the gRPC
/// channels are still the run's own.
///
/// Runs may overlap — a stream left open while another request is sent — so one warm thread is
/// kept: a run that finds it busy gets a cold thread of its own, which exits afterwards unless
/// the warm one has gone.
#[derive(Default)]
pub struct RunThread {
    idle: Mutex<Option<Worker>>,
}

impl RunThread {
    pub fn new() -> Self {
        Self::default()
    }

    /// As [`run_selection`], on the warm thread when it is free.
    pub fn run_selection(
        &self,
        args: &RunSelectionArgs,
        ports: RunPorts<'_>,
    ) -> Result<RunSelectionResult, PremanError> {
        let prepared = prepare(args, ports)?;
        let worker = match self.take() {
            Some(worker) => worker,
            None => Worker::spawn()?,
        };
        let (reply, answer) = mpsc::sync_channel(1);
        let job: Job = Box::new(move |warm| {
            let _ = reply.send(execute_warm(&prepared, warm));
        });
        // A thread that panicked during an earlier run has gone with its warm state; neither
        // `send` nor `recv` succeeds then, and the worker is not kept.
        if worker.jobs.send(job).is_err() {
            return Err(stopped());
        }
        let result = answer.recv().map_err(|_| stopped())?;
        self.park(worker);
        result
    }

    fn take(&self) -> Option<Worker> {
        self.idle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }

    fn park(&self, worker: Worker) {
        let mut idle = self
            .idle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if idle.is_none() {
            *idle = Some(worker);
        }
    }
}

fn execute_warm(
    prepared: &Prepared,
    slot: &mut Option<Warm>,
) -> Result<RunSelectionResult, PremanError> {
    let warm = match slot.take() {
        Some(warm) => warm,
        None => match Warm::new(&prepared.tls_certs) {
            Ok(warm) => warm,
            Err(error) => return execute(prepared, Err(error)),
        },
    };
    let mut machine = Machine::with(
        warm,
        Arc::clone(&prepared.tls_certs),
        prepared.signal.clone(),
    )
    .reflecting(prepared.reflections.as_ref());
    let result = execute(prepared, Ok(&mut machine));
    *slot = Some(machine.into_warm());
    result
}

fn emit(options: &RunOptions<'_>, event: impl FnOnce(String) -> RunEvent) {
    if let Some(sink) = &options.sink {
        sink.emit(event(sink.run_id().to_owned()));
    }
}
