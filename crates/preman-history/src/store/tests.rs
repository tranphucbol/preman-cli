use std::sync::atomic::{AtomicUsize, Ordering};

use preman_runner::wire::Timings;

use crate::model::{HistoryKind, HistoryOutcome, HistorySource, McpOutcome};

use super::*;

pub(super) const ROOT: &str = "/ws";

#[derive(Default)]
pub(super) struct Fake {
    /// The engine's bodies by handle.
    pub(super) bodies: Mutex<HashMap<String, Vec<u8>>>,
    changed: AtomicUsize,
}

impl Ports for Fake {
    fn body(&self, _root: &str, handle: &str, offset: u64, length: u64) -> Option<BodyWindow> {
        let bodies = lock(&self.bodies);
        let bytes = bodies.get(handle)?;
        let start = (offset as usize).min(bytes.len());
        let end = (start + length as usize).min(bytes.len());
        Some(BodyWindow {
            text: String::from_utf8_lossy(&bytes[start..end]).into_owned(),
            offset: start as u64,
            next_offset: end as u64,
            byte_length: bytes.len() as u64,
            eof: end >= bytes.len(),
        })
    }

    fn environment(&self, _root: &str) -> Option<String> {
        Some("local".to_owned())
    }

    fn changed(&self, _root: Option<&str>) {
        self.changed.fetch_add(1, Ordering::SeqCst);
    }

    fn note(&self, _line: &str) {}
}

pub(super) fn opened(settings: HistorySettings) -> (tempfile::TempDir, Arc<Fake>, History) {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::default());
    let history = History::open(
        dir.path(),
        Origin::default(),
        Arc::clone(&fake) as Arc<dyn Ports>,
    );
    history.apply(settings).unwrap();
    (dir, fake, history)
}

fn push(history: &History, event: RunEvent) {
    history.observe(ROOT, &event);
}

fn body(preview: &str, byte_length: u64, handle: &str) -> ResponseBody {
    ResponseBody {
        handle: handle.to_owned(),
        byte_length,
        content_type: Some("application/json".to_owned()),
        preview: preview.to_owned(),
        truncated: byte_length > preview.len() as u64,
    }
}

/// One request through a whole run, `run-N` ending with `exit_code`.
fn send(history: &History, run: &str, node: &str, body: ResponseBody, exit_code: ExitCode) {
    let run_id = run.to_owned();
    let node_id = node.to_owned();
    push(
        history,
        RunEvent::RunStart {
            run_id: run_id.clone(),
            total: 1,
        },
    );
    push(
        history,
        RunEvent::RequestStart {
            run_id: run_id.clone(),
            node_id: node_id.clone(),
            name: format!("{node} name"),
            iteration: 0,
        },
    );
    push(
        history,
        RunEvent::RequestSent {
            run_id: run_id.clone(),
            node_id: node_id.clone(),
            target: "https://api.test/users".to_owned(),
            sent: SentRequest::Http {
                method: "POST".to_owned(),
                url: "https://api.test/users".to_owned(),
                headers: vec![("authorization".to_owned(), "Bearer secret".to_owned())],
                body: Some("{\"name\":\"a\"}".to_owned()),
            },
        },
    );
    push(
        history,
        RunEvent::ResponseHead {
            run_id: run_id.clone(),
            node_id: node_id.clone(),
            head: ResponseHead {
                status: Status::Code(201),
                headers: vec![("content-type".to_owned(), "application/json".to_owned())],
                timings: Timings(vec![(DURATION_KEY.to_owned(), 42.0)]),
            },
            streaming: false,
        },
    );
    push(
        history,
        RunEvent::ResponseBody {
            run_id: run_id.clone(),
            node_id: node_id.clone(),
            body,
        },
    );
    push(
        history,
        RunEvent::RequestEnd {
            run_id: run_id.clone(),
            node_id,
            exit_code,
            return_code: None,
        },
    );
    push(history, RunEvent::RunEnd { run_id, exit_code });
}

fn query() -> HistoryQuery {
    HistoryQuery {
        root: ROOT.to_owned(),
        ..HistoryQuery::default()
    }
}

