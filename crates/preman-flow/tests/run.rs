//! Flows run for real against the local HTTP server: requests through the runner, Start inputs
//! and scenarios, modules, readiness order, cancel, and the stop sentence the log explains.

mod support;

use std::sync::Arc;
use std::time::Duration;

use indexmap::IndexMap;
use preman_errors::Exit;
use preman_flow::engine::compile;
use preman_flow::wire::{FlowEvent, StopReason, emitted, lineage};
use preman_flow::{FlowPorts, FlowRunArgs, read_flow, run_flow};
use preman_runner::AbortSignal;
use serde_json::{Value, json};
use support::kinds::{AWAIT, TICKS};
use support::{
    Collect, Ws, all_kinds, args, connection, firing_order, flow_doc, hanging_server, node, output,
    request, run, start,
};

const FLOW: &str = "test.flow";
/// How long the cancel test waits for the socket to close once the run has ended.
const CLOSE_WAIT: Duration = Duration::from_secs(5);

/// The shared args with the `user` input `login-profile.flow`'s Output also waits on.
fn login_profile_args() -> FlowRunArgs {
    let mut run_args = args();
    run_args.inputs.insert("user".to_owned(), json!("admin"));
    run_args
}

fn titled(mut value: Value, title: &str) -> Value {
    value["ui"]["title"] = json!(title);
    value
}

