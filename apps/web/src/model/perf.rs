//! The page half of `test/perf.test.ts`: the console merge and the sidebar filter, which run on
//! every console event and every keystroke, held to the TypeScript's numbers
//! (`docs/performance.md`). Best of three after a discarded first, skipped when
//! `PREMAN_SKIP_PERF=1` (CI, repo ADR 030) and in a debug build: run them with
//! `cargo test --release -p preman-web perf`. The page runs them as wasm, which is slower than
//! the host; these gate the algorithm, and `tests/e2e/specs/perf.e2e.ts` the keystroke in the page.

use std::collections::HashSet;
use std::rc::Rc;
use std::time::{Duration, Instant};

use protocol::flow::{FlowView, NodeView, PortRole, PortView, ScriptsWrite};
use protocol::mock::{AnswerKind, CapturedCall, MockLogRecord, ScriptNote, mock_summary};
use protocol::{ConsoleLevel, ConsoleLine, ScriptLevel, ScriptOrigin, SideRequestRecord};
use serde_json::json;

use crate::model::code_mock::LogLines;
use crate::model::flow::run::Run;
use crate::model::flow::run::tests::synthetic;
use crate::model::flow::view::Scene;
use crate::model::mock::tests::call;
use crate::model::mock::{CallFilter, CallRing, shown_calls};
use crate::model::response::{Stamped, merge_console};
use crate::model::suggest::{NameEntry, VariableNames, query_at, rank};
use crate::model::tree::Tree;

/// `CONSOLE_MAX_LINES` in each of the three streams: the most the drawer can ever hold.
const MERGE_ROWS: u64 = 5000;
const MERGE_STREAMS: u64 = 3;
const MERGE_BUDGET: Duration = Duration::from_millis(10);
/// A burst of mock calls: five times what the ring holds, arriving as the host pushes them.
const MOCK_CALLS: u64 = 5000;
const MOCK_MERGE_BUDGET: Duration = Duration::from_millis(10);
const MOCK_FILTER_TEXT: &str = "hooks";
const MOCK_LOG_FILTER_TEXT: &str = "cart-4";
/// The most calls one push carries (`MOCK_FLUSH_MAX` in the desktop's mock host).
const MOCK_PUSH_CALLS: usize = 500;
const BIG_WORKSPACE_REQUESTS: usize = 1000;
/// Half the keystroke-to-paint budget: the filter runs before anything is painted.
const TREE_FILTER_BUDGET: Duration = Duration::from_millis(4);
/// One character, so nearly every name matches and every node pays for its chain.
const TREE_FILTER_TEXT: &str = "e";
const SUGGEST_NAMES: usize = 1000;
/// Half the keystroke-to-paint budget, as the tree filter's.
const SUGGEST_BUDGET: Duration = Duration::from_millis(4);
const SUGGEST_TEXT: &str = "_name";
const NODE_ID: &str = "postman/collections/payment/Ping.request.yaml";
const RUN_ID: &str = "run-1";
/// A long run (plan 034, "Run logs"): folded, its rows read and replayed half way.
const FLOW_EVENTS: usize = 20_000;
const FLOW_OPEN_BUDGET: Duration = Duration::from_millis(100);
/// A long run: its checkpoints keep each point's canvas, never a copy of every firing.
const LONG_FLOW_EVENTS: usize = 200_000;
const LONG_FLOW_OPEN_BUDGET: Duration = Duration::from_millis(250);
const LONG_FLOW_SCRUB_BUDGET: Duration = Duration::from_millis(25);
/// A drag lays the flow out again each time a card lands on a new grid step: one frame's work.
const LAYOUT_NODES: usize = 200;
const LAYOUT_COLUMNS: usize = 20;
const LAYOUT_ROW: f64 = 28.0;
const LAYOUT_BUDGET: Duration = Duration::from_millis(8);
const ATTEMPTS: usize = 3;
const SKIP_ENV_VAR: &str = "PREMAN_SKIP_PERF";

