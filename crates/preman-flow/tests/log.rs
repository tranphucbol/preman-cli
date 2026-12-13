//! A run's events read as log sentences: what the CLI prints and the reporters build on.

mod support;

use preman_flow::inspect;
use preman_flow::log::{Digest, Names, Tone, offset, rows};
use preman_flow::read_flow;
use preman_flow::wire::FiringStatus;
use serde_json::json;
use support::{Ws, args, run};

#[test]
fn given_a_run_when_read_as_a_log_then_each_firing_is_one_sentence_with_its_outcome() {
    let ws = Ws::new();
    let compiled = ws.compile("login-profile.flow").expect("compiles");
    let mut run_args = args();
    run_args.inputs.insert("user".to_owned(), json!("admin"));
    let outcome = run(&compiled, &run_args);

    let read = rows(&outcome.events);
    let digest = Digest::of(&outcome.events);
    assert_eq!(read.len(), digest.firings.len(), "{read:#?}");
    assert!(
        digest
            .firings
            .iter()
            .all(|firing| firing.status == Some(FiringStatus::Ok))
    );
    let login = read
        .iter()
        .find(|row| row.node == "l0gin001")
        .expect("Login's row");
    assert!(login.detail.starts_with("POST http://"), "{login:?}");
    assert!(login.detail.contains("  200 · "), "{login:?}");
    assert_eq!(login.tone, Tone::Ok);
    let start = read
        .iter()
        .find(|row| row.node == "st4rt001")
        .expect("Start's row");
    assert!(start.detail.contains("user=admin"), "{start:?}");

    let flow = read_flow(&compiled.path).expect("the flow");
    let view = inspect(&flow, &compiled.workspace);
    assert_eq!(view.node(&login.node), "Login");
    assert_eq!(view.node("n0wh3re1"), "n0wh3re1");
    // t_ms is measured, so a slow runner can start Login well past +0.0; only its sign is fixed.
    assert!(login.t_ms >= 0.0, "{login:?}");
    assert_eq!(offset(18.0), "+0.018");
    assert_eq!(offset(1_250.0), "+1.250");
}

#[test]
fn given_a_failing_request_when_read_as_a_log_then_its_row_says_why() {
    let ws = Ws::new();
    let compiled = ws.compile("login-profile.flow").expect("compiles");
    let mut run_args = args();
    run_args.inputs.insert("user".to_owned(), json!("admin"));
    run_args
        .inputs
        .insert("http_url".to_owned(), json!("http://127.0.0.1:9"));
    let outcome = run(&compiled, &run_args);

    let read = rows(&outcome.events);
    let login = read
        .iter()
        .find(|row| row.node == "l0gin001")
        .expect("Login's row");
    assert_eq!(login.tone, Tone::Danger, "{login:?}");
    assert_eq!(login.outcome, "failed", "{login:?}");
    assert!(login.detail.contains("ECONNREFUSED"), "{login:?}");
}
