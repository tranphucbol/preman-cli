//! Streaming gRPC methods run end to end against the fake server (plan 037, phase 2): the
//! frames on the record-052 wire, the body array and its cap, `onMessage` per message, cancel,
//! and the exit code a stream's status gives.

mod support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use preman_errors::Exit;
use preman_grpc_fake::{FakeGrpc, FakeOptions};
use preman_runner::outcome::{GrpcRunOutcome, RunOutcome};
use preman_runner::wire::SseFrame;
use preman_runner::{
    AbortSignal, BodyStore, EnvironmentChoice, RunEvent, RunEventSink, RunPorts, RunSelectionArgs,
    RunSelectionResult, StreamDeadline, StreamMessage, StreamPort, run_selection,
};
use serde_json::{Value, json};
use support::{Clone, Collect, Failure, fixture_ws};
use tokio::sync::mpsc::UnboundedSender;

const TIMEOUT_MS: u64 = 10_000;
const SCRIPT_TIMEOUT_MS: u64 = 5_000;
const RUN_ID: &str = "stream-under-test";
const PROTO: &str = "../../../src/main/proto/echo/streaming.proto";
const LEFT_OUT: &str = "2000 earlier messages were left out of the response; scripts and the report see the newest 10000";

struct Workspace {
    ws: Clone,
    server: FakeGrpc,
}

impl Workspace {
    fn new() -> Result<Self, Failure> {
        Ok(Self {
            ws: Clone::of(&fixture_ws())?,
            server: FakeGrpc::start(FakeOptions::default())?,
        })
    }

    /// Writes `payment/<name>` calling `StreamService.<method>` with `content`, `metadata` and
    /// `scripts` (YAML list items, already indented), against the fixture's streaming proto.
    fn request(
        &self,
        name: &str,
        method: &str,
        content: &str,
        metadata: &[(&str, &str)],
        scripts: &str,
    ) -> Result<(), Failure> {
        self.request_with_proto(name, method, content, metadata, scripts, PROTO)
    }

    fn request_with_proto(
        &self,
        name: &str,
        method: &str,
        content: &str,
        metadata: &[(&str, &str)],
        scripts: &str,
        proto: &str,
    ) -> Result<(), Failure> {
        let mut text = format!(
            "$kind: grpc-request\nname: {name}\nurl: \"{{{{grpc_url}}}}\"\nmethodPath: test.echo.StreamService.{method}\nmessage:\n  content: '{content}'\nschema:\n  source: file\n  location: {proto}\norder: 500\n"
        );
        if !metadata.is_empty() {
            text.push_str("metadata:\n");
            for (key, value) in metadata {
                text.push_str(&format!("  - key: {key}\n    value: \"{value}\"\n"));
            }
        }
        if !scripts.is_empty() {
            text.push_str("scripts:\n");
            text.push_str(scripts);
        }
        std::fs::write(
            self.ws
                .path(&format!("postman/collections/payment/{name}.request.yaml")),
            text,
        )?;
        Ok(())
    }

    fn run(
        &self,
        name: &str,
        sink: Arc<dyn RunEventSink>,
        signal: Option<AbortSignal>,
        deadline: StreamDeadline,
        timeout_ms: u64,
    ) -> RunSelectionResult {
        self.run_with(name, sink, signal, deadline, timeout_ms, None)
    }

    fn run_with(
        &self,
        name: &str,
        sink: Arc<dyn RunEventSink>,
        signal: Option<AbortSignal>,
        deadline: StreamDeadline,
        timeout_ms: u64,
        streams: Option<Arc<dyn StreamPort>>,
    ) -> RunSelectionResult {
        let root = self.ws.root();
        let args = RunSelectionArgs {
            dir: root.clone(),
            selector: Some(format!("payment/{name}")),
            env: EnvironmentChoice::NoEnvironment,
            cert_base_dir: root,
            timeout_ms,
            script_timeout_ms: SCRIPT_TIMEOUT_MS,
            vars: [("grpc_url".to_owned(), self.server.authority.clone())]
                .into_iter()
                .collect(),
            stream_deadline: deadline,
            ..RunSelectionArgs::default()
        };
        run_selection(
            &args,
            RunPorts {
                sink: Some(sink),
                bodies: Some(Arc::new(Mutex::new(BodyStore::new()))),
                signal,
                streams,
                ..RunPorts::default()
            },
        )
        .expect("the run reports")
    }

