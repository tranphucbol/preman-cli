//! A flow run's reports (plan 034, record 105), read from its events alone so a live run and one
//! read back from history report the same: the json document carries the stop reason and every
//! firing, the JUnit XML makes each firing a test case and puts the stop explanation in the
//! suite's `system-out`.

use std::collections::HashMap;

use preman_flow::log::{Digest, Firing, Names};
use preman_flow::wire::{FiringStatus, FlowEnvelope, FlowEvent, PacketRef, StopReason};
use preman_runner::wire::{EXIT_OK, EXIT_TEST};
use serde_json::{Map, Value, json};

use crate::xml::{XmlElement, render_xml};
use crate::{fixed_number, to_fixed};

const SUITES_NAME: &str = "preman";
const RUN_CASE_NAME: &str = "run";
/// What a run's case says when its events stop before the run's end: the run cannot be green.
const NO_END: &str = "The run ended before its last event.";
const ASSERTION_ERROR_TYPE: &str = "AssertionError";
const DURATION_DIGITS: usize = 3;
const MS_PER_SECOND: f64 = 1000.0;

/// What a report needs of the run's start and end.
#[derive(Default)]
struct Ends<'a> {
    run_id: Option<&'a str>,
    flow: Option<&'a str>,
    file: Option<&'a str>,
    scenario: Option<&'a str>,
    environment: Option<&'a str>,
    inputs: Option<&'a Value>,
    exit_code: Option<u8>,
    stop: Option<&'a StopReason>,
    outputs: Vec<(&'a str, &'a PacketRef)>,
    ended_ms: f64,
    dropped: Vec<Value>,
}

fn ends<'a>(events: &'a [FlowEnvelope], names: &impl Names) -> Ends<'a> {
    let mut found = Ends::default();
    for envelope in events {
        found.run_id.get_or_insert(envelope.run_id.as_str());
        found.ended_ms = found.ended_ms.max(envelope.t_ms);
        match &envelope.event {
            FlowEvent::RunStart {
                flow,
                file,
                scenario,
                environment,
                inputs,
                ..
            } => {
                found.flow = Some(flow);
                found.file = Some(file);
                found.scenario = scenario.as_deref();
                found.environment = environment.as_deref();
                found.inputs = Some(inputs);
            }
            FlowEvent::Dropped { node, what, count } => found.dropped.push(json!({
                "node": node,
                "title": names.node(node),
                "what": what,
                "count": count,
            })),
            FlowEvent::RunEnd {
                outcome,
                exit_code,
                stop,
            } => {
                found.exit_code = Some(*exit_code);
                found.stop = Some(stop);
                found.outputs = outcome
                    .outputs
                    .iter()
                    .map(|output| (output.key.as_str(), &output.packet))
                    .collect();
            }
            _ => {}
        }
    }
    found
}

fn duration(ms: f64) -> Value {
    preman_protobuf::jsval::js_number(fixed_number(ms, DURATION_DIGITS))
}

fn packet(packet: &PacketRef) -> Value {
    json!({ "id": packet.id, "bytes": packet.bytes, "preview": packet.preview })
}

fn firing_json(firing: &Firing, names: &impl Names) -> Value {
    let mut out = Map::new();
    out.insert("node".into(), json!(firing.node));
    out.insert("title".into(), json!(names.node(&firing.node)));
    out.insert("firing".into(), json!(firing.firing));
    out.insert(
        "status".into(),
        firing.status.map_or(Value::Null, |status| json!(status)),
    );
    out.insert("startedMs".into(), duration(firing.started_ms));
    out.insert("durationMs".into(), duration(firing.ms));
    if let Some(error) = &firing.error {
        out.insert("error".into(), json!(error));
    }
    out.insert("sentence".into(), json!(firing.detail()));
    out.insert(
        "requests".into(),
        Value::Array(
            firing
                .requests
                .iter()
                .map(|request| {
                    json!({
                        "name": request.name,
                        "request": request.request,
                        "target": request.target,
                        "status": request.status,
                        "durationMs": request.duration_ms.map(duration),
                        "failure": request.failure,
                        "tests": {
                            "total": request.passed + request.failed + request.skipped,
                            "passed": request.passed,
                            "failed": request.failed,
                            "skipped": request.skipped,
                        },
                        "exitCode": request.exit_code,
                    })
                })
                .collect(),
        ),
    );
    out.insert(
        "emitted".into(),
        Value::Array(
            firing
                .emitted
                .iter()
                .map(|(port, sent)| json!({ "port": port, "packet": packet(sent) }))
                .collect(),
        ),
    );
    out.insert("notes".into(), json!(firing.notes));
    Value::Object(out)
}