#[test]
fn given_an_unknown_node_type_off_the_run_path_when_run_then_the_flow_succeeds() {
    let ws = Ws::new();
    let compiled = ws
        .compile("with-unknown.flow")
        .expect("an unknown type compiles");
    let outcome = run(&compiled, &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert!(
        matches!(outcome.stop, StopReason::Completed { .. }),
        "{:?}",
        outcome.stop
    );
    assert_eq!(outcome.outputs["echo"]["status"], json!(200));
    assert!(
        !firing_order(&outcome.events)
            .iter()
            .any(|node| node == "a1b2c3d4")
    );
}

#[test]
fn given_an_unknown_node_type_on_the_run_path_when_run_then_it_fails_naming_the_node() {
    let ws = Ws::new();
    let doc = flow_doc(
        "unknown on the path",
        json!({
            "st4rt001": start(&[("in0url01", "http_url")]),
            "a1b2c3d4": node("task/foo@1", json!({ "kept": true })),
        }),
        json!({ "c1": connection("st4rt001", "output|in0url01", "a1b2c3d4", "in") }),
    );
    ws.write_flow(FLOW, &doc);
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Cli);
    match &outcome.stop {
        StopReason::NodeFailed { node, error, .. } => {
            assert_eq!(node, "a1b2c3d4");
            assert_eq!(
                error,
                "unsupported node type \"task/foo@1\" (node a1b2c3d4)"
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn given_a_request_element_with_path_and_id_when_resolved_then_path_wins() {
    let ws = Ws::new();
    let dot_postman = ws.root().join(".postman");
    std::fs::create_dir_all(&dot_postman).expect("create .postman");
    std::fs::write(
        dot_postman.join("resources.yaml"),
        "cloudResources:\n  collections:\n    ../postman/collections/admin/Profile.request.yaml: req-profile\n",
    )
    .expect("write resources.yaml");
    let element = |element: Value| {
        let mut request = request("Login", &[]);
        request["config"]["element"] = element;
        request
    };
    let doc = flow_doc(
        "resolution",
        json!({
            "both0001": element(json!({ "path": "postman/collections/admin/Login.request.yaml", "id": "req-profile" })),
            "idonly01": element(json!({ "id": "req-profile", "name": "Login" })),
        }),
        json!({}),
    );
    ws.write_flow(FLOW, &doc);
    let compiled = ws.compile(FLOW).expect("both resolve");
    let title = |id: &str| {
        compiled.nodes[compiled.index(id).expect("the node")]
            .title
            .clone()
    };
    assert_eq!(title("both0001"), "Login");
    assert_eq!(
        title("idonly01"),
        "Profile",
        "an id that resolves beats the name"
    );
}

#[test]
fn given_two_requests_named_alike_when_resolved_by_name_then_both_are_listed() {
    let ws = Ws::new();
    let collections = ws.root().join("postman").join("collections");
    support::copy_dir(&collections.join("admin"), &collections.join("admin-copy"));
    let mut profile = request("Profile", &[]);
    profile["config"]["element"] = json!({ "name": "Profile", "method": "GET" });
    ws.write_flow(
        FLOW,
        &flow_doc("alike", json!({ "pr0f1le1": profile }), json!({})),
    );
    let error = ws.compile(FLOW).expect_err("two candidates");
    assert!(
        error
            .message
            .contains("request \"Profile\" matches 2 requests"),
        "{}",
        error.message
    );
    let listed = error.details.join("\n");
    assert!(
        listed.contains("postman/collections/admin/Profile.request.yaml"),
        "{listed}"
    );
    assert!(
        listed.contains("postman/collections/admin-copy/Profile.request.yaml"),
        "{listed}"
    );
}

#[test]
fn given_request_variables_when_the_request_runs_then_they_are_local_scope() {
    let ws = Ws::new();
    let environment = ws
        .root()
        .join("postman")
        .join("environments")
        .join("QC.environment.yaml");
    let before = std::fs::read_to_string(&environment).expect("the environment");
    let compiled = ws.compile("login-profile.flow").expect("compiles");
    let outcome = run(&compiled, &login_profile_args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    // The environment's token is empty: Profile passed its bearer check on the variable alone.
    assert_eq!(outcome.outputs["profile"]["status"], json!(200));
    assert_eq!(
        outcome.outputs["profile"]["body"]["return_code"],
        json!("OK")
    );
    assert_eq!(
        std::fs::read_to_string(&environment).expect("the environment"),
        before
    );
}

#[test]
fn given_a_start_with_scenario_rows_when_a_scenario_is_chosen_then_its_values_are_the_inputs() {
    let ws = Ws::new();
    let compiled = ws.compile("login-profile.flow").expect("compiles");
    let outcome = run(
        &compiled,
        &FlowRunArgs {
            scenario: Some("guest".to_owned()),
            ..args()
        },
    );
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert_eq!(outcome.outputs["user"], json!("guest"));
    let started = outcome
        .events
        .iter()
        .find_map(|envelope| match &envelope.event {
            FlowEvent::RunStart {
                scenario, inputs, ..
            } => Some((scenario.clone(), inputs.clone())),
            _ => None,
        });
    let (scenario, inputs) = started.expect("a run start");
    assert_eq!(scenario.as_deref(), Some("guest"));
    assert_eq!(
        inputs["http_url"],
        json!(support::http_origin()),
        "--input beats the scenario"
    );

    let error = run_flow(
        &compiled,
        &FlowRunArgs {
            scenario: Some("nobody".to_owned()),
            ..args()
        },
        FlowPorts::default(),
    )
    .expect_err("an unknown scenario");
    assert_eq!(
        error.message,
        "flow \"Login then profile\" has no scenario \"nobody\""
    );
    assert_eq!(error.details, vec!["admin".to_owned(), "guest".to_owned()]);
}

#[test]
fn given_a_module_flow_in_a_folder_when_its_path_is_another_machines_then_the_folder_or_the_name_finds_it()
 {
    let ws = Ws::new();
    let folder = ws.flow_path("Refunds");
    std::fs::create_dir(&folder).expect("a folder of flows");
    std::fs::rename(ws.flow_path("nested.flow"), folder.join("nested.flow")).expect("moved");
    let compiled = ws.compile("with-module.flow").expect("compiles");
    assert_eq!(
        compiled.warnings,
        vec!["module flow \"/Users/someone/Postman/flows/nested.flow\" not found; using postman/flows/Refunds/nested.flow".to_owned()]
    );

    let text = std::fs::read_to_string(ws.flow_path("with-module.flow")).expect("read");
    let elsewhere = "C:\\\\Users\\\\someone\\\\repo\\\\postman\\\\flows\\\\Refunds\\\\nested.flow";
    let pointed = text.replace("/Users/someone/Postman/flows/nested.flow", elsewhere);
    std::fs::write(ws.flow_path("pointed.flow"), pointed).expect("written");
    let compiled = ws.compile("pointed.flow").expect("compiles");
    assert_eq!(
        compiled.warnings,
        vec![
            "module flow \"C:\\Users\\someone\\repo\\postman\\flows\\Refunds\\nested.flow\" not found; using postman/flows/Refunds/nested.flow"
                .to_owned()
        ]
    );

    std::fs::copy(folder.join("nested.flow"), ws.flow_path("nested.flow")).expect("a twin");
    let error = ws
        .compile("with-module.flow")
        .expect_err("two flows of that name");
    assert!(
        error.message.contains(
            "module flow \"/Users/someone/Postman/flows/nested.flow\" not found, and 2 flows have its file name"
        ),
        "{}",
        error.message
    );
}

#[test]
fn given_a_module_node_when_run_then_the_nested_flow_outputs_become_its_ports() {
    let ws = Ws::new();
    let compiled = ws.compile("with-module.flow").expect("compiles");
    assert_eq!(
        compiled.warnings,
        vec!["module flow \"/Users/someone/Postman/flows/nested.flow\" not found; using postman/flows/nested.flow".to_owned()]
    );
    let module = &compiled.nodes[compiled.index("m0dule01").expect("the module")];
    assert!(module.ports.input("inputs|n0url001").is_some());
    assert!(module.ports.output("outputs|n0echo01").is_some());

    let outcome = run(&compiled, &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert_eq!(outcome.outputs["result"]["status"], json!(200));
    assert_eq!(outcome.outputs["result"]["body"]["method"], json!("GET"));
    assert!(
        firing_order(&outcome.events)
            .iter()
            .any(|node| node == "m0dule01/n0echo01")
    );
}

#[test]
fn given_a_module_fired_twice_when_run_then_each_firing_logs_its_nodes_under_its_own_ids() {
    let ws = Ws::new();
    let mut doc: Value = serde_json::from_str(
        &std::fs::read_to_string(ws.root().join("postman/flows/with-module.flow"))
            .expect("the fixture"),
    )
    .expect("json");
    doc["flow"]["nodes"]["m0start1"] = start(&[("m0url001", "http_url"), ("m0url002", "again")]);
    doc["flow"]["connections"]["m0conn03"] =
        connection("m0start1", "output|m0url002", "m0dule01", "inputs|n0url001");
    ws.write_flow("twice.flow", &doc);
    let compiled = ws.compile("twice.flow").expect("compiles");
    let mut twice = args();
    twice
        .inputs
        .insert("again".to_owned(), json!(support::http_origin()));

    let outcome = run(&compiled, &twice);

    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    let order = firing_order(&outcome.events);
    assert!(
        order.iter().any(|node| node == "m0dule01/n0echo01"),
        "{order:?}"
    );
    assert!(
        order.iter().any(|node| node == "m0dule01#2/n0echo01"),
        "{order:?}"
    );
    let firings: Vec<(String, u32)> = outcome
        .events
        .iter()
        .filter_map(|envelope| match &envelope.event {
            FlowEvent::FiringStart { node, firing, .. } => Some((node.clone(), *firing)),
            _ => None,
        })
        .collect();
    let mut unique = firings.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), firings.len(), "{firings:?}");
}

fn two_ready(echo_first: bool) -> Value {
    let to_echo = connection(
        "st4rt001",
        "output|in0url01",
        "ech00001",
        "requestVariables|ev1",
    );
    let to_login = connection(
        "st4rt001",
        "output|in0url01",
        "l0gin001",
        "requestVariables|lv1",
    );
    let connections = if echo_first {
        json!({ "c1": to_echo, "c2": to_login })
    } else {
        json!({ "c1": to_login, "c2": to_echo })
    };
    flow_doc(
        "two ready",
        json!({
            "st4rt001": start(&[("in0url01", "http_url")]),
            "l0gin001": request("Login", &[("lv1", "http_url", "")]),
            "ech00001": request("Echo Get Body", &[("ev1", "http_url", "")]),
        }),
        connections,
    )
}

/// The node of every request event, collapsed to runs: serial requests never interleave.
fn request_runs(events: &[preman_flow::wire::FlowEnvelope]) -> Vec<String> {
    let mut runs: Vec<String> = Vec::new();
    for envelope in events {
        if let FlowEvent::Request { node, .. } = &envelope.event
            && runs.last() != Some(node)
        {
            runs.push(node.clone());
        }
    }
    runs
}

#[test]
fn given_two_ready_requests_when_run_then_they_run_in_readiness_order() {
    let ws = Ws::new();
    for (echo_first, expected) in [
        (true, ["ech00001", "l0gin001"]),
        (false, ["l0gin001", "ech00001"]),
    ] {
        ws.write_flow(FLOW, &two_ready(echo_first));
        let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
        assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
        assert_eq!(
            firing_order(&outcome.events),
            ["st4rt001", expected[0], expected[1]]
        );
        assert_eq!(request_runs(&outcome.events), expected);
    }
}

#[test]
fn given_cancel_when_a_request_is_in_flight_then_the_socket_closes_and_the_run_ends_cancelled() {
    let ws = Ws::new();
    let hanging = hanging_server();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "hangs",
            json!({
                "st4rt001": start(&[("in0url01", "http_url")]),
                "ech00001": request("Echo Get Body", &[("ev1", "http_url", "")]),
            }),
            json!({ "c1": connection("st4rt001", "output|in0url01", "ech00001", "requestVariables|ev1") }),
        ),
    );
    let compiled = ws.compile(FLOW).expect("compiles");
    let signal = AbortSignal::new();
    let canceller = signal.clone();
    let received = hanging.received;
    let watcher = std::thread::spawn(move || {
        let arrived = received.recv_timeout(Duration::from_secs(30)).is_ok();
        canceller.abort();
        arrived
    });
    let mut run_args = args();
    run_args.inputs = IndexMap::from([("http_url".to_owned(), json!(hanging.origin))]);
    let outcome = run_flow(
        &compiled,
        &run_args,
        FlowPorts {
            signal: Some(signal),
            ..FlowPorts::default()
        },
    )
    .expect("the run starts");
    assert!(
        watcher.join().expect("the watcher"),
        "the request reached the server"
    );
    assert!(
        matches!(outcome.stop, StopReason::Cancelled { .. }),
        "{:?}",
        outcome.stop
    );
    assert_eq!(outcome.exit_code, Exit::Transport);
    assert!(
        outcome.sentence.starts_with("Cancelled by you at "),
        "{}",
        outcome.sentence
    );
    assert!(
        hanging.closed.recv_timeout(CLOSE_WAIT).is_ok(),
        "the socket closed"
    );
}

#[test]
fn given_an_await_that_times_out_when_the_run_ends_then_stop_names_the_nearest_miss() {
    let ws = Ws::new();
    let order = |no: &str| json!({ "body": { "order_no": no } });
    ws.write_flow(
        FLOW,
        &flow_doc(
            "ipn",
            json!({
                "t1cks001": titled(node(TICKS, json!({ "items": [order("A10"), order("A11"), order("A12")], "every": 5 })), "Order events"),
                "w41t0001": titled(node(AWAIT, json!({ "path": "body.order_no", "want": "A13" })), "Wait for IPN"),
            }),
            json!({}),
        ),
    );
    let compiled = ws.compile_with(FLOW, &all_kinds()).expect("compiles");
    let sink = Collect::shared();
    let outcome = run_flow(
        &compiled,
        &FlowRunArgs {
            timeout_ms: 1_000,
            ..args()
        },
        FlowPorts {
            sink: Some(Arc::clone(&sink) as Arc<dyn preman_flow::FlowEventSink>),
            ..FlowPorts::default()
        },
    )
    .expect("the run starts");
    assert_eq!(outcome.exit_code, Exit::Transport);
    assert_eq!(
        outcome.sentence,
        "Wait for IPN timed out after 3 callbacks. None had body.order_no \"A13\"; the nearest had \"A12\"."
    );
    assert_eq!(outcome.run_id, "flow-test");
    assert_eq!(
        sink.events.lock().expect("the collector").len(),
        outcome.events.len()
    );
}

#[test]
fn given_a_timeout_and_idle_past_the_clock_when_run_then_the_flow_still_completes() {
    let ws = Ws::new();
    let outcome = run(
        &ws.compile("login-profile.flow").expect("compiles"),
        &FlowRunArgs {
            timeout_ms: u64::MAX,
            idle_ms: u64::MAX,
            ..login_profile_args()
        },
    );
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert!(
        matches!(outcome.stop, StopReason::Completed { .. }),
        "{:?}",
        outcome.stop
    );
}

#[test]
fn given_a_branch_fed_only_by_a_failure_when_the_request_succeeds_then_the_branch_is_skipped_to_the_end()
 {
    let ws = Ws::new();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "failure branch",
            json!({
                "st4rt001": start(&[("in0url01", "http_url")]),
                "ech00001": request("Echo Get Body", &[("ev1", "http_url", "")]),
                "l0gin001": request("Login", &[("lv1", "http_url", "")]),
                "pr0f1le1": request("Profile", &[("pv1", "http_url", ""), ("pv2", "token", "body.data.token")]),
                "0utput01": output(&[("o1", "profile")]),
            }),
            json!({
                "c1": connection("st4rt001", "output|in0url01", "ech00001", "requestVariables|ev1"),
                "c2": connection("ech00001", "failure", "l0gin001", "requestVariables|lv1"),
                "c3": connection("st4rt001", "output|in0url01", "pr0f1le1", "requestVariables|pv1"),
                "c4": connection("l0gin001", "success", "pr0f1le1", "requestVariables|pv2"),
                "c5": connection("pr0f1le1", "success", "0utput01", "outputs|o1"),
            }),
        ),
    );
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    let skipped: Vec<&str> = outcome
        .events
        .iter()
        .filter_map(|envelope| match &envelope.event {
            FlowEvent::Skipped { node, .. } => Some(node.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(skipped, ["l0gin001", "pr0f1le1", "0utput01"]);
}

#[test]
fn given_a_node_that_never_fired_when_the_run_ends_then_stop_names_the_first_missing_input() {
    let ws = Ws::new();
    // The inner flow's Output sits on a failure branch: the request succeeds, so the module
    // ends without a packet on its port and nothing downstream hears of it.
    ws.write_flow(
        "inner.flow",
        &flow_doc(
            "inner",
            json!({
                "n0start1": start(&[("n0url001", "http_url")]),
                "n0ech001": request("Echo Get Body", &[("ev1", "http_url", "")]),
                "n0out001": output(&[("n0echo01", "echo")]),
            }),
            json!({
                "c1": connection("n0start1", "output|n0url001", "n0ech001", "requestVariables|ev1"),
                "c2": connection("n0ech001", "failure", "n0out001", "outputs|n0echo01"),
            }),
        ),
    );
    ws.write_flow(
        FLOW,
        &flow_doc(
            "stuck",
            json!({
                "st4rt001": start(&[("in0url01", "http_url")]),
                "m0dule01": titled(module("inner.flow"), "Inner"),
                "pr0f1le1": request("Profile", &[("pv1", "http_url", ""), ("pv2", "token", "body.data.token")]),
                "0utput01": output(&[("o1", "profile")]),
            }),
            json!({
                "c1": connection("st4rt001", "output|in0url01", "m0dule01", "inputs|n0url001"),
                "c3": connection("st4rt001", "output|in0url01", "pr0f1le1", "requestVariables|pv1"),
                "c4": connection("m0dule01", "outputs|n0echo01", "pr0f1le1", "requestVariables|pv2"),
                "c5": connection("pr0f1le1", "success", "0utput01", "outputs|o1"),
            }),
        ),
    );
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Cli, "{}", outcome.sentence);
    match &outcome.stop {
        StopReason::Stuck { node, port, .. } => {
            assert_eq!(node, "pr0f1le1");
            assert_eq!(port, "requestVariables|pv2");
        }
        other => panic!("{other:?}"),
    }
    assert!(
        outcome.sentence.starts_with(
            "Profile never ran. Its input \"token\" got no packet because Inner never emitted "
        ),
        "{}",
        outcome.sentence
    );
}

#[test]
fn given_an_emitted_packet_when_lineage_is_walked_then_it_reaches_the_start_input() {
    let ws = Ws::new();
    let outcome = run(
        &ws.compile("login-profile.flow").expect("compiles"),
        &login_profile_args(),
    );
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    let profile = outcome
        .events
        .iter()
        .find_map(|envelope| match &envelope.event {
            FlowEvent::Emit {
                node, port, packet, ..
            } if node == "pr0f1le1" && port == "success" => Some(packet.id),
            _ => None,
        })
        .expect("Profile emitted");
    let ancestors: Vec<(String, String)> = lineage(&outcome.events, profile)
        .into_iter()
        .filter_map(|id| {
            emitted(&outcome.events, id).map(|(node, port, _)| (node.clone(), port.clone()))
        })
        .collect();
    assert!(
        ancestors.contains(&("l0gin001".to_owned(), "success".to_owned())),
        "{ancestors:?}"
    );
    assert!(
        ancestors.contains(&("st4rt001".to_owned(), "output|in0url01".to_owned())),
        "{ancestors:?}"
    );
    assert!(outcome.packets.contains_key(&profile));
}

#[test]
fn given_a_flow_with_several_problems_when_compiled_then_every_error_is_listed_in_node_order() {
    let ws = Ws::new();
    let mut missing = request("Login", &[]);
    missing["config"]["element"] = json!({ "path": "postman/collections/admin/Nope.request.yaml" });
    ws.write_flow(
        FLOW,
        &flow_doc(
            "broken",
            json!({
                "p0rt4l01": node("portal/in@1", json!({})),
                "n0pe0001": missing,
                "0utput01": output(&[]),
            }),
            json!({ "c1": connection("p0rt4l01", "out", "0utput01", "outputs|zzz") }),
        ),
    );
    let error = ws.compile(FLOW).expect_err("three problems");
    assert_eq!(error.message, "flow \"broken\" has 3 problems");
    let nodes: Vec<&str> = error
        .details
        .iter()
        .map(|line| {
            ["p0rt4l01", "n0pe0001", "c1"]
                .into_iter()
                .find(|id| {
                    line.starts_with(&format!("node {id} "))
                        || line.starts_with(&format!("connection {id} "))
                })
                .unwrap_or(line)
        })
        .collect();
    assert_eq!(nodes, ["p0rt4l01", "n0pe0001", "c1"], "{:?}", error.details);
    assert!(
        error.details[2].contains("has no input port \"outputs|zzz\""),
        "{}",
        error.details[2]
    );
}

#[test]
fn given_portals_feeding_each_other_when_compiled_then_the_cycle_is_listed() {
    let ws = Ws::new();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "loop",
            json!({
                "p0rt4l01": node("portal/in@1", json!({})),
                "p0rt4l02": node("portal/in@1", json!({})),
            }),
            json!({
                "c1": connection("p0rt4l01", "out", "p0rt4l02", "in"),
                "c2": connection("p0rt4l02", "out", "p0rt4l01", "in"),
            }),
        ),
    );
    let error = ws.compile(FLOW).expect_err("a cycle");
    assert_eq!(
        error.message,
        "cycle without an await, a source or a branch out of it: p0rt4l01 (Portal) → p0rt4l02 (Portal) → p0rt4l01 (Portal)"
    );
}

