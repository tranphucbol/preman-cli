//! `task/http-request@2`: one saved request, run by the runner as `preman run` runs it. Its
//! request variables are the run's local scope (`--var`'s), each fed by a port or by its own
//! value; the response goes out of `success`, a transport or business failure out of `failure`
//! when something is connected there, else it fails the run.

use std::borrow::Cow;

use futures::future::LocalBoxFuture;
use indexmap::IndexMap;
use preman_errors::{Exit, PremanError};
use preman_runner::RunOutcome;
use preman_runner::events::flatten_headers;
use preman_scripts::TestStatus;
use serde_json::{Map, Value, json};

use super::{as_text, config_entries, entry_str, list_ports};
use crate::engine::{Inputs, NodeCtx, NodeError, Ports, RequestJob, WorkspaceView};
use crate::file::RawNode;
use crate::kind::{
    Behaviour, CompiledNode, Concurrency, DynamicPorts, EntryModes, FieldKind, FieldSpec, FireRule,
    Glyph, KindDescriptor, NodeKind, PaletteGroup, PortRole, PortSide, PortSource, PortSpec, Role,
    ValueShape, text,
};
use crate::path::ValuePath;
use crate::wire::{FailedTest, ResolvedInput};

const ELEMENT: &str = "element";
const VARIABLES: &str = "requestVariables";
const VARIABLE_PREFIX: &str = "requestVariables|";
const PARSE_BODY: &str = "parseBody";
const IGNORE_TESTS: &str = "ignoreTestResults";
const SUCCESS: &str = "success";
const FAILURE: &str = "failure";
/// Postman's port for "run after": the samples connect it without a value.
const TRIGGER: &str = "@";
/// A variable of this kind reads a path of its packet; any other takes the packet whole.
const REFERENCE_KIND: &str = "reference";
/// The kind the canvas writes for a variable holding its own value: anything but a reference is
/// one.
const LITERAL_KIND: &str = "string";
const MODE: &str = "kind";
const VALUE: &str = "value";
/// The type Postman writes on every request variable.
const VARIABLE_TYPE: &str = "value/reference@2";
const PARSE_AUTO: &str = "auto";
const PARSE_JSON: &str = "json";
const PARSE_TEXT: &str = "text";

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("task/http-request@2"),
    title: text("Request"),
    group: PaletteGroup::Requests,
    behaviour: Behaviour::Task,
    inputs: Cow::Borrowed(&[PortSpec {
        id: text(TRIGGER),
        label: text("Run after"),
        role: PortRole::Trigger,
        required: false,
        shape: ValueShape::Any,
    }]),
    outputs: Cow::Borrowed(&[
        PortSpec {
            id: text(SUCCESS),
            label: text("Response"),
            role: PortRole::Data,
            required: false,
            shape: ValueShape::Object,
        },
        PortSpec {
            id: text(FAILURE),
            label: text("Failure"),
            role: PortRole::Data,
            required: false,
            shape: ValueShape::Object,
        },
    ]),
    dynamic_ports: Cow::Borrowed(&[DynamicPorts {
        side: PortSide::Input,
        prefix: text(VARIABLE_PREFIX),
        shape: ValueShape::Text,
        source: PortSource::ConfigList {
            list: text(VARIABLES),
            label: text("key"),
        },
        modes: Some(EntryModes {
            key: text(MODE),
            reference: text(REFERENCE_KIND),
            literal: text(LITERAL_KIND),
            value: text(VALUE),
            entry_type: text(VARIABLE_TYPE),
        }),
    }]),
    fields: Cow::Borrowed(&[
        FieldSpec {
            key: text(ELEMENT),
            label: text("Request"),
            kind: FieldKind::RequestRef,
            required: true,
            help: None,
        },
        FieldSpec {
            key: text("environment"),
            label: text("Environment"),
            kind: FieldKind::EnvironmentRef,
            required: false,
            help: Some(text(
                "Kept for Postman; preman runs every request with the run's environment.",
            )),
        },
        FieldSpec {
            key: text(PARSE_BODY),
            label: text("Parse body"),
            kind: FieldKind::Choice {
                options: Cow::Borrowed(&[text(PARSE_AUTO), text(PARSE_JSON), text(PARSE_TEXT)]),
            },
            required: false,
            help: None,
        },
        FieldSpec {
            key: text(VARIABLES),
            label: text("Request variables"),
            kind: FieldKind::KeyValues,
            required: false,
            help: Some(text(
                "Local scope for this request; a connected port feeds each.",
            )),
        },
        FieldSpec {
            key: text(IGNORE_TESTS),
            label: text("Ignore test results"),
            kind: FieldKind::Bool,
            required: false,
            help: None,
        },
    ]),
    feature: None,
    item_noun: None,
    summary_field: None,
    aliases: Cow::Borrowed(&[]),
    blurb: text("Send a saved request"),
    glyph: Glyph::Group,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Router,
};