#[test]
fn given_a_run_when_its_request_ends_then_one_entry_keeps_what_was_sent_and_what_came_back() {
    let (_dir, fake, history) = opened(HistorySettings::default());
    send(
        &history,
        "run-1",
        "req-a",
        body("{\"id\":1}", 8, "body-1"),
        0,
    );
    history.flush();

    let rows = history.list(&query()).unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.kind, HistoryKind::Request);
    assert_eq!(row.name, "req-a name");
    assert_eq!(row.method.as_deref(), Some("POST"));
    assert_eq!(row.status, Some(Status::Code(201)));
    assert_eq!(row.duration_ms, Some(42.0));
    assert_eq!(row.size, Some(8));
    assert_eq!(row.agent, None);

    let entry = history.entry(row.id).unwrap().unwrap();
    assert_eq!(entry.environment.as_deref(), Some("local"));
    assert!(
        matches!(entry.sent, Some(SentRequest::Http { ref headers, .. }) if headers[0].1 == "Bearer secret")
    );
    assert_eq!(entry.body.as_ref().map(|body| body.stored), Some(8));
    assert_eq!(history.window(row.id, 0, 64).unwrap().text, "{\"id\":1}");
    assert!(fake.changed.load(Ordering::SeqCst) >= 1);
}

#[test]
fn given_a_body_the_event_carried_only_the_start_of_when_recorded_then_it_is_read_whole_from_the_engine()
 {
    let (_dir, fake, history) = opened(HistorySettings::default());
    let whole = "x".repeat(3 * 1024 * 1024);
    lock(&fake.bodies).insert("body-7".to_owned(), whole.clone().into_bytes());
    send(
        &history,
        "run-1",
        "req-a",
        body(&whole[..1024], whole.len() as u64, "body-7"),
        0,
    );
    history.flush();

    let id = history.list(&query()).unwrap()[0].id;
    let entry = history.entry(id).unwrap().unwrap();
    assert_eq!(
        entry.body.as_ref().map(|body| body.stored),
        Some(whole.len() as u64)
    );
    let window = history.window(id, 3 * 1024 * 1024 - 4, 64).unwrap();
    assert_eq!(window.text, "xxxx");
    assert!(window.eof);
}

#[test]
fn given_a_body_over_the_limit_when_recorded_then_it_is_kept_cut_and_marked() {
    let settings = HistorySettings {
        max_body_bytes: 10,
        ..HistorySettings::default()
    };
    let (_dir, _fake, history) = opened(settings);
    send(
        &history,
        "run-1",
        "req-a",
        body("é123456789abc", 14, "body-1"),
        0,
    );
    history.flush();

    let id = history.list(&query()).unwrap()[0].id;
    let kept = history.entry(id).unwrap().unwrap().body.unwrap();
    assert_eq!(kept.byte_length, 14);
    assert_eq!(kept.stored, 10);
}

#[test]
fn given_an_agent_claim_before_or_after_the_events_when_listed_then_the_entry_is_the_agents() {
    let (_dir, _fake, history) = opened(HistorySettings::default());
    let agent = HistoryAgent {
        client: Some("Claude Code".to_owned()),
        tool: "run".to_owned(),
        purpose: Some("check login".to_owned()),
    };
    history.attribute(ROOT, "run-1", agent.clone(), Some("staging".to_owned()));
    send(&history, "run-1", "req-a", body("{}", 2, "body-1"), 0);
    send(&history, "run-2", "req-b", body("{}", 2, "body-2"), 0);
    history.flush();
    history.attribute(ROOT, "run-2", agent.clone(), None);
    send(&history, "run-3", "req-c", body("{}", 2, "body-3"), 0);
    history.flush();

    let agents = history
        .list(&HistoryQuery {
            source: HistorySource::Agents,
            ..query()
        })
        .unwrap();
    let names: Vec<&str> = agents.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(names, ["req-b name", "req-a name"]);
    assert!(
        agents
            .iter()
            .all(|row| row.agent.as_deref() == Some("Claude Code"))
    );
    assert!(agents.iter().all(|row| row.via == HistoryVia::Mcp));
    let first = history.entry(agents[1].id).unwrap().unwrap();
    assert_eq!(first.environment.as_deref(), Some("staging"));
    assert_eq!(first.agent, Some(agent));
    let yours = history
        .list(&HistoryQuery {
            source: HistorySource::You,
            ..query()
        })
        .unwrap();
    assert_eq!(yours.len(), 1);
}