#[test]
fn given_the_fixture_flows_when_read_then_each_keeps_its_postman_envelope() {
    for name in [
        "login-profile.flow",
        "nested.flow",
        "with-module.flow",
        "with-unknown.flow",
    ] {
        let flow = read_flow(
            &support::fixture_http_ws()
                .join("postman")
                .join("flows")
                .join(name),
        )
        .expect("reads");
        assert_eq!(
            flow.doc["_postman_exported_using"],
            json!("Postman/Local Mode"),
            "{name}"
        );
        let ws = Ws::new();
        compile(&flow, &ws.workspace).expect("compiles against the fixture workspace");
    }
}

/// An origin nothing listens on: a request to it fails at once.
const DEAD_ORIGIN: &str = "http://127.0.0.1:9";

/// `Echo Get Body` with one passing and one failing test, both after a 200.
const FAILING_ECHO: &str = r#"$kind: http-request
name: Echo Get Body
url: "{{http_url}}/echo"
method: GET
auth:
  type: noauth
scripts:
  - type: afterResponse
    language: text/javascript
    code: |-
      pm.test("the echo answers", function () {
        pm.response.to.have.status(200);
      });
      pm.test("the echo says no", function () {
        pm.expect(pm.response.json().method).to.equal("POST");
      });
order: 40
"#;

