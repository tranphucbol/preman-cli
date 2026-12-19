//! The real engine's [`Runner`] (ADR-039): `preman-runner` behind the run seam, as Electron's
//! `host.ts` `startRun` calls `runSelection`.
//!
//! One [`RunThread`] per workspace keeps the run thread warm between sends. The seam has already
//! named the run; this turns the page's `RunArgs` into the selection Electron builds, and the
//! window's answer to an ambiguity into an error that says where to choose.

use std::sync::Arc;

use preman_api::PremanError;
use preman_api::catalog::{Catalog, NodeKind};
use preman_api::host::EngineHost;
use preman_api::selection::EnvironmentChoice;
use preman_runner::{
    FAIL_ON_AMBIGUITY, ReflectionCache, RunDraft, RunPorts, RunSelectionArgs, RunSelectionResult, RunThread,
    SelectionPort, ServerReflection, SqlWrites,
};
use preman_workspace::collections::RunTarget;
use preman_workspace::environments::EnvironmentEntry;
use preman_workspace::path;
use protocol::{
    EngineError, KafkaTopic, MessageShape, MethodChoice, MethodChoices, ReflectionSource, RequestDraft, RunArgs,
    SchemaFailure,
};

use crate::live::engine_error;
use crate::protos::{convert, draft_document, reflects, skeleton_tokens};
use crate::reports::Reports;
use crate::runs::{Run, Runner};

const DEFAULT_REQUEST_TIMEOUT_MS: u64 = 600_000;
const DEFAULT_SCRIPT_TIMEOUT_MS: u64 = 5_000;
/// No bound on the run as a whole: the page has a Cancel button.
const DEFAULT_RUN_TIMEOUT_MS: u64 = 0;
const NO_DELAY_MS: u64 = 0;
const SELECTOR_SEPARATOR: &str = "/";
const RUN_WARNING_LABEL: &str = "preman: run warning: ";

/// Runs a selection of the workspace `host` has open.
pub struct LiveRunner {
    host: Arc<EngineHost>,
    thread: RunThread,
    reports: Arc<Reports>,
    /// What the workspace's servers answered reflection, for every send and every picker of this
    /// engine process (D19): asked once, again only when the window asks it to.
    reflections: Arc<ReflectionCache>,
}

impl LiveRunner {
    pub fn new(host: Arc<EngineHost>, reports: Arc<Reports>) -> Self {
        Self {
            host,
            thread: RunThread::new(),
            reports,
            reflections: Arc::default(),
        }
    }

    fn selection(&self, args: &RunArgs) -> Result<RunSelectionArgs, PremanError> {
        let root = self.host.root().to_owned();
        let catalog = self.host.shared_catalog()?;
        let document = args.draft.as_ref().map(draft_document).transpose()?;
        let known = catalog.nodes.iter().any(|node| node.id == args.node_id);
        // A draft no file holds yet runs where it would be saved; any other draft stands in for
        // the request the selector finds.
        let (selector, draft) = match document {
            Some(document) if !known => (
                None,
                Some(RunDraft {
                    document,
                    file_path: Some(path::join(&[&root, &args.node_id])),
                }),
            ),
            document => (
                Some(selector_for(&catalog, &args.node_id)?),
                document.map(|document| RunDraft {
                    document,
                    file_path: None,
                }),
            ),
        };
        Ok(RunSelectionArgs {
            dir: root.clone(),
            selector,
            draft,
            env: environment(args.environment.as_ref()),
            cert_base_dir: root.clone(),
            timeout_ms: args.timeout_ms.map_or(DEFAULT_REQUEST_TIMEOUT_MS, millis),
            run_timeout_ms: DEFAULT_RUN_TIMEOUT_MS,
            script_timeout_ms: DEFAULT_SCRIPT_TIMEOUT_MS,
            iteration_count: args
                .iteration_count
                .map(|count| u32::try_from(count).unwrap_or(u32::MAX)),
            iteration_data: args.iteration_data.clone(),
            delay_request_ms: args.delay_request_ms.map_or(NO_DELAY_MS, millis),
            save: true,
            bail: args.bail.unwrap_or(false),
            working_dir: Some(root),
            // Only the editor's Send can show Commit and Roll back, so only it holds a write open.
            sql_writes: if args.read_only {
                SqlWrites::Refuse
            } else if args.interactive {
                SqlWrites::Hold
            } else {
                SqlWrites::RollBack
            },
            ..RunSelectionArgs::default()
        })
    }