pub struct Request;

struct Variable {
    port: String,
    key: String,
    /// The path read from the port's packet, for a reference variable.
    path: Option<ValuePath>,
    /// The value when nothing is connected.
    literal: Option<Value>,
}

struct RequestNode {
    ports: Ports,
    file: String,
    name: String,
    variables: Vec<Variable>,
    parse_body: String,
    ignore_tests: bool,
}

impl NodeKind for Request {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        node: &RawNode,
        ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        let config = node.config();
        let entry = ws.resolve_request(&config[ELEMENT])?;
        let is_reference = |entry: &Value| entry_str(entry, MODE) == Some(REFERENCE_KIND);
        let mut ports = Ports::of(&DESCRIPTOR);
        ports.inputs.extend(list_ports(
            node,
            VARIABLES,
            VARIABLE_PREFIX,
            "key",
            PortRole::Data,
            is_reference,
        ));
        let mut variables = Vec::new();
        for entry in config_entries(node, VARIABLES) {
            let id = entry_str(entry, "id").unwrap_or_default();
            let key = entry_str(entry, "key").unwrap_or(id).to_owned();
            let reference = is_reference(entry);
            let path = match entry_str(entry, VALUE) {
                Some(path) if reference => Some(ValuePath::parse(path)?),
                _ => None,
            };
            let literal = if reference {
                None
            } else {
                entry.get(VALUE).cloned()
            };
            variables.push(Variable {
                port: format!("{VARIABLE_PREFIX}{id}"),
                key,
                path,
                literal,
            });
        }
        let parse_body = config
            .get(PARSE_BODY)
            .and_then(Value::as_str)
            .filter(|mode| !mode.is_empty())
            .unwrap_or(PARSE_AUTO)
            .to_owned();
        if ![PARSE_AUTO, PARSE_JSON, PARSE_TEXT].contains(&parse_body.as_str()) {
            return Err(PremanError::new(format!(
                "parseBody \"{parse_body}\" is not one of {PARSE_AUTO}, {PARSE_JSON}, {PARSE_TEXT}"
            )));
        }
        Ok(Box::new(RequestNode {
            ports,
            file: entry.file.clone(),
            name: entry.name.clone(),
            variables,
            parse_body,
            ignore_tests: config
                .get(IGNORE_TESTS)
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }))
    }
}

impl RequestNode {
    /// The request's variables, and what each wired one read, told before any miss fails the
    /// firing so the reader sees every value the firing found.
    fn variables(
        &self,
        ctx: &NodeCtx,
        inputs: &Inputs,
    ) -> Result<IndexMap<String, String>, PremanError> {
        let mut vars = IndexMap::new();
        let mut read = Vec::new();
        let mut first_miss = None;
        for variable in &self.variables {
            let value = match (inputs.get(&variable.port), &variable.path) {
                (Some(packet), path) => {
                    let found = match path {
                        Some(path) => path.lookup(packet).cloned(),
                        None => Some(packet.clone()),
                    };
                    let miss = match (&found, path) {
                        (None, Some(path)) => Some(format!(
                            "request variable \"{}\": the packet has nothing at \"{}\"",
                            variable.key, path.text
                        )),
                        _ => None,
                    };
                    read.push(ResolvedInput {
                        port: variable.port.clone(),
                        name: variable.key.clone(),
                        path: path.as_ref().map(|path| path.text.clone()),
                        value: found.clone().map(|value| ctx.packet_ref(value)),
                        miss: miss.clone(),
                    });
                    match found {
                        Some(value) => value,
                        None => {
                            first_miss = first_miss.or(miss);
                            continue;
                        }
                    }
                }
                (None, _) => match &variable.literal {
                    Some(value) => value.clone(),
                    None => continue,
                },
            };
            vars.insert(variable.key.clone(), as_text(&value));
        }
        if !read.is_empty() {
            ctx.resolved(read);
        }
        match first_miss {
            Some(miss) => Err(PremanError::new(miss)),
            None => Ok(vars),
        }
    }