fn dead_args() -> FlowRunArgs {
    let mut dead = args();
    dead.inputs = IndexMap::from([("http_url".to_owned(), json!(DEAD_ORIGIN))]);
    dead
}

#[test]
fn given_a_request_failing_inside_a_module_when_run_then_the_stop_names_the_node_inside() {
    let ws = Ws::new();
    let outcome = run(
        &ws.compile("with-module.flow").expect("compiles"),
        &dead_args(),
    );
    assert_eq!(outcome.exit_code, Exit::Transport, "{}", outcome.sentence);
    match &outcome.stop {
        StopReason::NodeFailed { node, title, .. } => {
            assert_eq!(node, "m0dule01/n0echo01");
            assert_eq!(title, "Echo Get Body");
        }
        other => panic!("{other:?}"),
    }
    assert!(
        outcome.sentence.starts_with("Echo Get Body failed: "),
        "{}",
        outcome.sentence
    );
}

#[test]
fn given_a_request_whose_test_fails_when_run_then_the_stop_counts_its_tests_and_exits_four() {
    let ws = Ws::new();
    // A 4xx is a business failure before any test counts, so the failing test answers 200.
    std::fs::write(
        ws.root()
            .join("postman/collections/admin/Echo Get Body.request.yaml"),
        FAILING_ECHO,
    )
    .expect("write the request");
    ws.write_flow(
        FLOW,
        &flow_doc(
            "tests-failed",
            json!({
                "st4rt001": start(&[("in0url01", "http_url")]),
                "ech00001": request("Echo Get Body", &[("ev1", "http_url", "")]),
            }),
            json!({
                "c1": connection("st4rt001", "output|in0url01", "ech00001", "requestVariables|ev1"),
            }),
        ),
    );
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Test, "{}", outcome.sentence);
    match &outcome.stop {
        StopReason::TestsFailed {
            node,
            failed,
            total,
            first,
            ..
        } => {
            assert_eq!(node, "ech00001");
            assert_eq!((*failed, *total), (1, 2));
            assert_eq!(
                first.as_ref().map(|test| test.name.as_str()),
                Some("the echo says no")
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn given_a_request_hanging_inside_a_module_when_the_run_times_out_then_the_node_inside_is_named() {
    let ws = Ws::new();
    let hanging = hanging_server();
    let mut run_args = args();
    run_args.inputs = IndexMap::from([("http_url".to_owned(), json!(hanging.origin))]);
    run_args.timeout_ms = 500;
    let outcome = run(
        &ws.compile("with-module.flow").expect("compiles"),
        &run_args,
    );
    assert_eq!(outcome.exit_code, Exit::Transport, "{}", outcome.sentence);
    match &outcome.stop {
        StopReason::Timeout { running, .. } => {
            let running: Vec<&str> = running.iter().map(|name| name.node.as_str()).collect();
            assert_eq!(running, ["m0dule01/n0echo01"]);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn given_until_output_when_an_output_fires_then_the_run_ends_without_waiting_on_the_rest() {
    let ws = Ws::new();
    let hanging = hanging_server();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "output first",
            json!({
                "st4rt001": start(&[("in0url01", "http_url"), ("in0usr01", "user")]),
                "ech00001": request("Echo Get Body", &[("ev1", "http_url", "")]),
                "0utput01": output(&[("o0user01", "user")]),
            }),
            json!({
                "c1": connection("st4rt001", "output|in0url01", "ech00001", "requestVariables|ev1"),
                "c2": connection("st4rt001", "output|in0usr01", "0utput01", "outputs|o0user01"),
            }),
        ),
    );
    let compiled = ws.compile(FLOW).expect("compiles");
    let mut run_args = args();
    run_args.inputs = IndexMap::from([
        ("http_url".to_owned(), json!(hanging.origin)),
        ("user".to_owned(), json!("admin")),
    ]);
    run_args.timeout_ms = 30_000;
    run_args.until_output = true;
    let outcome = run(&compiled, &run_args);
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert!(
        matches!(outcome.stop, StopReason::Completed { .. }),
        "{:?}",
        outcome.stop
    );
    assert_eq!(outcome.outputs["user"], json!("admin"));
}

#[test]
fn given_a_wired_failure_port_when_the_request_fails_then_the_failure_flows_on_and_the_run_passes()
{
    let ws = Ws::new();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "failure routed",
            json!({
                "st4rt001": start(&[("in0url01", "http_url")]),
                "ech00001": request("Echo Get Body", &[("ev1", "http_url", "")]),
                "0utput01": output(&[("o0fail01", "failed")]),
            }),
            json!({
                "c1": connection("st4rt001", "output|in0url01", "ech00001", "requestVariables|ev1"),
                "c2": connection("ech00001", "failure", "0utput01", "outputs|o0fail01"),
            }),
        ),
    );
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &dead_args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    let error = outcome.outputs["failed"]["error"]
        .as_str()
        .expect("the failure's error");
    assert!(error.contains("ECONNREFUSED"), "{error}");
}

#[test]
fn given_two_scenarios_with_one_name_when_run_by_it_then_both_are_listed_and_neither_runs() {
    let ws = Ws::new();
    let mut doc: Value = serde_json::from_str(
        &std::fs::read_to_string(ws.flow_path("login-profile.flow")).expect("the fixture"),
    )
    .expect("json");
    let mut twin = doc["flow"]["scenarios"]["sc0guest"].clone();
    twin["name"] = json!("admin");
    doc["flow"]["scenarios"]["sc0twin1"] = twin;
    ws.write_flow(FLOW, &doc);
    let compiled = ws.compile(FLOW).expect("compiles");
    let by_name = FlowRunArgs {
        scenario: Some("admin".to_owned()),
        ..args()
    };
    let error = run_flow(&compiled, &by_name, FlowPorts::default()).expect_err("ambiguous");
    assert_eq!(
        error.message,
        "flow \"Login then profile\" has 2 scenarios named \"admin\"; name one by its id"
    );
    assert_eq!(
        error.details,
        vec!["sc0admin".to_owned(), "sc0twin1".to_owned()]
    );
    let by_id = FlowRunArgs {
        scenario: Some("sc0twin1".to_owned()),
        ..login_profile_args()
    };
    assert!(run_flow(&compiled, &by_id, FlowPorts::default()).is_ok());
}

fn module(flow_id: &str) -> Value {
    node("system/module@1", json!({ "flowId": flow_id }))
}

#[test]
fn given_flows_whose_modules_include_each_other_when_compiled_then_the_chain_is_named() {
    let ws = Ws::new();
    ws.write_flow(
        "a.flow",
        &flow_doc("a", json!({ "m0dulea1": module("b.flow") }), json!({})),
    );
    ws.write_flow(
        "b.flow",
        &flow_doc("b", json!({ "m0duleb1": module("a.flow") }), json!({})),
    );
    let error = ws.compile("a.flow").expect_err("a cycle");
    let said = format!("{} {}", error.message, error.details.join(" "));
    assert!(
        said.contains("module flows include each other: a.flow → b.flow → a.flow"),
        "{said}"
    );
}

#[test]
fn given_a_module_naming_a_flow_outside_the_workspace_when_compiled_then_it_is_refused() {
    let ws = Ws::new();
    let elsewhere = tempfile::tempdir().expect("a temp dir");
    let stray = elsewhere.path().join("stray.flow");
    std::fs::copy(ws.flow_path("nested.flow"), &stray).expect("a flow outside");
    ws.write_flow(
        FLOW,
        &flow_doc(
            "outside",
            json!({ "m0dule01": module(&stray.to_string_lossy()) }),
            json!({}),
        ),
    );
    let error = ws.compile(FLOW).expect_err("outside the workspace");
    let said = format!("{} {}", error.message, error.details.join(" "));
    assert!(said.contains("is outside the workspace"), "{said}");
}

#[test]
fn given_two_modules_on_one_flow_when_compiled_and_run_then_both_work() {
    let ws = Ws::new();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "two modules",
            json!({
                "st4rt001": start(&[("in0url01", "http_url")]),
                "m0dule01": module("nested.flow"),
                "m0dule02": module("nested.flow"),
                "0utput01": output(&[("o0one001", "one"), ("o0two001", "two")]),
            }),
            json!({
                "c1": connection("st4rt001", "output|in0url01", "m0dule01", "inputs|n0url001"),
                "c2": connection("st4rt001", "output|in0url01", "m0dule02", "inputs|n0url001"),
                "c3": connection("m0dule01", "outputs|n0echo01", "0utput01", "outputs|o0one001"),
                "c4": connection("m0dule02", "outputs|n0echo01", "0utput01", "outputs|o0two001"),
            }),
        ),
    );
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    assert_eq!(outcome.outputs["one"]["status"], json!(200));
    assert_eq!(outcome.outputs["two"]["status"], json!(200));
}