#[test]
fn given_more_entries_than_kept_when_one_more_is_written_then_the_oldest_goes() {
    let settings = HistorySettings {
        max_entries: 2,
        ..HistorySettings::default()
    };
    let (_dir, _fake, history) = opened(settings);
    for run in 1..=3 {
        send(
            &history,
            &format!("run-{run}"),
            &format!("req-{run}"),
            body("{}", 2, "body"),
            0,
        );
    }
    history.flush();

    let names: Vec<String> = history
        .list(&query())
        .unwrap()
        .into_iter()
        .map(|row| row.name)
        .collect();
    assert_eq!(names, ["req-3 name", "req-2 name"]);
}

#[test]
fn given_filters_when_listed_then_only_matching_entries_show() {
    let (_dir, _fake, history) = opened(HistorySettings::default());
    send(&history, "run-1", "login", body("{}", 2, "body-1"), 0);
    send(&history, "run-2", "orders", body("{}", 2, "body-2"), 4);
    history.flush();

    let failed = history
        .list(&HistoryQuery {
            outcome: HistoryOutcome::Failed,
            ..query()
        })
        .unwrap();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].name, "orders name");
    let found = history
        .list(&HistoryQuery {
            text: "LOGIN".to_owned(),
            ..query()
        })
        .unwrap();
    assert_eq!(found.len(), 1);
    let one = history
        .list(&HistoryQuery {
            node_id: Some("orders".to_owned()),
            ..query()
        })
        .unwrap();
    assert_eq!(one.len(), 1);
}

#[test]
fn given_agent_tool_calls_when_listed_then_the_timeline_shows_edits_and_refusals_and_settings_shows_all()
 {
    let (_dir, _fake, history) = opened(HistorySettings::default());
    let call = |tool: &str, outcome: McpOutcome| McpActivity {
        at: now(),
        tool: tool.to_owned(),
        outcome,
        duration_ms: 3,
        client: Some("Cursor".to_owned()),
        root: Some(ROOT.to_owned()),
        target: Some("Users/Create".to_owned()),
    };
    history.activity(call("read_request", McpOutcome::Ok));
    history.activity(call("write_request", McpOutcome::Ok));
    history.activity(call("run", McpOutcome::Refused));
    history.flush();

    let rows = history.list(&query()).unwrap();
    let tools: Vec<(&str, Option<&str>)> = rows
        .iter()
        .map(|row| (row.name.as_str(), row.outcome.as_deref()))
        .collect();
    assert_eq!(
        tools,
        [("run", Some("refused")), ("write_request", Some("ok"))]
    );
    assert!(
        rows.iter()
            .all(|row| row.kind == HistoryKind::Tool && row.id < 0)
    );
    assert_eq!(history.recent_activity(20).len(), 3);
    let requests = history
        .list(&HistoryQuery {
            requests_only: true,
            ..query()
        })
        .unwrap();
    assert!(requests.is_empty());
}

#[test]
fn given_recording_is_off_when_a_run_ends_then_nothing_is_kept() {
    let (_dir, _fake, history) = opened(HistorySettings {
        enabled: false,
        ..HistorySettings::default()
    });
    send(&history, "run-1", "req-a", body("{}", 2, "body-1"), 0);
    history.flush();

    assert!(history.list(&query()).unwrap().is_empty());
}

#[test]
fn given_entries_when_one_is_deleted_or_the_workspace_cleared_then_they_are_gone() {
    let (_dir, _fake, history) = opened(HistorySettings::default());
    send(&history, "run-1", "req-a", body("{}", 2, "body-1"), 0);
    send(&history, "run-2", "req-b", body("{}", 2, "body-2"), 0);
    history.flush();
    let rows = history.list(&query()).unwrap();

    assert_eq!(history.delete(rows[0].id).unwrap().as_deref(), Some(ROOT));
    assert_eq!(history.list(&query()).unwrap().len(), 1);
    assert!(history.window(rows[0].id, 0, 10).is_err());
    let status = history.status(|root| root.to_owned());
    assert_eq!(status.workspaces[0].entries, 1);
    history.clear(Some(ROOT)).unwrap();
    assert!(history.list(&query()).unwrap().is_empty());
}

#[test]
fn given_a_window_inside_a_codepoint_when_read_then_it_moves_to_whole_codepoints() {
    let (_dir, _fake, history) = opened(HistorySettings::default());
    send(&history, "run-1", "req-a", body("aéb", 4, "body-1"), 0);
    history.flush();
    let id = history.list(&query()).unwrap()[0].id;

    let window = history.window(id, 0, 2).unwrap();
    assert_eq!(window.text, "a");
    assert_eq!(window.next_offset, 1);
    let window = history.window(id, 2, 10).unwrap();
    assert_eq!(window.text, "b");
    assert_eq!(window.offset, 3);
}