/// The `--reporter json` document of a flow run.
pub fn to_flow_json_report(events: &[FlowEnvelope], names: &impl Names) -> Value {
    let found = ends(events, names);
    let digest = Digest::of(events);
    let mut out = Map::new();
    out.insert("runId".into(), json!(found.run_id));
    out.insert("flow".into(), json!(found.flow));
    out.insert("file".into(), json!(found.file));
    out.insert("scenario".into(), json!(found.scenario));
    out.insert("environment".into(), json!(found.environment));
    out.insert(
        "inputs".into(),
        found.inputs.cloned().unwrap_or_else(|| json!({})),
    );
    out.insert("exitCode".into(), json!(found.exit_code));
    out.insert("durationMs".into(), duration(found.ended_ms));
    out.insert("stop".into(), json!(found.stop.map(StopReason::sentence)));
    out.insert("stopReason".into(), json!(found.stop));
    out.insert(
        "outputs".into(),
        Value::Array(
            found
                .outputs
                .iter()
                .map(|(key, sent)| json!({ "key": key, "packet": packet(sent) }))
                .collect(),
        ),
    );
    out.insert(
        "firings".into(),
        Value::Array(
            digest
                .firings
                .iter()
                .map(|firing| firing_json(firing, names))
                .collect(),
        ),
    );
    out.insert("dropped".into(), Value::Array(found.dropped));
    Value::Object(out)
}

fn seconds(ms: f64) -> String {
    to_fixed(ms / MS_PER_SECOND, DURATION_DIGITS)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    Passed,
    Failed,
    Error,
    Skipped,
}

fn case(firing: &Firing, name: String, classname: &str) -> (Case, XmlElement) {
    let first_failed = firing
        .requests
        .iter()
        .find_map(|request| request.first_failed.as_ref());
    let (result, child) = match firing.status {
        Some(FiringStatus::Ok) => (Case::Passed, None),
        Some(FiringStatus::Failed) if firing.error_exit == Some(EXIT_TEST) => {
            let message = match first_failed {
                Some((test, Some(error))) => format!("{test}: {error}"),
                Some((test, None)) => test.clone(),
                None => firing.error.clone().unwrap_or_default(),
            };
            (
                Case::Failed,
                Some(
                    XmlElement::new("failure")
                        .attribute("type", ASSERTION_ERROR_TYPE)
                        .text(message),
                ),
            )
        }
        Some(FiringStatus::Failed) => (
            Case::Error,
            Some(XmlElement::new("error").text(firing.error.clone().unwrap_or_default())),
        ),
        Some(FiringStatus::Stopped) | None => (Case::Skipped, Some(XmlElement::new("skipped"))),
    };
    (
        result,
        XmlElement::new("testcase")
            .attribute("classname", classname)
            .attribute("name", name)
            .attribute("time", seconds(firing.ms))
            .children(child.into_iter().collect()),
    )
}

/// The `--reporter junit` document of a flow run: one suite, a case per firing.
pub fn to_flow_junit_report(events: &[FlowEnvelope], names: &impl Names) -> String {
    let found = ends(events, names);
    let digest = Digest::of(events);
    let classname = found.file.unwrap_or_default();
    let mut fired: HashMap<&str, u32> = HashMap::new();
    for firing in &digest.firings {
        *fired.entry(firing.node.as_str()).or_default() += 1;
    }
    let mut cases: Vec<(Case, XmlElement)> = digest
        .firings
        .iter()
        .map(|firing| {
            let title = names.node(&firing.node);
            let name = if fired.get(firing.node.as_str()).copied().unwrap_or(0) > 1 {
                format!("{title} #{}", firing.firing)
            } else {
                title
            };
            case(firing, name, classname)
        })
        .collect();
    let sentence = found.stop.map(StopReason::sentence).unwrap_or_default();
    let failed_firing = cases
        .iter()
        .any(|(result, _)| matches!(result, Case::Failed | Case::Error));
    // A run can fail with every firing passed (a timeout, an idle source, a stuck input): CI must
    // still see a failed case, so the stop explanation becomes one.
    // A run whose log stops before its end (the engine died, the run was cut off) is not a pass
    // either.
    let unfinished = found.exit_code.is_none();
    let sentence = if unfinished {
        NO_END.to_owned()
    } else {
        sentence
    };
    if (unfinished || found.exit_code.is_some_and(|code| code != EXIT_OK)) && !failed_firing {
        cases.push((
            Case::Error,
            XmlElement::new("testcase")
                .attribute("classname", classname)
                .attribute("name", RUN_CASE_NAME)
                .attribute("time", "0")
                .children(vec![XmlElement::new("error").text(sentence.clone())]),
        ));
    }
    let count = |wanted: Case| cases.iter().filter(|(result, _)| *result == wanted).count();
    let (tests, failures, errors, skipped) = (
        cases.len(),
        count(Case::Failed),
        count(Case::Error),
        count(Case::Skipped),
    );
    let time = seconds(found.ended_ms);
    let mut children: Vec<XmlElement> = cases.into_iter().map(|(_, element)| element).collect();
    children.push(XmlElement::new("system-out").text(sentence));
    let suite = XmlElement::new("testsuite")
        .attribute("name", found.flow.unwrap_or(classname))
        .attribute("tests", tests.to_string())
        .attribute("failures", failures.to_string())
        .attribute("errors", errors.to_string())
        .attribute("skipped", skipped.to_string())
        .attribute("time", time.clone())
        .children(children);
    render_xml(
        &XmlElement::new("testsuites")
            .attribute("name", SUITES_NAME)
            .attribute("tests", tests.to_string())
            .attribute("failures", failures.to_string())
            .attribute("errors", errors.to_string())
            .attribute("skipped", skipped.to_string())
            .attribute("time", time)
            .children(vec![suite]),
    )
}