#[test]
fn given_a_string_holding_empty_text_when_compiled_then_it_is_a_value_not_a_missing_field() {
    let ws = Ws::new();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "empty value",
            json!({ "v4lue001": node("TYPE_STRING", json!({ "value": "" })) }),
            json!({}),
        ),
    );
    assert!(ws.compile(FLOW).is_ok());
}

#[test]
fn given_a_node_moved_when_compiled_then_the_graph_hash_holds_and_a_config_change_moves_it() {
    let ws = Ws::new();
    let path = ws.flow_path("login-profile.flow");
    let mut doc: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("the fixture")).expect("json");
    let hash = |doc: &Value| {
        ws.write_flow(FLOW, doc);
        ws.compile(FLOW).expect("compiles").graph_hash
    };
    let before = hash(&doc);
    doc["flow"]["nodes"]["l0gin001"]["pos"] = json!({ "x": 9999, "y": -9999 });
    assert_eq!(hash(&doc), before, "a move keeps the hash");
    doc["flow"]["nodes"]["l0gin001"]["config"]["ignoreTestResults"] = json!(true);
    assert_ne!(hash(&doc), before, "a config change moves it");
}

/// More requests in one run than the body store's LRU holds responses.
const MANY_REQUESTS: usize = 24;
/// A request whose echo is longer than a packet's preview: the query comes back in the body.
const LONG_ECHO: &str = "Long Echo";
/// How much the long echo's query pads its answer.
const LONG_ECHO_PAD: usize = 600;