#[test]
fn given_a_stored_body_when_searched_then_it_answers_as_the_engine_would() {
    let (_dir, _fake, history) = opened(HistorySettings::default());
    send(
        &history,
        "run-1",
        "req-a",
        body("{\"a\":1,\n\"b\":\"needle\"}", 21, "body-1"),
        0,
    );
    history.flush();
    let id = history.list(&query()).unwrap()[0].id;

    let found = history.search(id, "needle", None).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].line, 2);
    assert!(history.format(id).unwrap().contains("\n  \"a\": 1"));
}

#[cfg(unix)]
#[test]
fn given_a_new_file_when_opened_then_only_its_owner_can_read_it() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, _fake, _history) = opened(HistorySettings::default());
    let mode = std::fs::metadata(dir.path().join(HISTORY_FILE))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn given_the_command_line_run_by_an_agent_when_listed_then_the_entry_is_the_agents_through_the_cli()
{
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::default());
    let agent = HistoryAgent {
        client: Some("OpenCode".to_owned()),
        tool: "run".to_owned(),
        purpose: None,
    };
    let origin = Origin {
        via: HistoryVia::Cli,
        agent: Some(agent.clone()),
    };
    let cli = History::open(dir.path(), origin, Arc::clone(&fake) as Arc<dyn Ports>);
    send(&cli, "run-1", "req-a", body("{}", 2, "body-1"), 0);
    cli.close();

    let app = History::open(dir.path(), Origin::default(), fake as Arc<dyn Ports>);
    let rows = app
        .list(&HistoryQuery {
            source: HistorySource::Agents,
            ..query()
        })
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].via, HistoryVia::Cli);
    assert_eq!(rows[0].agent.as_deref(), Some("OpenCode"));
    assert_eq!(app.entry(rows[0].id).unwrap().unwrap().agent, Some(agent));
}

#[test]
fn given_another_process_writing_when_asked_then_the_change_is_seen_once() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::default());
    let app = History::open(
        dir.path(),
        Origin::default(),
        Arc::clone(&fake) as Arc<dyn Ports>,
    );
    assert!(!app.written_elsewhere());
    send(&app, "run-1", "req-a", body("{}", 2, "body-1"), 0);
    app.flush();
    assert!(!app.written_elsewhere());

    let cli = History::open(dir.path(), Origin::default(), fake as Arc<dyn Ports>);
    send(&cli, "run-2", "req-b", body("{}", 2, "body-2"), 0);
    cli.close();
    assert!(app.written_elsewhere());
    assert!(!app.written_elsewhere());
}

#[test]
fn given_two_writers_on_one_file_when_both_record_then_every_entry_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::default());
    let app = History::open(
        dir.path(),
        Origin::default(),
        Arc::clone(&fake) as Arc<dyn Ports>,
    );
    let cli = History::open(
        dir.path(),
        Origin {
            via: HistoryVia::Cli,
            agent: None,
        },
        Arc::clone(&fake) as Arc<dyn Ports>,
    );
    for index in 0..10 {
        send(
            &app,
            &format!("app-{index}"),
            "req-a",
            body("{}", 2, "body-1"),
            0,
        );
        send(
            &cli,
            &format!("cli-{index}"),
            "req-b",
            body("{}", 2, "body-2"),
            0,
        );
    }
    cli.close();
    app.flush();

    let rows = app.list(&query()).unwrap();
    assert_eq!(rows.len(), 20);
    assert_eq!(
        rows.iter().filter(|row| row.via == HistoryVia::Cli).count(),
        10
    );
}

#[test]
fn given_settings_saved_when_the_file_is_opened_again_then_they_are_read_from_it() {
    let (dir, fake, history) = opened(HistorySettings {
        enabled: false,
        max_entries: 7,
        ..HistorySettings::default()
    });
    history.close();

    let again = History::open(dir.path(), Origin::default(), fake as Arc<dyn Ports>);
    assert!(!again.settings().enabled);
    assert_eq!(again.settings().max_entries, 7);
}

