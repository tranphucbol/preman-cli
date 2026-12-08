use std::collections::BTreeMap;

use preman_flow::wire::{
    FiringStatus, FlowEvent, FlowOutcomeWire, ItemPreview, MissReason, NamedPacket, PacketRef,
    StopReason, Verdict,
};
use preman_runner::wire::Timings;
use serde_json::json;

use super::tests::{Fake, ROOT, opened};
use super::*;
use crate::model::{
    FlowRunQuery, FlowRunRecord, KEPT_FLOW_RUNS, KEPT_MISSED_ITEMS, LAST_RUN, MASK,
};

const SOURCE: &str = "s0urce01";
const REQUEST_NODE: &str = "l0gin001";

/// Numbers and times a run's events as the engine does.
struct Run {
    id: String,
    seq: u64,
    events: Vec<FlowEnvelope>,
}

impl Run {
    fn new(id: &str) -> Self {
        let mut run = Self {
            id: id.to_owned(),
            seq: 0,
            events: Vec::new(),
        };
        run.push(FlowEvent::RunStart {
            flow: "Login then profile".to_owned(),
            file: "postman/flows/login-profile.flow".to_owned(),
            scenario: Some("admin".to_owned()),
            environment: None,
            inputs: json!({ "user": "admin" }),
            graph_hash: "abc123".to_owned(),
        });
        run
    }

    fn push(&mut self, event: FlowEvent) {
        self.events.push(FlowEnvelope {
            run_id: self.id.clone(),
            seq: self.seq,
            t_ms: self.seq as f64,
            event,
        });
        self.seq += 1;
    }

    fn firing(&mut self, node: &str, status: FiringStatus) {
        self.push(FlowEvent::FiringStart {
            frame: Vec::new(),
            node: node.to_owned(),
            firing: 1,
            inputs: Vec::new(),
        });
        self.push(FlowEvent::FiringEnd {
            node: node.to_owned(),
            firing: 1,
            status,
            ms: 3.0,
            error: None,
        });
    }

    fn received(&mut self, verdict: Verdict, headers: Vec<(String, String)>) {
        self.push(FlowEvent::Received {
            node: SOURCE.to_owned(),
            resource: "callbacks".to_owned(),
            item: ItemPreview {
                title: "POST /ipn".to_owned(),
                key: None,
                headers,
                body: None,
            },
            verdict,
        });
    }

    fn end(&mut self, outputs: Vec<NamedPacket>) {
        self.push(FlowEvent::RunEnd {
            outcome: FlowOutcomeWire {
                outputs,
                nodes: 2,
                firings: 2,
            },
            exit_code: 0,
            stop: StopReason::Completed {
                ms: 12.0,
                nodes: 2,
                firings: 2,
            },
        });
    }
}

fn missed() -> Verdict {
    Verdict::Missed {
        reason: MissReason::PathAbsent {
            path: "body.orderId".to_owned(),
        },
    }
}

fn record(history: &History, run: &Run) -> FlowRunRecord {
    history.observe_flow(ROOT, &run.events);
    history.flush();
    let id = history
        .find_flow_run(ROOT, &run.id)
        .unwrap()
        .expect("the run is kept");
    history.flow_run(id).unwrap().expect("its record")
}

/// What the canvas shows of each node: its firings' last status, by node.
fn node_states(events: &[FlowEnvelope]) -> BTreeMap<String, (u32, Option<FiringStatus>)> {
    let mut states = BTreeMap::new();
    for envelope in events {
        match &envelope.event {
            FlowEvent::FiringStart { node, .. } => {
                states.entry(node.clone()).or_insert((0, None)).0 += 1;
            }
            FlowEvent::FiringEnd { node, status, .. } => {
                states.entry(node.clone()).or_insert((0, None)).1 = Some(*status);
            }
            _ => {}
        }
    }
    states
}