#[test]
fn given_more_requests_than_the_body_store_holds_when_run_then_every_long_packet_reads_whole() {
    let ws = Ws::new();
    std::fs::write(
        ws.root()
            .join(format!("postman/collections/admin/{LONG_ECHO}.request.yaml")),
        format!(
            "$kind: http-request\nname: {LONG_ECHO}\nurl: \"{{{{http_url}}}}/echo?pad={}\"\nmethod: GET\n",
            "x".repeat(LONG_ECHO_PAD)
        ),
    )
    .expect("write the request");
    let mut nodes = serde_json::Map::new();
    let mut connections = serde_json::Map::new();
    nodes.insert("st4rt001".to_owned(), start(&[("in0url01", "http_url")]));
    for at in 0..MANY_REQUESTS {
        let id = format!("req{at:05}");
        nodes.insert(id.clone(), request(LONG_ECHO, &[("url", "http_url", "")]));
        connections.insert(
            format!("u{at:07}"),
            connection("st4rt001", "output|in0url01", &id, "requestVariables|url"),
        );
        if at > 0 {
            let before = format!("req{:05}", at - 1);
            connections.insert(
                format!("t{at:07}"),
                connection(&before, "success", &id, "@"),
            );
        }
    }
    ws.write_flow(
        FLOW,
        &flow_doc("many", Value::Object(nodes), Value::Object(connections)),
    );
    let bodies = Arc::new(std::sync::Mutex::new(preman_runner::BodyStore::new()));
    let ports = FlowPorts {
        bodies: Some(Arc::clone(&bodies)),
        ..FlowPorts::default()
    };
    let outcome = run_flow(&ws.compile(FLOW).expect("compiles"), &args(), ports).expect("runs");
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    let long: Vec<_> = outcome
        .events
        .iter()
        .filter_map(|envelope| match &envelope.event {
            FlowEvent::Emit { port, packet, .. } if port == "success" => Some(packet),
            _ => None,
        })
        .filter(|packet| packet.bytes > preman_flow::wire::PACKET_PREVIEW_BYTES as u64)
        .collect();
    assert_eq!(
        long.len(),
        MANY_REQUESTS,
        "every response is longer than its preview"
    );
    let mut store = bodies.lock().expect("the store");
    for packet in long {
        let handle = packet
            .body_handle
            .as_deref()
            .expect("a long packet has a handle");
        let whole = store
            .window(handle, 0, packet.bytes)
            .expect("still kept")
            .text;
        let value: Value = serde_json::from_str(&whole).expect("whole JSON");
        assert_eq!(Some(&value), outcome.packets.get(&packet.id));
    }
}