    /// The topics the brokers of the Kafka request `args` names hold, as Send would reach them.
    pub fn kafka_topics(&self, args: &RunArgs) -> Result<Vec<KafkaTopic>, EngineError> {
        let selection = self.selection(args).map_err(engine_error)?;
        preman_runner::kafka_topics(&selection, None).map_err(engine_error)
    }

    /// The methods the server of the reflected request `args` names serves, grouped under its
    /// authority. A server that will not answer is the answer's failure, not this call's: the
    /// picker shows it in its own row.
    pub fn reflect_methods(&self, args: &RunArgs, fresh: bool) -> Result<MethodChoices, EngineError> {
        let selection = self.selection(args).map_err(engine_error)?;
        let reflection =
            preman_runner::reflect_methods(&selection, &self.reflections, fresh, None).map_err(engine_error)?;
        Ok(reflected_choices(reflection))
    }

    /// The reflected request's input message as the message editor's list walks it.
    pub fn reflected_shape(
        &self,
        node_id: &str,
        draft: Option<&RequestDraft>,
        environment: Option<&str>,
    ) -> Result<MessageShape, EngineError> {
        let selection = self
            .selection(&shape_args(node_id, draft, environment))
            .map_err(engine_error)?;
        preman_runner::reflected_message_shape(&selection, &self.reflections, None)
            .and_then(|shape| convert(&shape))
            .map_err(engine_error)
    }

    /// Generate's example for the reflected request, from the schema its server answered.
    pub fn reflected_skeleton(
        &self,
        node_id: &str,
        draft: Option<&RequestDraft>,
        environment: Option<&str>,
    ) -> Result<String, EngineError> {
        let tokens = skeleton_tokens(&self.host, environment, Some(node_id)).map_err(engine_error)?;
        let selection = self
            .selection(&shape_args(node_id, draft, environment))
            .map_err(engine_error)?;
        let template = preman_runner::reflected_message_skeleton(&selection, &self.reflections, &tokens, None)
            .map_err(engine_error)?;
        for warning in &template.warnings {
            eprintln!("{RUN_WARNING_LABEL}{warning}");
        }
        Ok(template.text)
    }

    /// The request the editor has uses server reflection.
    pub fn reflects(&self, node_id: &str, draft: Option<&RequestDraft>) -> bool {
        reflects(&self.host, node_id, draft)
    }
}

/// A shape or a skeleton asks with the toolbar's environment, flattened: none chosen lets the
/// selection pick the workspace's only one, as Send would.
fn shape_args(node_id: &str, draft: Option<&RequestDraft>, environment: Option<&str>) -> RunArgs {
    let mut args = RunArgs::new(node_id);
    args.draft = draft.cloned();
    args.environment = environment.map(|name| Some(name.to_owned()));
    args
}

/// The server's methods as the picker lists a proto's, the authority standing for the proto.
fn reflected_choices(reflection: ServerReflection) -> MethodChoices {
    let ServerReflection { authority, methods } = reflection;
    let (methods, failure) = match methods {
        Ok(methods) => (methods, None),
        Err(error) => (
            Vec::new(),
            Some(SchemaFailure {
                message: error.message,
                details: error.details,
                location: None,
                suggestion: None,
            }),
        ),
    };
    MethodChoices {
        methods: methods
            .into_iter()
            .map(|method| MethodChoice {
                method_path: method.method_path,
                service_name: method.service_name,
                method_name: method.method_name,
                spec: String::new(),
                spec_label: authority.clone(),
                request_type: method.request_type,
                response_type: method.response_type,
                streaming: method.streaming,
                request_stream: method.request_stream,
                response_stream: method.response_stream,
                schema_location: None,
                undeclared: false,
            })
            .collect(),
        warnings: Vec::new(),
        protos: Vec::new(),
        reflection: Some(ReflectionSource { authority, failure }),
    }
}