    fn body(&self, raw: &str) -> Result<Value, PremanError> {
        match self.parse_body.as_str() {
            PARSE_TEXT => Ok(Value::String(raw.to_owned())),
            PARSE_JSON => serde_json::from_str(raw).map_err(|error| {
                PremanError::new(format!(
                    "{}: the response body is not JSON: {error}",
                    self.name
                ))
            }),
            _ => Ok(serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.to_owned()))),
        }
    }

    /// The response as the next node reads it: `status`, `headers`, `body`, `time`, `tests`.
    fn packet(&self, outcome: &RunOutcome) -> Result<Value, PremanError> {
        let tests: Vec<Value> = outcome
            .report()
            .tests
            .iter()
            .map(|test| json!({ "name": test.name, "status": test_status(test.status) }))
            .collect();
        Ok(match outcome {
            RunOutcome::Http(http) => {
                let invoke = &http.invoke;
                let headers: Map<String, Value> = flatten_headers(&invoke.headers)
                    .into_iter()
                    .map(|(name, value)| (name, Value::String(value)))
                    .collect();
                json!({
                    "status": invoke.status_code,
                    "statusText": invoke.status_message,
                    "headers": headers,
                    "body": self.body(&invoke.body)?,
                    "time": invoke.duration_ms,
                    "tests": tests,
                })
            }
            RunOutcome::Grpc(grpc) => json!({
                "status": grpc.invoke.code_name,
                "returnCode": grpc.return_code,
                "headers": grpc.invoke.metadata,
                "body": grpc.invoke.response,
                "time": grpc.invoke.duration_ms,
                "tests": tests,
            }),
        })
    }
}

fn test_status(status: TestStatus) -> &'static str {
    match status {
        TestStatus::Passed => "passed",
        TestStatus::Failed => "failed",
        TestStatus::Skipped => "skipped",
    }
}

/// What went wrong on the wire or in the business answer, as the stop sentence says it.
fn failure_message(outcome: &RunOutcome) -> String {
    match outcome {
        RunOutcome::Http(http) if !http.invoke.message.is_empty() => http.invoke.message.clone(),
        RunOutcome::Http(http) => format!(
            "HTTP {} {}",
            http.invoke.status_code, http.invoke.status_message
        ),
        RunOutcome::Grpc(grpc) => match &grpc.return_code {
            Some(code) => format!("return code {code}"),
            None => format!("{} {}", grpc.invoke.code_name, grpc.invoke.message),
        },
    }
}

fn tests_failed(outcome: &RunOutcome) -> NodeError {
    let tests = &outcome.report().tests;
    let failed: Vec<_> = tests
        .iter()
        .filter(|test| test.status == TestStatus::Failed)
        .collect();
    NodeError::TestsFailed {
        failed: u32::try_from(failed.len()).unwrap_or(u32::MAX),
        total: u32::try_from(tests.len()).unwrap_or(u32::MAX),
        first: failed.first().map(|test| FailedTest {
            name: test.name.clone(),
            error: test.error.clone().unwrap_or_default(),
        }),
    }
}

impl CompiledNode for RequestNode {
    fn ports(&self) -> Ports {
        self.ports.clone()
    }

    fn name(&self) -> Option<String> {
        Some(self.name.clone())
    }

    fn fire<'a>(
        &'a self,
        ctx: &'a NodeCtx,
        inputs: Inputs,
    ) -> LocalBoxFuture<'a, Result<(), NodeError>> {
        Box::pin(async move {
            let vars = self.variables(ctx, &inputs)?;
            let result = ctx
                .run_request(RequestJob {
                    file: self.file.clone(),
                    vars,
                })
                .await;
            let result = match result {
                Err(_) if ctx.stopped() => return Err(NodeError::Stopped),
                other => other?,
            };
            let Some(outcome) = result.outcome else {
                return Err(PremanError::new(format!("{} did not run", self.name))
                    .with_exit_code(result.exit_code)
                    .into());
            };
            if ctx.stopped() {
                return Err(NodeError::Stopped);
            }
            match outcome.exit_code() {
                Exit::Ok => ctx.emit(SUCCESS, self.packet(&outcome)?),
                Exit::Test if self.ignore_tests => ctx.emit(SUCCESS, self.packet(&outcome)?),
                Exit::Test => return Err(tests_failed(&outcome)),
                exit @ (Exit::Transport | Exit::Business) => {
                    if ctx.is_connected(FAILURE) {
                        let mut packet = self.packet(&outcome).unwrap_or_else(|_| json!({}));
                        packet["error"] = Value::String(failure_message(&outcome));
                        ctx.emit(FAILURE, packet);
                    } else {
                        return Err(PremanError::new(failure_message(&outcome))
                            .with_exit_code(exit)
                            .into());
                    }
                }
                exit @ Exit::Cli => {
                    return Err(PremanError::new(failure_message(&outcome))
                        .with_exit_code(exit)
                        .into());
                }
            }
            Ok(())
        })
    }
}