    fn run_simply(&self, name: &str) -> (RunSelectionResult, Arc<Collect>) {
        let sink = Collect::new(RUN_ID);
        let result = self.run(
            name,
            sink.clone(),
            None,
            StreamDeadline::WholeCall,
            TIMEOUT_MS,
        );
        (result, sink)
    }
}

fn grpc(result: &RunSelectionResult) -> &GrpcRunOutcome {
    match result.outcome.as_ref() {
        Some(RunOutcome::Grpc(outcome)) => outcome,
        other => panic!("not a gRPC outcome: {other:?}"),
    }
}

fn frames(sink: &Collect) -> Vec<SseFrame> {
    sink.events()
        .into_iter()
        .filter_map(|event| match event {
            RunEvent::ResponseFrames { frames, .. } => Some(frames),
            _ => None,
        })
        .flatten()
        .collect()
}

fn frame_summary(sink: &Collect) -> Vec<(String, Value)> {
    frames(sink)
        .into_iter()
        .map(|frame| {
            (
                frame.event,
                serde_json::from_str(&frame.data).unwrap_or(Value::Null),
            )
        })
        .collect()
}

fn body_text(sink: &Collect) -> Option<String> {
    sink.events().into_iter().find_map(|event| match event {
        RunEvent::ResponseBody { body, .. } => Some(body.preview),
        _ => None,
    })
}