impl Runner for LiveRunner {
    fn run(&self, run: &Run) -> Result<Vec<String>, EngineError> {
        let selection = self.selection(run.args()).map_err(engine_error)?;
        let ports = RunPorts {
            select: Some(&WindowSelection),
            sink: Some(run.sink()),
            bodies: Some(run.bodies()),
            signal: Some(run.signal()),
            streams: run.streams(),
            reflections: Some(Arc::clone(&self.reflections)),
        };
        let result = self.thread.run_selection(&selection, ports).map_err(engine_error)?;
        let warnings = run_warnings(&result);
        for warning in &warnings {
            eprintln!("{RUN_WARNING_LABEL}{warning}");
        }
        self.reports.remember(run.run_id(), &result);
        Ok(warnings)
    }
}

/// The run's own warnings, then a single request's. The CLI prints a request's warnings (the
/// schema fallbacks among them) under its outcome; the recorded run events carry none, so a
/// one-request run hands them to the page in `RunDone`, which is the one place it can show them.
fn run_warnings(result: &RunSelectionResult) -> Vec<String> {
    let mut warnings = result.warnings.clone();
    if let Some(outcome) = &result.outcome {
        for warning in &outcome.report().warnings {
            if !warnings.contains(warning) {
                warnings.push(warning.clone());
            }
        }
    }
    warnings
}

/// The page sends milliseconds as a JSON number; a negative or fractional one is read as JS's
/// timers read it, truncated and never below zero: `as` saturates, and NaN becomes zero.
fn millis(value: f64) -> u64 {
    value as u64
}

/// `undefined`, `null` and a name, as `RunArgs` carries them.
pub(crate) fn environment(choice: Option<&Option<String>>) -> EnvironmentChoice {
    match choice {
        None => EnvironmentChoice::Unchosen,
        Some(None) => EnvironmentChoice::NoEnvironment,
        Some(Some(name)) => EnvironmentChoice::Named(name.clone()),
    }
}

/// `selectorFor`: a request by its file, a group by the names from its collection down.
pub(crate) fn selector_for(catalog: &Catalog, node_id: &str) -> Result<String, PremanError> {
    let find = |id: &str| catalog.nodes.iter().find(|node| node.id == id);
    let start = find(node_id).ok_or_else(|| {
        PremanError::new(format!("\"{node_id}\" is not in the catalog"))
            .with_details(["reload the workspace and try again".to_owned()])
    })?;
    if start.kind == NodeKind::Request {
        return Ok(start.file.clone());
    }
    let mut segments = Vec::new();
    let mut cursor = Some(start);
    while let Some(node) = cursor {
        segments.push(node.name.as_str());
        cursor = node.parent_id.as_deref().and_then(find);
    }
    segments.reverse();
    Ok(segments.join(SELECTOR_SEPARATOR))
}

/// `windowSelection`: a request the selector leaves ambiguous is listed as the CLI lists it; an
/// environment the page did not choose points at the toolbar, where the choice is made.
pub(crate) struct WindowSelection;

impl SelectionPort for WindowSelection {
    fn pick_request(&self, candidates: &[RunTarget], selector: Option<&str>) -> Result<RunTarget, PremanError> {
        FAIL_ON_AMBIGUITY.pick_request(candidates, selector)
    }