fn clock_skipped() -> bool {
    if std::env::var(SKIP_ENV_VAR).as_deref() == Ok("1") {
        eprintln!("skipped: {SKIP_ENV_VAR}=1");
        return true;
    }
    if cfg!(debug_assertions) {
        eprintln!("skipped: a debug build; run `cargo test --release -p preman-web perf`");
        return true;
    }
    false
}

fn best(mut run: impl FnMut()) -> Duration {
    run();
    (0..ATTEMPTS)
        .map(|_| {
            let started = Instant::now();
            run();
            started.elapsed()
        })
        .min()
        .unwrap()
}

fn stamped<T>(seq: u64, value: T) -> Stamped<T> {
    Stamped {
        run_id: RUN_ID.to_owned(),
        node_id: NODE_ID.to_owned(),
        seq,
        value,
    }
}

#[test]
fn given_five_thousand_rows_in_three_streams_when_merged_then_it_stays_within_budget() {
    if clock_skipped() {
        return;
    }
    let lines: Vec<_> = (0..MERGE_ROWS)
        .map(|index| {
            let line = ConsoleLine {
                level: ConsoleLevel::Log,
                text: format!("line {index}"),
                origin: ScriptOrigin {
                    level: ScriptLevel::Request,
                    label: "request".to_owned(),
                },
            };
            stamped(index * MERGE_STREAMS, line)
        })
        .collect();
    let side_requests: Vec<_> = (0..MERGE_ROWS)
        .map(|index| {
            let summary = SideRequestRecord {
                method: "POST".to_owned(),
                url: "https://auth.example/token".to_owned(),
                status_code: 200,
                status_message: "OK".to_owned(),
                message: String::new(),
                ok: true,
                duration_ms: 12.0,
            };
            stamped(index * MERGE_STREAMS + 1, summary)
        })
        .collect();
    let calls: Vec<_> = (0..MERGE_ROWS)
        .map(|index| stamped(index * MERGE_STREAMS + 2, format!("{NODE_ID}#{index}")))
        .collect();
    let rows = merge_console(&lines, &side_requests, &calls);
    assert_eq!(rows.len() as u64, MERGE_ROWS * MERGE_STREAMS);

    let elapsed = best(|| {
        merge_console(&lines, &side_requests, &calls);
    });
    eprintln!("merge_console({}): {elapsed:?}", MERGE_ROWS * MERGE_STREAMS);
    assert!(elapsed <= MERGE_BUDGET, "{elapsed:?} > {MERGE_BUDGET:?}");
}

#[test]
fn given_five_thousand_mock_calls_when_merged_into_the_ring_then_it_stays_within_budget() {
    if clock_skipped() {
        return;
    }
    let pushes: Vec<Vec<CapturedCall>> = (1..=MOCK_CALLS)
        .map(|id| {
            let path = if id % 2 == 0 { "/hooks/payment" } else { "/login" };
            mock_summary(call(id, path, AnswerKind::NoMatch))
        })
        .collect::<Vec<_>>()
        .chunks(MOCK_PUSH_CALLS)
        .map(<[CapturedCall]>::to_vec)
        .collect();
    let merge = |pushes: Vec<Vec<CapturedCall>>| {
        let mut ring = CallRing::default();
        for push in pushes {
            ring.merge(push);
            shown_calls(&ring, MOCK_FILTER_TEXT, CallFilter::NoRoute);
        }
        ring
    };
    let ring = merge(pushes.clone());
    assert_eq!(ring.newest_first().next().map(|call| call.id), Some(MOCK_CALLS));

    let elapsed = best(|| {
        merge(pushes.clone());
    });
    eprintln!("mock ring merge({MOCK_CALLS}): {elapsed:?}");
    assert!(elapsed <= MOCK_MERGE_BUDGET, "{elapsed:?} > {MOCK_MERGE_BUDGET:?}");
}