fn types(sink: &Collect) -> Vec<String> {
    sink.json()
        .as_array()
        .map(|events| {
            events
                .iter()
                .filter_map(|event| event.get("type").and_then(Value::as_str))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn test_names(outcome: &GrpcRunOutcome) -> Vec<(String, String)> {
    outcome
        .report
        .tests
        .iter()
        .map(|test| (test.name.clone(), format!("{:?}", test.status)))
        .collect()
}

#[test]
fn given_download_when_run_then_three_frames_and_a_body_array_of_three() -> Result<(), Failure> {
    let ws = Workspace::new()?;
    ws.request("Down", "Download", r#"{"text": "x"}"#, &[], "")?;

    let (result, sink) = ws.run_simply("Down");

    assert_eq!(result.exit_code, Exit::Ok);
    let received = json!({ "text": "x" });
    assert_eq!(
        frame_summary(&sink),
        vec![
            ("sent".to_owned(), json!({ "text": "x" })),
            ("received".to_owned(), received.clone()),
            ("received".to_owned(), received.clone()),
            ("received".to_owned(), received.clone()),
        ]
    );
    let seqs: Vec<u64> = frames(&sink).iter().map(|frame| frame.seq).collect();
    assert_eq!(seqs, [1, 2, 3, 4]);
    let body: Value = serde_json::from_str(&body_text(&sink).expect("a body"))?;
    assert_eq!(body, json!([received, received, received]));
    let outcome = grpc(&result);
    let stream = outcome.stream.as_ref().expect("a stream outcome");
    assert_eq!((stream.sent, stream.received, stream.left_out), (1, 3, 0));
    assert!(!stream.cancelled);
    assert_eq!(
        outcome
            .invoke
            .trailers
            .get("x-handled-by")
            .map(String::as_str),
        Some("test-server")
    );
    let order = types(&sink);
    let head = order.iter().position(|t| t == "response-head");
    let frames_at = order.iter().position(|t| t == "response-frames");
    let end = order.iter().position(|t| t == "stream-end");
    let body_at = order.iter().position(|t| t == "response-body");
    // The sent frame may go out before the server's headers come back; the stream ends after both.
    assert!(head < end && frames_at < end && end < body_at, "{order:?}");
    Ok(())
}

#[test]
fn given_upload_with_an_array_message_then_each_element_is_sent_and_one_reply_is_the_body()
-> Result<(), Failure> {
    let ws = Workspace::new()?;
    ws.request(
        "Up",
        "Upload",
        r#"[{"text": "a"}, {"text": "b"}, {"text": "c"}]"#,
        &[],
        "",
    )?;

    let (result, sink) = ws.run_simply("Up");

    assert_eq!(result.exit_code, Exit::Ok);
    let summary = frame_summary(&sink);
    let sent: Vec<&Value> = summary
        .iter()
        .filter(|(event, _)| event == "sent")
        .map(|(_, data)| data)
        .collect();
    assert_eq!(
        sent,
        [
            &json!({ "text": "a" }),
            &json!({ "text": "b" }),
            &json!({ "text": "c" })
        ]
    );
    let stream = grpc(&result).stream.clone().expect("a stream outcome");
    assert_eq!((stream.sent, stream.received), (3, 1));
    assert_eq!(stream.kept.len(), 1);
    Ok(())
}

#[test]
fn given_chat_when_run_then_sent_and_received_frames_interleave() -> Result<(), Failure> {
    let ws = Workspace::new()?;
    ws.request("Talk", "Chat", r#"[{"text": "a"}, {"text": "b"}]"#, &[], "")?;

    let (result, sink) = ws.run_simply("Talk");

    assert_eq!(result.exit_code, Exit::Ok);
    let summary = frame_summary(&sink);
    assert_eq!(summary.len(), 4, "{summary:?}");
    let first_received = summary.iter().position(|(event, _)| event == "received");
    let last_sent = summary.iter().rposition(|(event, _)| event == "sent");
    assert!(first_received.is_some() && last_sent.is_some());
    let received: Vec<&Value> = summary
        .iter()
        .filter(|(event, _)| event == "received")
        .map(|(_, data)| data)
        .collect();
    assert_eq!(received, [&json!({ "text": "a" }), &json!({ "text": "b" })]);
    Ok(())
}

#[test]
fn given_an_onmessage_test_when_three_messages_arrive_then_three_results() -> Result<(), Failure> {
    let ws = Workspace::new()?;
    let scripts = "  - type: onMessage\n    language: text/javascript\n    code: |-\n      pm.test(\"each message\", function () {\n          pm.expect(pm.message.data.text).to.equal(\"x\");\n      });\n";
    ws.request("Down", "Download", r#"{"text": "x"}"#, &[], scripts)?;

    let (result, _sink) = ws.run_simply("Down");

    assert_eq!(result.exit_code, Exit::Ok);
    let tests = test_names(grpc(&result));
    assert_eq!(tests.len(), 3, "{tests:?}");
    assert!(
        tests
            .iter()
            .all(|(name, status)| name == "each message" && status == "Passed")
    );
    Ok(())
}

#[test]
fn given_an_afterresponse_script_then_pm_response_messages_has_every_kept_message()
-> Result<(), Failure> {
    let ws = Workspace::new()?;
    let scripts = "  - type: afterResponse\n    language: text/javascript\n    code: |-\n      pm.test(\"all three\", function () {\n          pm.expect(pm.response.messages.count()).to.equal(3);\n          pm.expect(pm.response.messages.idx(2).data.text).to.equal(\"x\");\n      });\n";
    ws.request("Down", "Download", r#"{"text": "x"}"#, &[], scripts)?;

    let (result, _sink) = ws.run_simply("Down");

    let tests = test_names(grpc(&result));
    assert_eq!(tests, [("all three".to_owned(), "Passed".to_owned())]);
    assert_eq!(result.exit_code, Exit::Ok);
    Ok(())
}

#[test]
fn given_twelve_thousand_messages_then_the_body_keeps_the_last_ten_thousand_and_warns()
-> Result<(), Failure> {
    let ws = Workspace::new()?;
    ws.request(
        "Many",
        "Download",
        r#"{"text": "m"}"#,
        &[("x-count", "12000")],
        "",
    )?;

    let (result, sink) = ws.run_simply("Many");

    assert_eq!(result.exit_code, Exit::Ok);
    let outcome = grpc(&result);
    let stream = outcome.stream.as_ref().expect("a stream outcome");
    assert_eq!(stream.received, 12_000);
    assert_eq!(stream.kept.len(), 10_000);
    assert_eq!(stream.left_out, 2_000);
    assert!(
        outcome.report.warnings.iter().any(|w| w == LEFT_OUT),
        "{:?}",
        outcome.report.warnings
    );
    assert!(body_text(&sink).is_some());
    Ok(())
}

/// Trips the signal once `after` messages were received, as the window's Stop or a Ctrl-C would.
struct CancelAfter {
    inner: Arc<Collect>,
    signal: AbortSignal,
    after: usize,
}

impl RunEventSink for CancelAfter {
    fn run_id(&self) -> &str {
        self.inner.run_id()
    }

    fn emit(&self, event: RunEvent) {
        self.inner.emit(event);
        let received = frames(&self.inner)
            .iter()
            .filter(|frame| frame.event == "received")
            .count();
        if received >= self.after {
            self.signal.abort();
        }
    }
}

#[test]
fn given_a_cancel_mid_stream_then_exit_0_with_the_cancelled_warning_and_afterresponse_ran()
-> Result<(), Failure> {
    let ws = Workspace::new()?;
    let scripts = "  - type: afterResponse\n    language: text/javascript\n    code: |-\n      pm.test(\"after\", function () {\n          pm.expect(pm.response.messages.count()).to.equal(2);\n      });\n";
    ws.request(
        "Forever",
        "Download",
        r#"{"text": "t"}"#,
        &[("x-count", "2"), ("x-never-end", "1")],
        scripts,
    )?;
    let collect = Collect::new(RUN_ID);
    let signal = AbortSignal::new();
    let sink = Arc::new(CancelAfter {
        inner: collect.clone(),
        signal: signal.clone(),
        after: 2,
    });

    let result = ws.run(
        "Forever",
        sink,
        Some(signal),
        StreamDeadline::WholeCall,
        TIMEOUT_MS,
    );

    assert_eq!(result.exit_code, Exit::Ok);
    let outcome = grpc(&result);
    assert_eq!(outcome.invoke.code_name, "CANCELLED");
    assert!(outcome.stream.as_ref().is_some_and(|s| s.cancelled));
    assert!(
        outcome
            .report
            .warnings
            .iter()
            .any(|w| w == "the stream was cancelled after 2 messages"),
        "{:?}",
        outcome.report.warnings
    );
    assert_eq!(
        test_names(outcome),
        [("after".to_owned(), "Passed".to_owned())]
    );
    let ends: Vec<Value> = collect
        .json()
        .as_array()
        .into_iter()
        .flatten()
        .filter(|event| event["type"] == "stream-end")
        .cloned()
        .collect();
    assert_eq!(ends.len(), 1);
    assert!(ends[0].get("cutShort").is_none(), "{}", ends[0]);
    assert!(body_text(&collect).is_some());
    Ok(())
}

#[test]
fn given_a_failure_after_two_messages_then_exit_2_and_the_two_frames_were_emitted()
-> Result<(), Failure> {
    let ws = Workspace::new()?;
    let scripts = "  - type: afterResponse\n    language: text/javascript\n    code: |-\n      pm.test(\"never\", function () {});\n";
    ws.request(
        "Broken",
        "Download",
        r#"{"text": "f"}"#,
        &[("x-count", "5"), ("x-fail-after", "2")],
        scripts,
    )?;

    let (result, sink) = ws.run_simply("Broken");

    assert_eq!(result.exit_code, Exit::Transport);
    let outcome = grpc(&result);
    assert_eq!(outcome.invoke.code_name, "INTERNAL");
    let received = frame_summary(&sink)
        .into_iter()
        .filter(|(event, _)| event == "received")
        .count();
    assert_eq!(received, 2);
    assert!(outcome.report.tests.is_empty());
    let order = types(&sink);
    assert!(order.contains(&"response-failure".to_owned()), "{order:?}");
    assert!(!order.contains(&"response-body".to_owned()), "{order:?}");
    Ok(())
}

#[test]
fn given_an_array_message_on_a_unary_method_then_the_serialisation_error() -> Result<(), Failure> {
    let ws = Workspace::new()?;
    ws.request("Down", "Download", r#"[{"text": "a"}]"#, &[], "")?;

    let (result, _sink) = ws.run_simply("Down");

    assert_eq!(result.exit_code, Exit::Transport);
    let outcome = grpc(&result);
    assert_eq!(outcome.invoke.code_name, "INTERNAL");
    assert!(
        outcome
            .invoke
            .message
            .starts_with("Request message serialization failure"),
        "{}",
        outcome.invoke.message
    );
    Ok(())
}

#[test]
fn given_a_return_code_on_the_last_message_then_exit_3() -> Result<(), Failure> {
    let ws = Workspace::new()?;
    // The client's proto names field 1 `return_code`, so the fake's echoed `text` reads as one.
    let proto_dir = ws.ws.path("src/main/proto/coded");
    std::fs::create_dir_all(&proto_dir)?;
    std::fs::write(
        proto_dir.join("coded.proto"),
        "syntax = \"proto3\";\npackage test.echo;\nmessage ChatMessage { string return_code = 1; }\nservice StreamService {\n  rpc Download(ChatMessage) returns (stream ChatMessage);\n}\n",
    )?;
    ws.request_with_proto(
        "Coded",
        "Download",
        r#"{"return_code": "FAILED"}"#,
        &[],
        "",
        "../../../src/main/proto/coded/coded.proto",
    )?;

    let (result, _sink) = ws.run_simply("Coded");

    assert_eq!(grpc(&result).return_code.as_deref(), Some("FAILED"));
    assert_eq!(result.exit_code, Exit::Business);
    Ok(())
}

#[test]
fn given_the_cli_deadline_then_whole_call_and_the_window_deadline_then_until_headers()
-> Result<(), Failure> {
    let ws = Workspace::new()?;
    ws.request(
        "Slow",
        "Download",
        r#"{"text": "s"}"#,
        &[("x-count", "1"), ("x-never-end", "1")],
        "",
    )?;

    let whole = ws.run(
        "Slow",
        Collect::new(RUN_ID),
        None,
        StreamDeadline::WholeCall,
        300,
    );
    assert_eq!(grpc(&whole).invoke.code_name, "DEADLINE_EXCEEDED");
    assert_eq!(whole.exit_code, Exit::Transport);

    let signal = AbortSignal::new();
    let stopper = signal.clone();
    let stop = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(900));
        stopper.abort();
    });
    let until_headers = ws.run(
        "Slow",
        Collect::new(RUN_ID),
        Some(signal),
        StreamDeadline::UntilHeaders,
        300,
    );
    stop.join().ok();
    // Past the 300 ms budget the stream was still open; only the stop ended it.
    assert_eq!(grpc(&until_headers).invoke.code_name, "CANCELLED");
    assert_eq!(until_headers.exit_code, Exit::Ok);
    Ok(())
}

/// The window's side of an open stream: the inbox, handed over once the stream opens.
struct Hand(std::sync::mpsc::Sender<UnboundedSender<StreamMessage>>);

impl StreamPort for Hand {
    fn opened(&self, inbox: UnboundedSender<StreamMessage>) {
        let _ = self.0.send(inbox);
    }
}

fn type_into(inbox: &UnboundedSender<StreamMessage>, text: &str) -> Result<(), String> {
    let (done, answer) = std::sync::mpsc::channel();
    inbox
        .send(StreamMessage {
            text: text.to_owned(),
            done,
        })
        .map_err(|_| "the stream closed".to_owned())?;
    answer
        .recv_timeout(Duration::from_secs(5))
        .map_err(|error| error.to_string())?
        .map_err(|error| error.message)
}

#[test]
fn given_an_open_chat_when_messages_are_typed_then_each_echoes_and_closing_ends_it_ok()
-> Result<(), Failure> {
    let ws = Workspace::new()?;
    ws.request("Talk", "Chat", r#"{"text": "first"}"#, &[], "")?;
    let (opened, inbox) = std::sync::mpsc::channel();
    let sink = Collect::new(RUN_ID);
    let result = std::thread::scope(|scope| {
        let running = scope.spawn(|| {
            ws.run_with(
                "Talk",
                sink.clone(),
                None,
                StreamDeadline::UntilHeaders,
                TIMEOUT_MS,
                Some(Arc::new(Hand(opened))),
            )
        });
        let inbox = inbox
            .recv_timeout(Duration::from_secs(5))
            .expect("the stream opens");
        assert_eq!(type_into(&inbox, r#"{"text": "{{grpc_url}}"}"#), Ok(()));
        let refused = type_into(&inbox, r#"{"text": "#).expect_err("not JSON");
        assert!(
            refused.starts_with("the message is not valid JSON"),
            "{refused}"
        );
        assert_eq!(
            type_into(&inbox, r#"[{"text": "x"}, {"text": "y"}]"#),
            Ok(())
        );
        // End streaming: the stream half-closes and the server ends it.
        drop(inbox);
        running.join().expect("the run thread")
    });

    assert_eq!(result.exit_code, Exit::Ok);
    let received: Vec<Value> = frame_summary(&sink)
        .into_iter()
        .filter(|(event, _)| event == "received")
        .map(|(_, data)| data)
        .collect();
    assert_eq!(
        received,
        [
            json!({ "text": "first" }),
            json!({ "text": ws.server.authority }),
            json!({ "text": "x" }),
            json!({ "text": "y" }),
        ]
    );
    Ok(())
}

#[test]
fn given_a_port_when_a_server_stream_runs_then_it_is_never_opened_for_more() -> Result<(), Failure>
{
    let ws = Workspace::new()?;
    ws.request("Fetch", "Download", r#"{"text": "f"}"#, &[], "")?;
    let (opened, inbox) = std::sync::mpsc::channel();

    let result = ws.run_with(
        "Fetch",
        Collect::new(RUN_ID),
        None,
        StreamDeadline::UntilHeaders,
        TIMEOUT_MS,
        Some(Arc::new(Hand(opened))),
    );

    assert_eq!(result.exit_code, Exit::Ok);
    assert!(inbox.try_recv().is_err());
    Ok(())
}