    fn pick_environment(&self, candidates: &[EnvironmentEntry]) -> Result<EnvironmentEntry, PremanError> {
        Err(
            PremanError::new("no environment is selected, and this workspace has more than one").with_details(
                std::iter::once("choose one from the environment menu in the toolbar:".to_owned())
                    .chain(candidates.iter().map(|it| format!("  {}", it.name))),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::path::Path;
    use std::sync::Mutex;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use preman_grpc_fake::{FakeGrpc, FakeOptions, Reflection};
    use protocol::{CatalogNode, EnginePush, RunEvent};

    use super::*;
    use crate::live::tests::fixture;
    use preman_api::PremanError;
    use protocol::ReportFormat;

    use crate::reports::{HeldReport, ReportWriter};
    use crate::runs::{Post, Runs};

    const ECHO: &str = "postman/collections/payment/Echo.request.yaml";
    const NESTED: &str = "postman/collections/payment/nested";
    const DESCRIPTOR_ONLY: &str = "postman/collections/payment/Descriptor Only.request.yaml";
    const LOCAL: &str = "postman/environments/LOCAL.environment.yaml";
    const EXIT_TRANSPORT: u8 = 2;

    /// The runner, and when each of its runs returned.
    struct Timed(LiveRunner, Mutex<mpsc::Sender<Instant>>);

    impl Runner for Timed {
        fn run(&self, run: &Run) -> Result<Vec<String>, EngineError> {
            let result = self.0.run(run);
            let _ = self.1.lock().unwrap().send(Instant::now());
            result
        }
    }

    struct Harness {
        _dir: tempfile::TempDir,
        root: String,
        host: Arc<EngineHost>,
        runs: Arc<Runs>,
        pushes: mpsc::Receiver<EnginePush>,
        returned: mpsc::Receiver<Instant>,
        reports: Arc<Reports>,
    }

    /// Names what it was handed, so a test sees which outcome a run left behind.
    struct Naming;

    impl ReportWriter for Naming {
        fn render(&self, report: &HeldReport, format: ReportFormat) -> Result<String, PremanError> {
            Ok(match report {
                HeldReport::Single(outcome) => format!("single {} {format:?}", outcome.report().entry.path),
                HeldReport::Group(outcome) => format!("group {} {format:?}", outcome.group_path),
            })
        }
    }

    impl Harness {
        fn new(edit: impl FnOnce(&Path)) -> Self {
            let (dir, root) = fixture();
            edit(Path::new(&root));
            let host = Arc::new(EngineHost::new(&root, |_| {}));
            let (sender, pushes) = mpsc::channel();
            let sender = Mutex::new(sender);
            let post: Post = Arc::new(move |push| {
                let _ = sender.lock().unwrap().send(push);
            });
            let (done, returned) = mpsc::channel();
            let reports = Arc::new(Reports::new(Box::new(Naming)));
            let runner = Timed(
                LiveRunner::new(Arc::clone(&host), Arc::clone(&reports)),
                Mutex::new(done),
            );
            let bodies = Arc::new(Mutex::new(preman_runner::BodyStore::default()));
            Self {
                _dir: dir,
                root,
                runs: Arc::new(Runs::new(Arc::new(runner), bodies, post)),
                host,
                pushes,
                returned,
                reports,
            }
        }

        fn node(&self, node_id: &str) -> Option<CatalogNode> {
            let catalog = self.host.shared_catalog().unwrap();
            let node = catalog.nodes.iter().find(|node| node.id == node_id)?;
            serde_json::to_value(node).and_then(serde_json::from_value).ok()
        }

        fn send(&self, args: RunArgs) -> String {
            let node = self.node(&args.node_id);
            self.runs.start(args, node)
        }

        fn next(&self) -> EnginePush {
            self.pushes
                .recv_timeout(Duration::from_secs(20))
                .expect("a push in time")
        }

        fn until_done(&self) -> Vec<EnginePush> {
            let mut seen = Vec::new();
            loop {
                let push = self.next();
                let done = matches!(push, EnginePush::RunDone { .. });
                seen.push(push);
                if done {
                    return seen;
                }
            }
        }
    }

    impl Drop for Harness {
        fn drop(&mut self) {
            self.host.dispose();
        }
    }

    fn label(push: &EnginePush) -> String {
        match push {
            EnginePush::RunEvent { event } => serde_json::to_value(event).unwrap()["type"]
                .as_str()
                .unwrap()
                .to_owned(),
            EnginePush::RunDone { cancelled: true, .. } => "done:cancelled".to_owned(),
            EnginePush::RunDone { error: Some(_), .. } => "done:error".to_owned(),
            EnginePush::RunDone { .. } => "done".to_owned(),
            _ => "other".to_owned(),
        }
    }

    fn labels(seen: &[EnginePush]) -> Vec<String> {
        seen.iter().map(label).collect()
    }

    fn sole_url(root: &Path, url: &str) {
        let file = root.join(LOCAL);
        let text = std::fs::read_to_string(&file).unwrap();
        let edited = text.replacen("    value: ''", &format!("    value: '{url}'"), 1);
        assert_ne!(text, edited, "LOCAL's grpc_url is no longer the first empty value");
        std::fs::write(file, edited).unwrap();
    }

    const REFLECTED: &str = "postman/collections/payment/Reflected.request.yaml";

    /// A request that reads its schema from the server LOCAL's url names.
    fn reflected(root: &Path, authority: &str) {
        sole_url(root, authority);
        std::fs::write(
            root.join(REFLECTED),
            "$kind: grpc-request\nname: Reflected\nurl: \"{{grpc_url}}\"\nmethodPath: test.echo.StreamService.Upload\nmessage:\n  content: '[]'\nschema:\n  source: reflection\norder: 500\n",
        )
        .unwrap();
    }

    fn reflection_calls(server: &FakeGrpc) -> usize {
        server
            .calls()
            .iter()
            .filter(|call| call.path.starts_with("/grpc.reflection."))
            .count()
    }

    #[test]
    fn given_a_reflected_request_when_its_methods_are_asked_then_its_server_answers_under_its_authority() {
        let server = FakeGrpc::start(FakeOptions::default()).unwrap();
        let harness = Harness::new(|root| reflected(root, &server.authority));
        let runner = LiveRunner::new(Arc::clone(&harness.host), Arc::clone(&harness.reports));

        let choices = runner.reflect_methods(&RunArgs::new(REFLECTED), false).unwrap();

        let reflection = choices.reflection.as_ref().unwrap();
        assert_eq!(
            (reflection.authority.as_str(), reflection.failure.as_ref()),
            (server.authority.as_str(), None)
        );
        let kinds: Vec<_> = choices
            .methods
            .iter()
            .map(|method| {
                (
                    method.method_path.as_str(),
                    method.request_stream,
                    method.response_stream,
                )
            })
            .collect();
        assert!(
            kinds.contains(&("test.echo.EchoService.Echo", false, false)),
            "{kinds:?}"
        );
        assert!(
            kinds.contains(&("test.echo.StreamService.Chat", true, true)),
            "{kinds:?}"
        );
        assert!(
            kinds.contains(&("test.echo.StreamService.Download", false, true)),
            "{kinds:?}"
        );
        assert!(
            kinds.contains(&("test.echo.StreamService.Upload", true, false)),
            "{kinds:?}"
        );
        assert!(
            choices
                .methods
                .iter()
                .all(|method| method.spec_label == server.authority)
        );
        assert!(choices.protos.is_empty());
        assert!(runner.reflects(REFLECTED, None));
        assert!(!runner.reflects(ECHO, None));
    }

    #[test]
    fn given_an_answer_when_asked_again_then_the_cache_answers_until_fresh() {
        let server = FakeGrpc::start(FakeOptions::default()).unwrap();
        let harness = Harness::new(|root| reflected(root, &server.authority));
        let runner = LiveRunner::new(Arc::clone(&harness.host), Arc::clone(&harness.reports));

        runner.reflect_methods(&RunArgs::new(REFLECTED), false).unwrap();
        let first = reflection_calls(&server);
        runner.reflect_methods(&RunArgs::new(REFLECTED), false).unwrap();
        assert_eq!(reflection_calls(&server), first);
        runner.reflect_methods(&RunArgs::new(REFLECTED), true).unwrap();
        assert!(reflection_calls(&server) > first);
    }

    #[test]
    fn given_a_server_without_reflection_when_asked_then_its_failure_is_the_answer() {
        let server = FakeGrpc::start(FakeOptions {
            reflection: Reflection::Off,
            ..FakeOptions::default()
        })
        .unwrap();
        let harness = Harness::new(|root| reflected(root, &server.authority));
        let runner = LiveRunner::new(Arc::clone(&harness.host), Arc::clone(&harness.reports));

        let choices = runner.reflect_methods(&RunArgs::new(REFLECTED), false).unwrap();

        assert!(choices.methods.is_empty());
        let failure = choices.reflection.unwrap().failure.unwrap();
        assert!(
            failure
                .message
                .starts_with("server reflection failed: 12 UNIMPLEMENTED"),
            "{}",
            failure.message
        );
        assert_eq!(
            failure.details,
            ["the server may not serve reflection; declare a .proto instead"]
        );
    }

    #[test]
    fn given_a_reflected_request_when_its_message_is_asked_then_shape_and_example_are_the_servers() {
        let server = FakeGrpc::start(FakeOptions::default()).unwrap();
        let harness = Harness::new(|root| reflected(root, &server.authority));
        let runner = LiveRunner::new(Arc::clone(&harness.host), Arc::clone(&harness.reports));

        let shape = runner.reflected_shape(REFLECTED, None, None).unwrap();
        assert_eq!(shape.root, "test.echo.ChatMessage");
        let example = runner.reflected_skeleton(REFLECTED, None, None).unwrap();
        assert!(example.starts_with('['), "{example}");
    }

    #[test]
    fn given_the_catalog_when_selected_then_a_request_is_its_file_and_a_group_its_names() {
        let harness = Harness::new(|_| {});
        let catalog = harness.host.shared_catalog().unwrap();
        assert_eq!(
            selector_for(&catalog, ECHO).unwrap(),
            Path::new(&harness.root).join(ECHO).to_string_lossy()
        );
        assert_eq!(selector_for(&catalog, NESTED).unwrap(), "payment/nested");
        let missing = selector_for(&catalog, "gone").unwrap_err();
        assert_eq!(missing.message, "\"gone\" is not in the catalog");
        assert_eq!(missing.details, ["reload the workspace and try again"]);
        assert_eq!(missing.exit_code.code(), 1);
    }

    #[test]
    fn given_no_listener_when_a_request_is_sent_then_its_transport_failure_is_the_outcome() {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let harness = Harness::new(|root| sole_url(root, &format!("127.0.0.1:{port}")));
        let run_id = harness.send(RunArgs::new(ECHO));
        let seen = harness.until_done();
        let labels = labels(&seen);
        assert_eq!(labels.first().map(String::as_str), Some("run-start"), "{labels:?}");
        assert!(labels.contains(&"request-sent".to_owned()), "{labels:?}");
        assert!(labels.contains(&"response-failure".to_owned()), "{labels:?}");
        assert_eq!(&labels[labels.len() - 3..], ["request-end", "run-end", "done"]);
        let Some(EnginePush::RunEvent {
            event: RunEvent::RunEnd {
                exit_code,
                run_id: ended,
            },
        }) = seen.iter().rev().nth(1)
        else {
            panic!("no run-end: {labels:?}");
        };
        assert_eq!((*exit_code, ended.as_str()), (EXIT_TRANSPORT, run_id.as_str()));
        let report = harness.reports.report(&run_id, ReportFormat::Json).unwrap();
        assert_eq!(report.text, "single payment/Echo Json");
        assert_eq!(report.suggested_name, format!("payment-Echo-{run_id}.json"));
    }

    #[test]
    fn given_a_draft_no_file_holds_when_sent_then_it_runs_in_its_folder_and_writes_nothing() {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let harness = Harness::new(|root| sole_url(root, &format!("127.0.0.1:{port}")));
        let draft_id = "postman/collections/payment/Draft.request.yaml";
        let text = std::fs::read_to_string(Path::new(&harness.root).join(ECHO))
            .unwrap()
            .replacen("name: Echo", "name: Draft", 1);
        let mut args = RunArgs::new(draft_id);
        args.draft = Some(protocol::RequestDraft::Text { text });

        let run_id = harness.send(args);
        let labels = labels(&harness.until_done());

        assert!(labels.contains(&"response-failure".to_owned()), "{labels:?}");
        let report = harness.reports.report(&run_id, ReportFormat::Json).unwrap();
        assert_eq!(report.text, "single payment/Draft Json");
        assert!(!Path::new(&harness.root).join(draft_id).exists());
    }

    #[test]
    fn given_a_group_when_sent_twice_then_the_warm_thread_runs_both() {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let harness = Harness::new(|root| sole_url(root, &format!("127.0.0.1:{port}")));
        for _ in 0..2 {
            let run_id = harness.send(RunArgs::new(NESTED));
            let labels = labels(&harness.until_done());
            assert_eq!(labels.first().map(String::as_str), Some("run-start"), "{labels:?}");
            assert!(labels.contains(&"request-start".to_owned()), "{labels:?}");
            assert_eq!(&labels[labels.len() - 2..], ["run-end", "done"]);
            let report = harness.reports.report(&run_id, ReportFormat::Junit).unwrap();
            assert_eq!(report.text, "group payment/nested Junit");
            assert_eq!(report.suggested_name, format!("payment-nested-{run_id}.xml"));
        }
    }

    #[test]
    fn given_a_request_whose_proto_is_missing_when_sent_then_done_carries_its_schema_warnings() {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let harness = Harness::new(|root| sole_url(root, &format!("127.0.0.1:{port}")));
        harness.send(RunArgs::new(DESCRIPTOR_ONLY));
        let Some(EnginePush::RunDone { warnings, .. }) = harness.until_done().pop() else {
            panic!("the run did not finish");
        };
        assert!(
            warnings
                .iter()
                .any(|warning| warning.starts_with("schema file not found: ")
                    && warning.ends_with("does-not-exist.proto")),
            "{warnings:?}"
        );
        assert!(
            warnings
                .iter()
                .any(|warning| warning.starts_with("using the descriptor embedded in the request")),
            "{warnings:?}"
        );
    }

    #[test]
    fn given_two_environments_and_none_chosen_when_sent_then_the_toolbar_is_named() {
        let harness = Harness::new(|root| {
            let local = std::fs::read_to_string(root.join(LOCAL)).unwrap();
            std::fs::write(
                root.join("postman/environments/QC.environment.yaml"),
                local.replace("name: LOCAL", "name: QC"),
            )
            .unwrap();
        });
        harness.send(RunArgs::new(ECHO));
        let seen = harness.until_done();
        assert_eq!(
            labels(&seen),
            [
                "run-start",
                "request-start",
                "response-failure",
                "request-end",
                "run-end",
                "done:error"
            ]
        );
        let Some(EnginePush::RunDone { error: Some(error), .. }) = seen.last() else {
            panic!("no error");
        };
        assert_eq!(
            error.message,
            "no environment is selected, and this workspace has more than one"
        );
        assert_eq!(
            error.details,
            [
                "choose one from the environment menu in the toolbar:",
                "  LOCAL",
                "  QC"
            ]
        );
    }

    #[test]
    fn given_a_request_on_the_wire_when_cancelled_then_the_run_stops_and_says_so_once() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        // Accepts and never answers, so the request waits until the signal aborts it.
        let held = std::thread::spawn(move || listener.incoming().take(4).flatten().collect::<Vec<_>>());
        let harness = Harness::new(|root| sole_url(root, &format!("127.0.0.1:{port}")));
        let run_id = harness.send(RunArgs::new(ECHO));
        while label(&harness.next()) != "request-sent" {}
        let cancelled = Instant::now();
        harness.runs.cancel(&run_id);
        assert_eq!(label(&harness.next()), "done:cancelled");
        let returned = harness
            .returned
            .recv_timeout(Duration::from_secs(5))
            .expect("the run returns");
        assert!(
            returned - cancelled < Duration::from_secs(2),
            "{:?}",
            returned - cancelled
        );
        assert!(harness.pushes.recv_timeout(Duration::from_millis(300)).is_err());
        drop(held);
    }
}