/// The `Resolved` event of `node`'s first firing, and where it sits among the run's events.
fn resolved_of<'a>(
    events: &'a [preman_flow::wire::FlowEnvelope],
    node: &str,
) -> Option<(usize, &'a [preman_flow::wire::ResolvedInput])> {
    events
        .iter()
        .enumerate()
        .find_map(|(at, envelope)| match &envelope.event {
            FlowEvent::Resolved {
                node: seen, values, ..
            } if seen == node => Some((at, values.as_slice())),
            _ => None,
        })
}

#[test]
fn given_a_variable_reading_a_path_when_run_then_the_firing_tells_what_it_read_before_it_sends() {
    let ws = Ws::new();
    let outcome = run(
        &ws.compile("login-profile.flow").expect("compiles"),
        &login_profile_args(),
    );
    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    let (at, values) = resolved_of(&outcome.events, "pr0f1le1").expect("profile told its inputs");
    let token = values
        .iter()
        .find(|value| value.name == "token")
        .expect("the token variable");
    assert_eq!(token.port, "requestVariables|v0tok001");
    assert_eq!(token.path.as_deref(), Some("body.data.token"));
    assert_eq!(token.miss, None);
    let read: Value =
        serde_json::from_str(&token.value.as_ref().expect("a value").preview).expect("json");
    let login = outcome
        .events
        .iter()
        .find_map(|envelope| match &envelope.event {
            FlowEvent::Emit { node, packet, .. } if node == "l0gin001" => {
                Some(packet.preview.clone())
            }
            _ => None,
        })
        .expect("login answered");
    let login: Value = serde_json::from_str(&login).expect("json");
    assert_eq!(read, login["body"]["data"]["token"]);
    let url = values
        .iter()
        .find(|value| value.name == "http_url")
        .expect("the url variable");
    assert_eq!(url.path, None, "it takes the whole packet");
    let sent = outcome
        .events
        .iter()
        .position(|envelope| {
            matches!(&envelope.event, FlowEvent::Request { node, .. } if node == "pr0f1le1")
        })
        .expect("profile sent");
    assert!(at < sent, "told before the request went");
}