#[test]
fn given_five_thousand_code_mock_lines_when_merged_into_the_log_then_it_stays_within_budget() {
    if clock_skipped() {
        return;
    }
    let pushes: Vec<Vec<MockLogRecord>> = (1..=MOCK_CALLS)
        .map(|seq| MockLogRecord {
            seq,
            at: seq,
            note: ScriptNote {
                kind: if seq % 2 == 0 { "log" } else { "state" }.to_owned(),
                text: format!("pm.state set \"cart-{seq}\" (shared)"),
                detail: Some(format!("[{{\"sku\":\"tea\",\"qty\":{seq}}}]")),
            },
        })
        .collect::<Vec<_>>()
        .chunks(MOCK_PUSH_CALLS)
        .map(<[MockLogRecord]>::to_vec)
        .collect();
    let merge = |pushes: Vec<Vec<MockLogRecord>>| {
        let mut lines = LogLines::default();
        for push in pushes {
            lines.merge(push);
            lines.shown(MOCK_LOG_FILTER_TEXT);
        }
        lines
    };
    let lines = merge(pushes.clone());
    assert_eq!(lines.shown("").last().map(|line| line.seq), Some(MOCK_CALLS));

    let elapsed = best(|| {
        merge(pushes.clone());
    });
    eprintln!("code mock log merge({MOCK_CALLS}): {elapsed:?}");
    assert!(elapsed <= MOCK_MERGE_BUDGET, "{elapsed:?} > {MOCK_MERGE_BUDGET:?}");
}

#[test]
fn given_thousand_request_workspace_when_filtered_by_name_then_it_stays_within_budget() {
    if clock_skipped() {
        return;
    }
    // The generated sample is the catalog `build_catalog` makes of `big-workspace.ts`'s files.
    let tree = Tree::new(protocol::sample::big(BIG_WORKSPACE_REQUESTS).nodes);
    assert!(
        tree.filter(TREE_FILTER_TEXT)
            .is_some_and(|filtered| !filtered.rows.is_empty())
    );

    let elapsed = best(|| {
        tree.filter(TREE_FILTER_TEXT);
    });
    eprintln!("filter({BIG_WORKSPACE_REQUESTS} requests): {elapsed:?}");
    assert!(elapsed <= TREE_FILTER_BUDGET, "{elapsed:?} > {TREE_FILTER_BUDGET:?}");
}

#[test]
fn given_a_thousand_variable_names_when_a_keystroke_ranks_them_then_it_stays_within_budget() {
    if clock_skipped() {
        return;
    }
    let names = VariableNames {
        entries: (0..SUGGEST_NAMES)
            .map(|at| NameEntry {
                name: format!("variable_{at}_name"),
                scope: "environment".to_owned(),
                layer: "PERF".to_owned(),
                shadowed: Vec::new(),
            })
            .collect(),
        dynamic: Rc::from(Vec::new()),
    };
    let text = format!("{{{{{SUGGEST_TEXT}");
    let query = query_at(&text, text.encode_utf16().count(), false).unwrap();
    // A typed fragment most names contain but none start with: every name is compared both ways.
    assert!(!rank(&names, &query).is_empty());

    let elapsed = best(|| {
        rank(&names, &query);
    });
    eprintln!("rank({SUGGEST_NAMES} names): {elapsed:?}");
    assert!(elapsed <= SUGGEST_BUDGET, "{elapsed:?} > {SUGGEST_BUDGET:?}");
}

#[test]
fn given_a_twenty_thousand_event_run_when_opened_then_it_stays_within_budget() {
    if clock_skipped() {
        return;
    }
    let events = synthetic(FLOW_EVENTS);
    let elapsed = best(|| {
        let mut run = Run::new(RUN_ID.to_owned(), NODE_ID.to_owned(), 0.0);
        run.extend(&events);
        run.at(FLOW_EVENTS as u64 / 2);
    });
    eprintln!("open a run of {FLOW_EVENTS} events: {elapsed:?}");
    assert!(elapsed <= FLOW_OPEN_BUDGET, "{elapsed:?} > {FLOW_OPEN_BUDGET:?}");
}

