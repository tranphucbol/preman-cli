//! The node-kind contract, checked over every registered kind and the test-only ones: a new kind
//! that breaks it fails here before anything else notices.

mod support;

use std::collections::HashSet;

use preman_flow::FlowRunArgs;
use preman_flow::kind::{Behaviour, FieldKind, KindDescriptor, NodeKind, PortSource};
use preman_flow::wire::{FiringStatus, FlowEvent, StopReason};
use serde_json::{Value, json};
use support::{Ws, all_kinds, flow_doc, node, run};

const NODE_ID: &str = "k1nd0001";
const FLOW: &str = "kind.flow";
/// Rewrites the committed snapshot instead of comparing against it.
const BLESS: &str = "PREMAN_BLESS";
const SNAPSHOT: &str = "tests/kinds.snapshot.json";
/// Short enough to keep the suite quick, long enough for a debug build to start the node.
const IDLE_MS: u64 = 200;
const SAMPLE_DURATION_MS: u64 = 50;

/// A value each field kind accepts, so a kind compiles with every required field filled.
fn sample(kind: &FieldKind) -> Value {
    match kind {
        FieldKind::Text | FieldKind::Template | FieldKind::ConnectionRef => json!("sample"),
        FieldKind::Number => json!(1),
        FieldKind::Duration => json!(SAMPLE_DURATION_MS),
        FieldKind::Bool | FieldKind::Layered => json!(false),
        FieldKind::Choice { options, .. } => {
            json!(options.first().map(|option| option.to_string()))
        }
        FieldKind::RequestRef => json!({ "path": "postman/collections/admin/Login.request.yaml" }),
        FieldKind::FlowRef => json!("nested.flow"),
        FieldKind::EnvironmentRef => json!("QC"),
        FieldKind::Json | FieldKind::KeyValues => json!([]),
        FieldKind::Schema => json!({ "type": "object" }),
        FieldKind::Code { .. } => json!("true"),
        FieldKind::CodeList { title, code, .. } => {
            json!([{ "id": "case0001", title.as_ref(): "Sample", code.as_ref(): "true" }])
        }
        FieldKind::PathRef => json!("body"),
        FieldKind::Date => json!("2026-12-07"),
        FieldKind::DateTime => json!("2026-12-07T09:30"),
        // The node itself: not the kind the field wants, so the flow names that, never a
        // missing field.
        FieldKind::NodeRef { .. } => json!(NODE_ID),
        FieldKind::ConfigRef => json!("@global/sample"),
    }
}

fn sample_config(descriptor: &KindDescriptor, skip: Option<&str>) -> Value {
    let mut config = serde_json::Map::new();
    for field in descriptor.fields.iter() {
        if skip == Some(field.key.as_ref()) {
            continue;
        }
        config.insert(field.key.to_string(), sample(&field.kind));
    }
    Value::Object(config)
}

fn one_node_flow(ws: &Ws, kind: &dyn NodeKind, skip: Option<&str>) {
    let descriptor = kind.descriptor();
    let doc = flow_doc(
        descriptor.title.as_ref(),
        json!({ NODE_ID: node(descriptor.type_id.as_ref(), sample_config(descriptor, skip)) }),
        json!({}),
    );
    ws.write_flow(FLOW, &doc);
}

