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
fn given_a_node_that_never_fired_when_the_run_ends_then_stop_names_the_first_missing_input() {
    let ws = Ws::new();
    ws.write_flow(
        FLOW,
        &flow_doc(
            "stuck",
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
    assert_eq!(outcome.exit_code, Exit::Cli);
    match &outcome.stop {
        StopReason::Stuck { node, port, .. } => {
            assert_eq!(node, "pr0f1le1");
            assert_eq!(port, "requestVariables|pv2");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        outcome.sentence,
        "Profile never ran. Its input \"token\" got no packet because Echo Get Body never emitted \"Failure\"."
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
        "cycle without an await or a source: p0rt4l01 (Portal) → p0rt4l02 (Portal) → p0rt4l01 (Portal)"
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