#[test]
fn given_a_run_when_replayed_from_history_then_the_node_states_equal_the_live_ones() {
    let (_dir, _fake, history) = opened(HistorySettings::default());
    let mut run = Run::new("flow-1");
    run.firing("st4rt001", FiringStatus::Ok);
    run.firing(REQUEST_NODE, FiringStatus::Failed);
    run.end(Vec::new());
    // Delivered in pieces, as the window's 50 ms batches are.
    let (first, rest) = run.events.split_at(2);
    history.observe_flow(ROOT, first);
    history.observe_flow(ROOT, rest);
    history.flush();
    let id = history.find_flow_run(ROOT, LAST_RUN).unwrap().unwrap();
    let kept = history.flow_run(id).unwrap().unwrap();
    assert_eq!(kept.events, run.events);
    assert_eq!(node_states(&kept.events), node_states(&run.events));
    assert_eq!(kept.row.file, "postman/flows/login-profile.flow");
    assert_eq!(kept.row.name, "Login then profile");
    assert_eq!(kept.row.outcome.as_deref(), Some("completed"));
    assert_eq!(kept.row.exit_code, Some(0));
    assert_eq!(
        kept.row.stop.as_deref(),
        Some("Completed in 12 ms. 2 nodes, 2 firings.")
    );
    assert_eq!(kept.row.scenario.as_deref(), Some("admin"));
    assert_eq!(kept.row.environment.as_deref(), Some("local"));
    assert!(matches!(
        kept.stop_reason,
        Some(StopReason::Completed { .. })
    ));
}

#[test]
fn given_a_run_still_going_when_listed_then_it_has_no_exit_code_and_its_events_so_far() {
    let (_dir, _fake, history) = opened(HistorySettings::default());
    let mut run = Run::new("flow-2");
    run.firing("st4rt001", FiringStatus::Ok);
    history.observe_flow(ROOT, &run.events);
    history.flush();
    let rows = history
        .flow_runs(&FlowRunQuery {
            root: ROOT.to_owned(),
            ..FlowRunQuery::default()
        })
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].exit_code, None);
    assert_eq!(history.flow_events(rows[0].id, None).unwrap().len(), 3);
    assert_eq!(history.flow_events(rows[0].id, Some(1)).unwrap().len(), 1);
}

#[test]
fn given_a_source_over_the_kept_limit_when_recorded_then_a_dropped_event_counts_the_rest() {
    let (_dir, _fake, history) = opened(HistorySettings::default());
    let mut run = Run::new("flow-3");
    let total = KEPT_MISSED_ITEMS * 2 + 37;
    for _ in 0..total {
        run.received(missed(), Vec::new());
    }
    run.received(
        Verdict::Matched {
            by: "orderId".to_owned(),
        },
        Vec::new(),
    );
    run.end(Vec::new());
    let kept = record(&history, &run);
    let received = |events: &[FlowEnvelope]| {
        events
            .iter()
            .filter(|envelope| matches!(envelope.event, FlowEvent::Received { .. }))
            .count()
    };
    assert_eq!(
        received(&kept.events),
        KEPT_MISSED_ITEMS * 2 + 1,
        "every match is kept"
    );
    let dropped: Vec<_> = kept
        .events
        .iter()
        .filter_map(|envelope| match &envelope.event {
            FlowEvent::Dropped { node, count, .. } => Some((node.clone(), *count, envelope.seq)),
            _ => None,
        })
        .collect();
    // The first item past the kept start is the place the count takes.
    assert_eq!(
        dropped,
        vec![(SOURCE.to_owned(), 37, 1 + KEPT_MISSED_ITEMS as u64)]
    );
    let seqs: Vec<u64> = kept.events.iter().map(|envelope| envelope.seq).collect();
    assert!(seqs.windows(2).all(|pair| pair[0] < pair[1]), "in order");
    assert!(matches!(
        kept.events.last().unwrap().event,
        FlowEvent::RunEnd { .. }
    ));
}