fn kafka_row(seq: u64) -> KafkaMessageRow {
    KafkaMessageRow {
        seq,
        topic: "orders".to_owned(),
        partition: 0,
        offset: i64::try_from(seq).unwrap_or_default(),
        timestamp_ms: 1_700_000_000_000,
        key: None,
        value: Some(preman_runner::wire::KafkaPreview {
            text: format!("{{\"id\":\"order-{seq}\"}}"),
            format: "json".to_owned(),
            truncated: false,
            byte_length: 18,
            error: None,
        }),
        headers: Vec::new(),
    }
}

/// A consumer that kept `rows` records, then was stopped: a failure and no published body.
fn stopped_read(history: &History, rows: u64) {
    let run_id = "run-1".to_owned();
    let node_id = "read".to_owned();
    push(
        history,
        RunEvent::RunStart {
            run_id: run_id.clone(),
            total: 1,
        },
    );
    push(
        history,
        RunEvent::RequestStart {
            run_id: run_id.clone(),
            node_id: node_id.clone(),
            name: "Order Feed".to_owned(),
            iteration: 0,
        },
    );
    push(
        history,
        RunEvent::RequestSent {
            run_id: run_id.clone(),
            node_id: node_id.clone(),
            target: "CONSUME localhost:9092".to_owned(),
            sent: SentRequest::Kafka {
                brokers: vec!["localhost:9092".to_owned()],
                messages: Vec::new(),
                read: Some(serde_json::json!({ "topics": ["orders"] })),
            },
        },
    );
    let all: Vec<KafkaMessageRow> = (1..=rows).map(kafka_row).collect();
    for batch in all.chunks(100) {
        push(
            history,
            RunEvent::KafkaMessages {
                run_id: run_id.clone(),
                node_id: node_id.clone(),
                messages: batch.to_vec(),
                skipped: 0,
                scanned: rows,
                matched: rows,
                partitions: Vec::new(),
            },
        );
    }
    push(
        history,
        RunEvent::ResponseFailure {
            run_id: run_id.clone(),
            node_id: node_id.clone(),
            failure: ResponseFailure {
                stage: preman_runner::wire::FailureStage::Transport,
                message: "the run was stopped".to_owned(),
                details: Vec::new(),
                trailers: Default::default(),
                location: None,
                suggestion: None,
            },
        },
    );
    push(
        history,
        RunEvent::RequestEnd {
            run_id: run_id.clone(),
            node_id,
            exit_code: 2,
            return_code: None,
        },
    );
    push(
        history,
        RunEvent::RunEnd {
            run_id,
            exit_code: 2,
        },
    );
}

#[test]
fn given_a_stopped_read_that_kept_records_when_recorded_then_its_newest_rows_are_stored_and_sized()
{
    let (_dir, _fake, history) = opened(HistorySettings::default());
    stopped_read(&history, 600);
    history.flush();

    let row = &history.list(&query()).unwrap()[0];
    let entry = history.entry(row.id).unwrap().unwrap();
    let meta = entry.body.as_ref().expect("the kept rows are stored");
    let stored = history.window(row.id, 0, meta.stored).unwrap().text;
    let rows: Vec<KafkaMessageRow> = serde_json::from_str(&stored).expect("whole JSON");
    assert_eq!(rows.len(), KEPT_KAFKA_MESSAGES);
    assert_eq!(rows.last().map(|row| row.seq), Some(600));
    assert_eq!(meta.stored, stored.len() as u64);
    assert_eq!(meta.byte_length, meta.stored);
    assert_eq!(row.size, Some(meta.byte_length));
}

#[test]
fn given_a_read_past_the_body_limit_when_recorded_then_the_newest_whole_rows_that_fit_are_stored() {
    let limit = 4_000;
    let (_dir, _fake, history) = opened(HistorySettings {
        max_body_bytes: limit,
        ..HistorySettings::default()
    });
    stopped_read(&history, 50);
    history.flush();

    let row = &history.list(&query()).unwrap()[0];
    let entry = history.entry(row.id).unwrap().unwrap();
    let meta = entry.body.as_ref().expect("the kept rows are stored");
    let stored = history.window(row.id, 0, meta.stored).unwrap().text;
    let rows: Vec<KafkaMessageRow> = serde_json::from_str(&stored).expect("whole JSON");
    assert!(meta.stored <= limit, "{} > {limit}", meta.stored);
    assert!(!rows.is_empty() && rows.len() < 50, "{}", rows.len());
    assert_eq!(rows.last().map(|row| row.seq), Some(50));
    assert!(meta.byte_length > meta.stored);
}