/// Postman's own built-in blocks are named in capitals, `TYPE_STRING`, with no namespace.
fn is_postman_constant(type_id: &str) -> bool {
    !type_id.is_empty()
        && type_id
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

fn is_name(part: &str) -> bool {
    part.chars()
        .next()
        .is_some_and(|first| first.is_ascii_lowercase())
        && part
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

#[test]
fn given_every_kind_when_described_then_the_type_id_is_namespace_name_at_version() {
    for kind in all_kinds() {
        let type_id = kind.descriptor().type_id.as_ref();
        let valid = is_postman_constant(type_id)
            || type_id.split_once('/').is_some_and(|(namespace, rest)| {
                rest.split_once('@').is_some_and(|(name, version)| {
                    is_name(namespace)
                        && is_name(name)
                        && !version.is_empty()
                        && version.chars().all(|c| c.is_ascii_digit())
                })
            });
        assert!(
            valid,
            "{type_id} is neither <namespace>/<name>@<version> nor a Postman constant"
        );
    }
}

#[test]
fn given_every_kind_when_described_then_port_ids_are_unique() {
    for kind in all_kinds() {
        let descriptor = kind.descriptor();
        for ports in [&descriptor.inputs, &descriptor.outputs] {
            let mut seen = HashSet::new();
            for port in ports.iter() {
                assert!(
                    seen.insert(port.id.as_ref()),
                    "{}: port {} twice",
                    descriptor.type_id,
                    port.id
                );
            }
        }
        let type_ids: Vec<_> = all_kinds()
            .iter()
            .map(|kind| kind.descriptor().type_id.clone())
            .collect();
        assert_eq!(
            type_ids
                .iter()
                .filter(|id| **id == descriptor.type_id)
                .count(),
            1,
            "{} registered twice",
            descriptor.type_id
        );
    }
}

#[test]
fn given_a_summary_field_when_described_then_it_names_one_of_the_kinds_fields() {
    for kind in all_kinds() {
        let descriptor = kind.descriptor();
        if let Some(key) = &descriptor.summary_field {
            assert!(
                descriptor.fields.iter().any(|field| field.key == *key),
                "{}: summary field {key} is not a field",
                descriptor.type_id
            );
        }
    }
}

#[test]
fn given_entry_modes_when_described_then_they_belong_to_a_key_values_field() {
    for kind in all_kinds() {
        let descriptor = kind.descriptor();
        for ports in descriptor.dynamic_ports.iter() {
            let (Some(_), PortSource::ConfigList { list, .. }) = (&ports.modes, &ports.source)
            else {
                continue;
            };
            assert!(
                descriptor
                    .fields
                    .iter()
                    .any(|field| field.key == *list && field.kind == FieldKind::KeyValues),
                "{}: entry modes on {list}, which is not a key-values field",
                descriptor.type_id
            );
        }
    }
}

#[test]
fn given_every_kind_when_its_default_config_compiles_then_no_required_field_is_missing_from_the_error()
 {
    let ws = Ws::new();
    let kinds = all_kinds();
    for kind in &kinds {
        one_node_flow(&ws, *kind, None);
        let compiled = ws.compile_with(FLOW, &kinds);
        if let Err(error) = &compiled {
            let text = format!("{}\n{}", error.message, error.details.join("\n"));
            assert!(
                !text.contains("required field"),
                "{}: {text}",
                kind.descriptor().type_id
            );
            // A kind may still refuse a node on its own (a required input with nothing wired);
            // it may never do so for want of a field the sample filled.
            for field in kind.descriptor().fields.iter() {
                assert!(
                    !text.contains(&format!("\"{}\" is missing", field.key)),
                    "{text}"
                );
            }
        }
    }
}

#[test]
fn given_every_kind_when_a_required_field_is_missing_then_the_error_names_it() {
    let ws = Ws::new();
    let kinds = all_kinds();
    for kind in &kinds {
        for field in kind
            .descriptor()
            .fields
            .iter()
            .filter(|field| field.required)
        {
            one_node_flow(&ws, *kind, Some(field.key.as_ref()));
            let error = ws.compile_with(FLOW, &kinds).expect_err(&format!(
                "{} without {}",
                kind.descriptor().type_id,
                field.key
            ));
            let text = format!("{}\n{}", error.message, error.details.join("\n"));
            assert!(
                text.contains(&format!("node {NODE_ID} ("))
                    && text.contains(&format!("required field \"{}\" is missing", field.key)),
                "{}: {text}",
                kind.descriptor().type_id
            );
        }
    }
}

#[test]
fn given_every_source_when_the_run_stops_then_fire_returns() {
    let ws = Ws::new();
    let kinds = all_kinds();
    let sources: Vec<_> = kinds
        .iter()
        .filter(|kind| kind.descriptor().behaviour == Behaviour::Source)
        .collect();
    assert!(!sources.is_empty(), "the test kinds include a source");
    for kind in sources {
        one_node_flow(&ws, *kind, None);
        let compiled = ws.compile_with(FLOW, &kinds).expect("the source compiles");
        let args = FlowRunArgs {
            idle_ms: IDLE_MS,
            ..support::args()
        };
        let outcome = run(&compiled, &args);
        assert!(
            matches!(outcome.stop, StopReason::Idle { .. }),
            "{:?}",
            outcome.stop
        );
        let ended = outcome.events.iter().any(|envelope| {
            matches!(&envelope.event, FlowEvent::FiringEnd { node, status, .. }
                if node == NODE_ID && *status != FiringStatus::Failed)
        });
        assert!(
            ended,
            "{} never returned from fire",
            kind.descriptor().type_id
        );
    }
}

#[test]
fn given_every_await_when_nothing_matches_then_it_times_out_with_its_node_id() {
    let ws = Ws::new();
    let kinds = all_kinds();
    let awaits: Vec<_> = kinds
        .iter()
        .filter(|kind| kind.descriptor().behaviour == Behaviour::Await)
        .collect();
    assert!(!awaits.is_empty(), "the test kinds include an await");
    for kind in awaits {
        one_node_flow(&ws, *kind, None);
        let compiled = ws.compile_with(FLOW, &kinds).expect("the await compiles");
        let outcome = run(&compiled, &support::args());
        match &outcome.stop {
            StopReason::Timeout { waiting, .. } => {
                assert_eq!(
                    waiting.first().map(|waited| waited.node.as_str()),
                    Some(NODE_ID)
                );
            }
            other => panic!("{}: {other:?}", kind.descriptor().type_id),
        }
        assert!(
            outcome.sentence.contains("timed out"),
            "{}",
            outcome.sentence
        );
    }
}

#[test]
fn given_the_registry_when_described_then_the_descriptors_match_the_snapshot() {
    let described =
        serde_json::to_string_pretty(&preman_flow::kinds()).expect("descriptors serialise") + "\n";
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(SNAPSHOT);
    if std::env::var_os(BLESS).is_some() {
        std::fs::write(&path, &described).expect("write the snapshot");
    }
    let committed = std::fs::read_to_string(&path).expect("the committed snapshot");
    assert_eq!(
        described, committed,
        "run with {BLESS}=1 to accept the new descriptors"
    );
}