#[test]
fn given_a_credential_header_in_a_callback_when_recorded_then_it_is_masked() {
    let (_dir, _fake, history) = opened(HistorySettings::default());
    let mut run = Run::new("flow-4");
    run.received(
        missed(),
        vec![
            ("Authorization".to_owned(), "Bearer s3cret".to_owned()),
            ("X-Signature-Token".to_owned(), "abc".to_owned()),
            ("Content-Type".to_owned(), "application/json".to_owned()),
        ],
    );
    run.end(Vec::new());
    let kept = record(&history, &run);
    let headers = kept
        .events
        .iter()
        .find_map(|envelope| match &envelope.event {
            FlowEvent::Received { item, .. } => Some(item.headers.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        headers,
        vec![
            ("Authorization".to_owned(), MASK.to_owned()),
            ("X-Signature-Token".to_owned(), MASK.to_owned()),
            ("Content-Type".to_owned(), "application/json".to_owned()),
        ]
    );
}

#[test]
fn given_history_off_when_a_flow_runs_then_nothing_is_written_and_the_drawer_shows_the_live_run() {
    let (_dir, _fake, history) = opened(HistorySettings {
        enabled: false,
        ..HistorySettings::default()
    });
    let mut run = Run::new("flow-5");
    run.firing("st4rt001", FiringStatus::Ok);
    run.end(Vec::new());
    history.observe_flow(ROOT, &run.events);
    history.flush();
    assert_eq!(history.find_flow_run(ROOT, LAST_RUN).unwrap(), None);
    let rows = history
        .flow_runs(&FlowRunQuery {
            root: ROOT.to_owned(),
            ..FlowRunQuery::default()
        })
        .unwrap();
    assert!(rows.is_empty());
}

#[test]
fn given_a_long_packet_when_recorded_then_it_is_read_whole_from_the_body_store_and_cut_at_the_limit()
 {
    let (_dir, fake, history) = opened(HistorySettings {
        max_body_bytes: 1000,
        ..HistorySettings::default()
    });
    let whole = format!("\"{}\"", "x".repeat(1500));
    lock(&fake.bodies).insert("packet-body".to_owned(), whole.clone().into_bytes());
    let mut run = Run::new("flow-6");
    let long = PacketRef {
        id: 1,
        bytes: whole.len() as u64,
        preview: whole[..512].to_owned(),
        body_handle: Some("packet-body".to_owned()),
    };
    let short = PacketRef {
        id: 2,
        bytes: 4,
        preview: "\"ok\"".to_owned(),
        body_handle: None,
    };
    for packet in [&long, &short] {
        run.push(FlowEvent::Emit {
            frame: Vec::new(),
            node: REQUEST_NODE.to_owned(),
            firing: 1,
            port: "success".to_owned(),
            packet: packet.clone(),
            parents: Vec::new(),
        });
    }
    run.end(vec![NamedPacket {
        key: "profile".to_owned(),
        packet: short.clone(),
    }]);
    let kept = record(&history, &run);
    assert_eq!(kept.packets.len(), 2);
    assert_eq!(kept.packets[0].data.len(), 1000);
    assert!(kept.packets[0].cut);
    assert_eq!(kept.packets[1].data, "\"ok\"");
    assert!(!kept.packets[1].cut);
}

#[test]
fn given_a_packet_the_body_store_let_go_when_read_alone_then_the_history_has_it() {
    let (_dir, fake, history) = opened(HistorySettings::default());
    let whole = format!("{{\"token\":\"{}\"}}", "x".repeat(900));
    lock(&fake.bodies).insert("body-5".to_owned(), whole.clone().into_bytes());
    let mut run = Run::new("flow-7");
    run.push(FlowEvent::Emit {
        frame: Vec::new(),
        node: REQUEST_NODE.to_owned(),
        firing: 1,
        port: "success".to_owned(),
        packet: PacketRef {
            id: 1,
            bytes: whole.len() as u64,
            preview: whole[..512].to_owned(),
            body_handle: Some("body-5".to_owned()),
        },
        parents: Vec::new(),
    });
    run.end(Vec::new());
    let kept = record(&history, &run);
    lock(&fake.bodies).clear();
    let packet = history.flow_packet(ROOT, "flow-7", 1).unwrap().unwrap();
    assert_eq!(packet.data, whole);
    assert!(!packet.cut);
    assert_eq!(
        history
            .flow_packet(ROOT, &kept.row.id.to_string(), 1)
            .unwrap(),
        Some(packet)
    );
    assert_eq!(history.flow_packet(ROOT, "flow-7", 2).unwrap(), None);
    assert_eq!(history.flow_packet(ROOT, "flow-8", 1).unwrap(), None);
}

#[test]
fn given_a_kept_event_this_preman_cannot_read_when_the_run_is_read_then_it_says_so() {
    let (dir, _fake, history) = opened(HistorySettings::default());
    let mut run = Run::new("flow-7");
    run.end(Vec::new());
    let kept = record(&history, &run);
    let connection = Connection::open(dir.path().join(HISTORY_FILE)).unwrap();
    connection
        .execute(
            "UPDATE flow_events SET event = '{\"type\":\"from-a-newer-preman\"}' WHERE run = ?1",
            [kept.row.id],
        )
        .unwrap();
    assert!(history.flow_run(kept.row.id).is_err());
}

#[test]
fn given_a_flow_request_when_recorded_then_its_entry_names_the_flow_run_and_node() {
    let (_dir, _fake, history) = opened(HistorySettings::default());
    let mut run = Run::new("flow-7");
    let request = |event: RunEvent| FlowEvent::Request {
        node: REQUEST_NODE.to_owned(),
        firing: 1,
        event,
    };
    let run_id = run.id.clone();
    let node_id = "postman/collections/admin/Login.request.yaml".to_owned();
    run.push(request(RunEvent::RunStart {
        run_id: run_id.clone(),
        total: 1,
    }));
    run.push(request(RunEvent::RequestStart {
        run_id: run_id.clone(),
        node_id: node_id.clone(),
        name: "Login".to_owned(),
        iteration: 0,
    }));
    run.push(request(RunEvent::ResponseHead {
        run_id: run_id.clone(),
        node_id: node_id.clone(),
        head: ResponseHead {
            status: Status::Code(200),
            headers: Vec::new(),
            timings: Timings(vec![(DURATION_KEY.to_owned(), 5.0)]),
        },
        streaming: false,
    }));
    run.push(request(RunEvent::RequestEnd {
        run_id: run_id.clone(),
        node_id: node_id.clone(),
        exit_code: 0,
        return_code: None,
    }));
    run.push(request(RunEvent::RunEnd {
        run_id,
        exit_code: 0,
    }));
    run.end(Vec::new());
    let kept = record(&history, &run);
    let rows = history
        .list(&HistoryQuery {
            root: ROOT.to_owned(),
            ..HistoryQuery::default()
        })
        .unwrap();
    assert_eq!(rows.len(), 1);
    let entry = history.entry(rows[0].id).unwrap().unwrap();
    assert_eq!(entry.flow_run, Some(kept.row.id));
    assert_eq!(entry.flow_node.as_deref(), Some(REQUEST_NODE));
    assert_eq!(entry.row.name, "Login");
}

#[test]
fn given_the_newest_run_deleted_when_the_next_takes_its_number_then_its_requests_are_not_the_next_ones()
 {
    let (_dir, _fake, history) = opened(HistorySettings::default());
    let mut sent = Run::new("flow-8");
    let run_id = sent.id.clone();
    let node_id = "postman/collections/admin/Login.request.yaml".to_owned();
    for event in [
        RunEvent::RunStart {
            run_id: run_id.clone(),
            total: 1,
        },
        RunEvent::RequestStart {
            run_id: run_id.clone(),
            node_id: node_id.clone(),
            name: "Login".to_owned(),
            iteration: 0,
        },
        RunEvent::ResponseHead {
            run_id: run_id.clone(),
            node_id: node_id.clone(),
            head: ResponseHead {
                status: Status::Code(200),
                headers: Vec::new(),
                timings: Timings(vec![(DURATION_KEY.to_owned(), 5.0)]),
            },
            streaming: false,
        },
        RunEvent::RequestEnd {
            run_id: run_id.clone(),
            node_id,
            exit_code: 0,
            return_code: None,
        },
        RunEvent::RunEnd {
            run_id,
            exit_code: 0,
        },
    ] {
        sent.push(FlowEvent::Request {
            node: REQUEST_NODE.to_owned(),
            firing: 1,
            event,
        });
    }
    sent.end(Vec::new());
    let gone = record(&history, &sent);
    history.delete_flow_run(gone.row.id).unwrap();
    let mut next = Run::new("flow-9");
    next.end(Vec::new());
    let next = record(&history, &next);

    let rows = history
        .list(&HistoryQuery {
            root: ROOT.to_owned(),
            ..HistoryQuery::default()
        })
        .unwrap();
    let entry = history.entry(rows[0].id).unwrap().unwrap();
    assert_eq!(
        next.row.id, gone.row.id,
        "SQLite hands the number out again"
    );
    assert_eq!(entry.flow_run, None);
    assert_eq!(entry.flow_node, None);
}

#[test]
fn given_a_run_cut_off_before_its_end_when_the_engine_says_done_then_it_ends_cut_off() {
    let (_dir, _fake, history) = opened(HistorySettings::default());
    let mut run = Run::new("flow-10");
    run.firing("st4rt001", FiringStatus::Ok);
    history.observe_flow(ROOT, &run.events);
    history.flow_done(ROOT, &run.id, Some(("the engine stopped.", 2)));
    history.flush();
    let id = history.find_flow_run(ROOT, &run.id).unwrap().unwrap();
    let row = history.flow_run_row(id).unwrap().unwrap();
    assert_eq!(row.outcome.as_deref(), Some(flow_db::CUT_OFF));
    assert_eq!(row.exit_code, Some(2));
    assert_eq!(
        row.stop.as_deref(),
        Some("The run ended before its last event: the engine stopped.")
    );
    assert_eq!(row.duration_ms, Some(2.0));
    // Said twice, or after a run that ended, the word changes nothing.
    history.flow_done(ROOT, &run.id, None);
    history.flows_stopped(ROOT, "gone");
    history.flush();
    assert_eq!(
        history.flow_run_row(id).unwrap().unwrap().exit_code,
        Some(2)
    );
}

#[test]
fn given_runs_going_when_their_engine_stops_then_each_ends_cut_off() {
    let (_dir, _fake, history) = opened(HistorySettings::default());
    let first = Run::new("flow-11");
    let second = Run::new("flow-12");
    history.observe_flow(ROOT, &first.events);
    history.observe_flow(ROOT, &second.events);
    history.observe_flow("/elsewhere", &Run::new("flow-13").events);
    history.flows_stopped(ROOT, "the engine stopped");
    history.flush();
    for run in [&first, &second] {
        let id = history.find_flow_run(ROOT, &run.id).unwrap().unwrap();
        let row = history.flow_run_row(id).unwrap().unwrap();
        assert_eq!(row.outcome.as_deref(), Some(flow_db::CUT_OFF));
        assert_eq!(row.exit_code, Some(1));
    }
    let id = history
        .find_flow_run("/elsewhere", "flow-13")
        .unwrap()
        .unwrap();
    assert_eq!(history.flow_run_row(id).unwrap().unwrap().exit_code, None);
}

#[test]
fn given_a_run_going_when_more_than_the_kept_runs_end_after_it_then_it_stays() {
    let (_dir, _fake, history) = opened(HistorySettings::default());
    let going = Run::new("flow-going");
    history.observe_flow(ROOT, &going.events);
    for at in 0..=KEPT_FLOW_RUNS {
        let mut run = Run::new(&format!("flow-{at}"));
        run.end(Vec::new());
        history.observe_flow(ROOT, &run.events);
    }
    history.flush();
    assert!(history.find_flow_run(ROOT, "flow-going").unwrap().is_some());
    assert_eq!(history.find_flow_run(ROOT, "flow-0").unwrap(), None);
}

#[test]
fn given_events_in_many_bytes_a_character_when_ended_then_the_run_weighs_their_bytes() {
    let (_dir, _fake, history) = opened(HistorySettings::default());
    let mut run = Run::new("flow-14");
    let wide = "流".repeat(1000);
    run.push(FlowEvent::Note {
        node: "st4rt001".to_owned(),
        firing: 1,
        level: preman_flow::wire::Level::Info,
        text: wide.clone(),
        record: None,
        environment: None,
    });
    run.end(Vec::new());
    let kept = record(&history, &run);
    let usage = history.status(str::to_owned).workspaces;
    let ours = usage
        .iter()
        .find(|usage| usage.root == ROOT)
        .expect("listed");
    assert!(ours.bytes >= wide.len() as u64, "{} bytes", ours.bytes);
    assert_eq!(ours.entries, 0, "a flow run is no request entry");
    assert!(kept.row.id > 0);
}

#[test]
fn given_more_than_the_kept_flow_runs_when_recorded_then_the_oldest_go() {
    let (_dir, _fake, history) = opened(HistorySettings::default());
    let total = KEPT_FLOW_RUNS as usize + 3;
    for at in 0..total {
        let mut run = Run::new(&format!("flow-{at}"));
        run.end(Vec::new());
        history.observe_flow(ROOT, &run.events);
    }
    history.flush();
    let rows = history
        .flow_runs(&FlowRunQuery {
            root: ROOT.to_owned(),
            ..FlowRunQuery::default()
        })
        .unwrap();
    assert_eq!(rows.len(), KEPT_FLOW_RUNS as usize);
    assert_eq!(rows[0].run_id, format!("flow-{}", total - 1));
    assert_eq!(history.find_flow_run(ROOT, "flow-0").unwrap(), None);
}

#[test]
fn given_a_claim_before_the_first_event_when_the_flow_runs_then_it_is_the_agents() {
    let (_dir, _fake, history) = opened(HistorySettings::default());
    let agent = HistoryAgent {
        client: Some("Claude".to_owned()),
        tool: "run_flow".to_owned(),
        purpose: None,
    };
    history.attribute(ROOT, "flow-8", agent, None);
    let mut run = Run::new("flow-8");
    run.end(Vec::new());
    let kept = record(&history, &run);
    assert_eq!(kept.row.via, HistoryVia::Mcp);
    assert_eq!(kept.row.agent.as_deref(), Some("Claude"));
}

#[test]
fn given_a_claim_after_the_run_when_attributed_then_the_row_becomes_the_agents() {
    let (_dir, _fake, history) = opened(HistorySettings::default());
    let mut run = Run::new("flow-9");
    run.end(Vec::new());
    record(&history, &run);
    history.attribute(
        ROOT,
        "flow-9",
        HistoryAgent {
            client: None,
            tool: "run_flow".to_owned(),
            purpose: None,
        },
        None,
    );
    history.flush();
    let row = &history
        .flow_runs(&FlowRunQuery {
            root: ROOT.to_owned(),
            file: Some("postman/flows/login-profile.flow".to_owned()),
            limit: Some(1),
        })
        .unwrap()[0];
    assert_eq!(row.via, HistoryVia::Mcp);
    assert_eq!(row.agent.as_deref(), Some(crate::model::UNNAMED_AGENT));
}

#[test]
fn given_a_flow_moved_into_a_folder_when_its_runs_are_listed_then_they_follow_it() {
    let (_dir, _fake, history) = opened(HistorySettings::default());
    let mut run = Run::new("flow-moved");
    run.end(Vec::new());
    record(&history, &run);
    let of = |file: &str| {
        history
            .flow_runs(&FlowRunQuery {
                root: ROOT.to_owned(),
                file: Some(file.to_owned()),
                limit: None,
            })
            .unwrap()
            .len()
    };
    history.move_flow_runs(
        ROOT,
        vec![(
            "postman/flows/login-profile.flow".to_owned(),
            "postman/flows/Logins/login-profile.flow".to_owned(),
        )],
    );
    history.flush();
    assert_eq!(of("postman/flows/login-profile.flow"), 0);
    assert_eq!(of("postman/flows/Logins/login-profile.flow"), 1);
}

#[test]
fn given_references_when_found_then_last_a_number_and_a_run_id_resolve() {
    let (_dir, _fake, history) = opened(HistorySettings::default());
    for id in ["flow-a", "flow-b"] {
        let mut run = Run::new(id);
        run.end(Vec::new());
        history.observe_flow(ROOT, &run.events);
    }
    history.flush();
    let last = history.find_flow_run(ROOT, LAST_RUN).unwrap().unwrap();
    let first = history.find_flow_run(ROOT, "flow-a").unwrap().unwrap();
    assert!(last > first);
    assert_eq!(
        history.find_flow_run(ROOT, &first.to_string()).unwrap(),
        Some(first)
    );
    assert_eq!(history.find_flow_run("/elsewhere", LAST_RUN).unwrap(), None);
    assert_eq!(history.find_flow_run(ROOT, "nope").unwrap(), None);
}

#[test]
fn given_a_version_1_file_when_opened_then_it_gains_the_flow_tables_and_keeps_its_entries() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(HISTORY_FILE);
    {
        let connection = Connection::open(&file).unwrap();
        connection.execute_batch(db::SCHEMA).unwrap();
        connection
            .execute_batch(
                "INSERT INTO entries (root, at, run_key, run_id, iteration, node_id, name, detail, bytes)
                 VALUES ('/ws', 1, 'k', 'run-1', 0, 'a.request.yaml', 'A', '{}', 2);
                 PRAGMA user_version = 1;",
            )
            .unwrap();
    }
    let fake = Arc::new(Fake::default());
    let history = History::open(dir.path(), Origin::default(), fake as Arc<dyn Ports>);
    let rows = history
        .list(&HistoryQuery {
            root: ROOT.to_owned(),
            ..HistoryQuery::default()
        })
        .unwrap();
    assert_eq!(rows.len(), 1);
    let entry = history.entry(rows[0].id).unwrap().unwrap();
    assert_eq!(entry.flow_run, None);
    let mut run = Run::new("flow-10");
    run.end(Vec::new());
    assert_eq!(record(&history, &run).row.run_id, "flow-10");
}

#[test]
fn given_two_processes_opening_a_version_1_file_at_once_when_migrated_then_both_open_it() {
    const OPENERS: usize = 4;
    const ROUNDS: usize = 12;
    for _ in 0..ROUNDS {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(HISTORY_FILE);
        {
            let connection = Connection::open(&file).unwrap();
            connection.execute_batch(db::SCHEMA).unwrap();
            connection
                .execute_batch("PRAGMA user_version = 1;")
                .unwrap();
        }
        let start = Arc::new(std::sync::Barrier::new(OPENERS));
        let openers: Vec<_> = (0..OPENERS)
            .map(|_| {
                let (file, start) = (file.clone(), Arc::clone(&start));
                std::thread::spawn(move || {
                    start.wait();
                    db::open(&file).map(drop).map_err(|error| error.to_string())
                })
            })
            .collect();
        for opener in openers {
            assert_eq!(opener.join().unwrap(), Ok(()));
        }
    }
}