#[test]
fn given_a_path_the_packet_lacks_when_run_then_the_firing_tells_the_miss_and_fails_on_it() {
    let ws = Ws::new();
    let doc = flow_doc(
        "a path that finds nothing",
        json!({
            "st4rt001": start(&[("in0url01", "http_url")]),
            "l0gin001": request("Login", &[("v0url001", "http_url", "")]),
            "pr0f1le1": request("Profile", &[
                ("v0url002", "http_url", ""),
                ("v0tok001", "token", "body.data.nothing"),
            ]),
        }),
        json!({
            "c1": connection("st4rt001", "output|in0url01", "l0gin001", "requestVariables|v0url001"),
            "c2": connection("st4rt001", "output|in0url01", "pr0f1le1", "requestVariables|v0url002"),
            "c3": connection("l0gin001", "success", "pr0f1le1", "requestVariables|v0tok001"),
        }),
    );
    ws.write_flow(FLOW, &doc);
    let outcome = run(&ws.compile(FLOW).expect("compiles"), &args());
    let (_, values) = resolved_of(&outcome.events, "pr0f1le1").expect("profile told its inputs");
    let token = values
        .iter()
        .find(|value| value.name == "token")
        .expect("the token variable");
    assert_eq!(token.value, None);
    let miss = token.miss.clone().expect("the miss");
    assert_eq!(
        miss,
        "request variable \"token\": the packet has nothing at \"body.data.nothing\""
    );
    assert!(
        values
            .iter()
            .any(|value| value.name == "http_url" && value.value.is_some()),
        "the variable it found is told too"
    );
    match &outcome.stop {
        StopReason::NodeFailed { node, error, .. } => {
            assert_eq!(node, "pr0f1le1");
            assert_eq!(error, &miss);
        }
        other => panic!("{other:?}"),
    }
}