#[cfg(test)]
mod tests {
    use preman_flow::wire::{FlowOutcomeWire, NodeErrorWire};

    use super::*;

    fn envelope(seq: u64, event: FlowEvent) -> FlowEnvelope {
        FlowEnvelope {
            run_id: "flow-1".to_owned(),
            seq,
            t_ms: seq as f64 * 10.0,
            event,
        }
    }

    fn run(failed: bool) -> Vec<FlowEnvelope> {
        let stop = if failed {
            StopReason::NodeFailed {
                node: "l0gin001".to_owned(),
                title: "Login".to_owned(),
                error: "connection refused".to_owned(),
            }
        } else {
            StopReason::Completed {
                ms: 30.0,
                nodes: 1,
                firings: 1,
            }
        };
        vec![
            envelope(
                0,
                FlowEvent::RunStart {
                    flow: "Login then profile".to_owned(),
                    file: "postman/flows/login-profile.flow".to_owned(),
                    scenario: None,
                    environment: None,
                    inputs: json!({ "user": "admin" }),
                    graph_hash: "h".to_owned(),
                },
            ),
            envelope(
                1,
                FlowEvent::FiringStart {
                    frame: Vec::new(),
                    node: "l0gin001".to_owned(),
                    firing: 1,
                    inputs: Vec::new(),
                },
            ),
            envelope(
                2,
                FlowEvent::FiringEnd {
                    node: "l0gin001".to_owned(),
                    firing: 1,
                    status: if failed {
                        FiringStatus::Failed
                    } else {
                        FiringStatus::Ok
                    },
                    ms: 12.5,
                    error: failed.then(|| NodeErrorWire {
                        message: "connection refused".to_owned(),
                        exit_code: 2,
                    }),
                },
            ),
            envelope(
                3,
                FlowEvent::RunEnd {
                    outcome: FlowOutcomeWire {
                        outputs: Vec::new(),
                        nodes: 1,
                        firings: 1,
                    },
                    exit_code: if failed { 2 } else { 0 },
                    stop,
                },
            ),
        ]
    }

    #[test]
    fn given_a_flow_run_when_reported_as_json_then_it_carries_the_stop_and_every_firing() {
        let report = to_flow_json_report(&run(true), &());
        assert_eq!(report["flow"], "Login then profile");
        assert_eq!(report["exitCode"], 2);
        assert_eq!(report["stopReason"]["reason"], "node-failed");
        assert_eq!(report["stop"], "Login failed: connection refused.");
        assert_eq!(report["firings"][0]["node"], "l0gin001");
        assert_eq!(report["firings"][0]["status"], "failed");
        assert_eq!(report["firings"][0]["error"], "connection refused");
    }

    #[test]
    fn given_a_flow_run_when_reported_as_junit_then_each_firing_is_a_case_and_the_stop_is_system_out()
     {
        let xml = to_flow_junit_report(&run(true), &());
        assert!(
            xml.contains(
                r#"<testsuite name="Login then profile" tests="1" failures="0" errors="1""#
            ),
            "{xml}"
        );
        assert!(xml.contains(r#"<testcase classname="postman/flows/login-profile.flow" name="l0gin001" time="0.013">"#), "{xml}");
        assert!(xml.contains("<error>connection refused</error>"), "{xml}");
        assert!(
            xml.contains("<system-out>Login failed: connection refused.</system-out>"),
            "{xml}"
        );

        let passed = to_flow_junit_report(&run(false), &());
        assert!(
            passed.contains(r#"tests="1" failures="0" errors="0""#),
            "{passed}"
        );
    }

    #[test]
    fn given_a_run_whose_log_stops_before_its_end_when_reported_as_junit_then_it_is_not_green() {
        let mut events = run(false);
        events.retain(|envelope| !matches!(envelope.event, FlowEvent::RunEnd { .. }));
        let xml = to_flow_junit_report(&events, &());
        assert!(xml.contains(r#"errors="1" skipped="0""#), "{xml}");
        assert!(xml.contains(&format!("<error>{NO_END}</error>")), "{xml}");
    }
}
