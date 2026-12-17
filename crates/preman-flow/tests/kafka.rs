//! Request nodes on Kafka requests, against the in-process fake broker: a producer node, then a
//! consumer node that reads what it wrote and hands the records on (record 124).

mod support;

use indexmap::IndexMap;
use preman_errors::Exit;
use preman_flow::engine::compile_with;
use preman_flow::{FlowRunArgs, KINDS, read_flow};
use preman_kafka_fake::{FakeBroker, FakeBrokerOptions};
use preman_runner::EnvironmentChoice;
use preman_workspace::discover::require_workspace;
use serde_json::json;
use support::{
    REQUEST_TIMEOUT_MS, connection, copy_dir, flow_doc, node, output, repo_root, run, start,
};

const ORDERS: &str = "orders";
const ORDER_PARTITIONS: i32 = 3;
const ENVIRONMENT: &str = "local";
const FLOW: &str = "kafka.flow";
const PRODUCE: &str = "postman/collections/shop/Order Created.request.yaml";
const CONSUME: &str = "postman/collections/shop/Order Read.request.yaml";
/// Reads `orders` from the beginning and keeps the first record with the producer's key.
const CONSUME_REQUEST: &str = "$kind: kafka-request\nname: Order Read\nurl:\n  - \"{{kafkaBrokers}}\"\n\
     mode: consumer\ntopics:\n  - name: orders\nstartPosition:\n  type: beginning\nstopAfter:\n  \
     maxRecords: 1\n  maxDurationMs: 5000\npreman:\n  filter:\n    key: order-1001\norder: 80\n";

/// A Kafka request node for `path`, its brokers fed from the Start input.
fn kafka_node(name: &str, path: &str) -> serde_json::Value {
    node(
        "task/http-request@2",
        json!({
            "element": { "name": name, "path": path },
            "parseBody": "auto",
            "requestVariables": [
                { "id": "v0brk001", "type": "value/reference@2", "kind": "reference", "value": "", "key": "kafkaBrokers" }
            ],
            "ignoreTestResults": false,
        }),
    )
}

#[test]
fn given_a_producer_then_a_consumer_node_when_run_then_the_next_node_sees_the_record_read() {
    let dir = tempfile::tempdir().expect("a temp dir");
    copy_dir(
        &repo_root().join("tests").join("fixtures").join("kafka-ws"),
        dir.path(),
    );
    std::fs::write(dir.path().join(CONSUME), CONSUME_REQUEST).expect("write the consumer");
    let broker = FakeBroker::start(FakeBrokerOptions {
        topics: vec![(ORDERS.to_owned(), ORDER_PARTITIONS)],
        ..FakeBrokerOptions::default()
    })
    .expect("the fake broker starts");
    let doc = flow_doc(
        "produce then consume",
        json!({
            "st4rt001": start(&[("in0brk01", "brokers")]),
            "pr0duce1": kafka_node("Order Created", PRODUCE),
            "c0nsume1": kafka_node("Order Read", CONSUME),
            "0utput01": output(&[("o0read01", "read")]),
        }),
        json!({
            "c0nn0001": connection("st4rt001", "output|in0brk01", "pr0duce1", "requestVariables|v0brk001"),
            "c0nn0002": connection("st4rt001", "output|in0brk01", "c0nsume1", "requestVariables|v0brk001"),
            "c0nn0003": connection("pr0duce1", "success", "c0nsume1", "@"),
            "c0nn0004": connection("c0nsume1", "success", "0utput01", "outputs|o0read01"),
        }),
    );
    let path = dir.path().join("postman").join("flows").join(FLOW);
    std::fs::create_dir_all(path.parent().expect("a flows dir")).expect("create postman/flows");
    std::fs::write(&path, serde_json::to_string_pretty(&doc).expect("render"))
        .expect("write the flow");
    let workspace = require_workspace(&dir.path().to_string_lossy()).expect("the workspace");
    let flow = read_flow(&path).expect("the flow");
    let compiled = compile_with(&flow, &workspace, KINDS, Vec::new()).expect("compiles");

    let outcome = run(
        &compiled,
        &FlowRunArgs {
            environment: EnvironmentChoice::Named(ENVIRONMENT.to_owned()),
            inputs: IndexMap::from([("brokers".to_owned(), json!(broker.address()))]),
            request_timeout_ms: REQUEST_TIMEOUT_MS,
            ..FlowRunArgs::default()
        },
    );

    assert_eq!(outcome.exit_code, Exit::Ok, "{}", outcome.sentence);
    let read = &outcome.outputs["read"];
    assert_eq!(read["status"], json!("READ"));
    let records = read["body"].as_array().expect("the kept records");
    assert_eq!(records.len(), 1, "{read}");
    assert_eq!(records[0]["key"], json!("order-1001"));
    assert_eq!(records[0]["value"]["amount"], json!(1500));
}