#[test]
fn given_a_two_hundred_thousand_event_run_when_opened_and_scrubbed_then_it_stays_within_budget() {
    if clock_skipped() {
        return;
    }
    let events = synthetic(LONG_FLOW_EVENTS);
    let elapsed = best(|| {
        let mut run = Run::new(RUN_ID.to_owned(), NODE_ID.to_owned(), 0.0);
        run.extend(&events);
    });
    eprintln!("open a run of {LONG_FLOW_EVENTS} events: {elapsed:?}");
    assert!(
        elapsed <= LONG_FLOW_OPEN_BUDGET,
        "{elapsed:?} > {LONG_FLOW_OPEN_BUDGET:?}"
    );
    let mut run = Run::new(RUN_ID.to_owned(), NODE_ID.to_owned(), 0.0);
    run.extend(&events);
    let scrub = best(|| {
        run.at(LONG_FLOW_EVENTS as u64 / 2);
    });
    eprintln!("scrub a run of {LONG_FLOW_EVENTS} events: {scrub:?}");
    assert!(
        scrub <= LONG_FLOW_SCRUB_BUDGET,
        "{scrub:?} > {LONG_FLOW_SCRUB_BUDGET:?}"
    );
}

/// A 200-node flow, 20 to a row, each fed by the one before it and the one above it.
fn wide_flow() -> (serde_json::Value, FlowView) {
    let port = |id: &str| PortView {
        id: id.to_owned(),
        label: id.to_owned(),
        role: PortRole::Data,
        required: false,
        has_default: false,
    };
    let id = |at: usize| format!("n{at:07}");
    let mut nodes = serde_json::Map::new();
    let mut links = serde_json::Map::new();
    let mut views = Vec::new();
    for at in 0..LAYOUT_NODES {
        let (column, row) = (at % LAYOUT_COLUMNS, at / LAYOUT_COLUMNS);
        nodes.insert(
            id(at),
            json!({"type": "test/x@1", "pos": {"x": column * 400, "y": row * 240}, "config": {}}),
        );
        for (from, port) in [
            (at.checked_sub(1).filter(|_| column > 0), "a"),
            (at.checked_sub(LAYOUT_COLUMNS), "b"),
        ] {
            if let Some(from) = from {
                links.insert(
                    format!("c{at:05}{port}"),
                    json!({"source": id(from), "sourcePort": "out", "target": id(at), "targetPort": port}),
                );
            }
        }
        views.push(NodeView {
            id: id(at),
            type_id: "test/x@1".to_owned(),
            title: id(at),
            known: false,
            inputs: vec![port("a"), port("b")],
            outputs: vec![port("out")],
            problems: Vec::new(),
        });
    }
    let doc = json!({"flow": {"nodes": nodes, "connections": links}});
    let view = FlowView {
        name: "wide".to_owned(),
        graph_hash: String::new(),
        nodes: views,
        problems: Vec::new(),
        warnings: Vec::new(),
        scenarios: Vec::new(),
        scripts_write: ScriptsWrite::default(),
    };
    (doc, view)
}

#[test]
fn given_a_two_hundred_node_flow_when_laid_out_then_a_drag_step_fits_in_a_frame() {
    if clock_skipped() {
        return;
    }
    let (doc, view) = wide_flow();
    let none = HashSet::new();
    let elapsed = best(|| {
        let scene = Scene::of(&doc, &view, &[], LAYOUT_ROW, &none, &none);
        assert_eq!(scene.nodes.len(), LAYOUT_NODES);
    });
    eprintln!("lay out {LAYOUT_NODES} nodes: {elapsed:?}");
    assert!(elapsed <= LAYOUT_BUDGET, "{elapsed:?} > {LAYOUT_BUDGET:?}");
}
