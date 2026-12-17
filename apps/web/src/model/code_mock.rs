//! A code mock's pane, as data (record 125): its state in words, the lines it wrote outside a
//! call, how often each `// @endpoint` was called, and its `pm.state` grouped by session. Pure,
//! so the pane only paints it.

use std::collections::VecDeque;

use protocol::mock::{
    AnswerKind, CapturedCall, CodeMock, CodeMockEndpoint, CodeMockState, MockLogRecord, MockStateValue, ScriptAnswer,
    ScriptEnd,
};

use crate::model::mock::{CallRing, DOT_FAILED, DOT_LISTENING, DOT_STOPPED, DOT_WARN, address_url};
use crate::model::response::Tone;

/// The lines the page holds, as many as the host's ring.
pub const LOG_KEPT: usize = 1000;
/// The header a call names its scenario with, as Postman reads it.
pub const SCENARIO_HEADER: &str = "x-mock-scenario";
/// The session every caller shares unless the mock keeps one per caller.
pub const SHARED_SESSION: &str = "shared";
const PARAM_PREFIX: char = ':';
const TEMPLATE_OPEN: &str = "{{";
const TEMPLATE_CLOSE: &str = "}}";
const CUT_MARK: char = '\u{2026}';

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LogLines {
    lines: VecDeque<MockLogRecord>,
}

impl LogLines {
    pub fn replace(&mut self, mut records: Vec<MockLogRecord>) {
        records.sort_by_key(|record| record.seq);
        let skip = records.len().saturating_sub(LOG_KEPT);
        self.lines = records.into_iter().skip(skip).collect();
    }

    /// A pushed batch; a line already held is not added twice.
    pub fn merge(&mut self, records: Vec<MockLogRecord>) {
        let mut newest = self.lines.back().map(|record| record.seq);
        for record in records {
            if newest.is_some_and(|newest| record.seq <= newest) {
                continue;
            }
            newest = Some(record.seq);
            self.lines.push_back(record);
        }
        let over = self.lines.len().saturating_sub(LOG_KEPT);
        self.lines.drain(..over);
    }

    pub fn clear(&mut self) {
        self.lines.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// The lines whose text holds `text`, oldest first, as a log reads.
    pub fn shown(&self, text: &str) -> Vec<MockLogRecord> {
        let wanted = text.trim().to_lowercase();
        self.lines
            .iter()
            .filter(|record| wanted.is_empty() || record.note.text.to_lowercase().contains(&wanted))
            .cloned()
            .collect()
    }
}

pub fn code_state_tag(state: &CodeMockState) -> (&'static str, Tone) {
    match state {
        CodeMockState::Stopped => ("Stopped", Tone::Neutral),
        CodeMockState::Listening { .. } => ("Listening", Tone::Ok),
        CodeMockState::Failed { .. } => ("Failed", Tone::Danger),
    }
}

/// A code mock's status dot in the sidebar, and the words its tooltip says: where it listens, or
/// why it does not.
pub fn code_sidebar_words(mock: &CodeMock) -> (&'static str, String) {
    match &mock.state {
        CodeMockState::Listening { address, .. } => (DOT_LISTENING, format!("Listening on {}", address_url(address))),
        CodeMockState::Failed { .. } => (DOT_FAILED, "Failed to start".to_owned()),
        CodeMockState::Stopped if mock.needs_node.is_some() => (DOT_WARN, "Needs Node".to_owned()),
        CodeMockState::Stopped => (DOT_STOPPED, "Stopped".to_owned()),
    }
}

pub fn code_failure_text(state: &CodeMockState) -> Option<String> {
    match state {
        CodeMockState::Failed {
            busy_port: Some(port), ..
        } => Some(format!(
            "Port {port} is in use. Start on another port or let preman pick one."
        )),
        CodeMockState::Failed { message, .. } => Some(message.clone()),
        _ => None,
    }
}

pub fn code_moved_note(state: &CodeMockState) -> Option<String> {
    match state {
        CodeMockState::Listening {
            moved_from: Some(port),
            address,
            ..
        } => Some(format!(
            "Port {port} was in use, so the mock listens on {}.",
            address_url(address)
        )),
        _ => None,
    }
}

/// What a call's `x-mock-scenario` line reads for `scenario`.
pub fn scenario_header(scenario: &str) -> String {
    format!("{SCENARIO_HEADER}: {scenario}")
}

/// The scenario calls without the header get: the one chosen for the next start, else the
/// manifest's default.
pub fn default_scenario<'a>(mock: &'a CodeMock, chosen: Option<&'a str>) -> &'a str {
    let named = chosen.filter(|name| mock.scenarios.iter().any(|scenario| scenario.name == *name));
    named
        .or_else(|| {
            mock.scenarios
                .iter()
                .find(|scenario| scenario.default)
                .map(|scenario| scenario.name.as_str())
        })
        .unwrap_or_default()
}

pub fn script_answer(call: &CapturedCall) -> Option<&ScriptAnswer> {
    match &call.answer {
        AnswerKind::Script(told) => Some(told),
        _ => None,
    }
}

/// How a call ended when its handler did not answer it, in one sentence.
pub fn end_sentence(end: &ScriptEnd) -> String {
    match end {
        ScriptEnd::Injected { condition, status } => format!("The scenario's {condition} condition answered {status}."),
        ScriptEnd::RateLimited { requests_per_minute } => {
            format!("Past the scenario's rate limit of {requests_per_minute} calls a minute.")
        }
        ScriptEnd::HandlerError { message, .. } => format!("The handler threw: {message}"),
        ScriptEnd::NoAnswer => "The handler ended without answering.".to_owned(),
        ScriptEnd::TimedOut { ms } => format!("The handler did not answer within {ms} ms."),
        ScriptEnd::Interrupted { ms } => format!("The script ran past {ms} ms and was stopped."),
        ScriptEnd::OutOfMemory => "The script ran out of memory and was stopped.".to_owned(),
        ScriptEnd::LoadFailed { message } => format!("The scenario's file did not load: {message}"),
    }
}

/// The route fact of a code mock's call: its scenario, and the one asked for when unknown.
pub fn scenario_fact(told: &ScriptAnswer) -> String {
    match &told.unknown_scenario {
        Some(asked) => format!("{}, no scenario \u{201c}{asked}\u{201d}", told.scenario),
        None => told.scenario.clone(),
    }
}

/// Whether `path` is one `pattern` stands for: `:name` and `{{name}}` take one segment each.
pub fn path_matches(pattern: &str, path: &str) -> bool {
    let wanted: Vec<&str> = pattern.trim_end_matches('/').split('/').collect();
    let asked: Vec<&str> = path.trim_end_matches('/').split('/').collect();
    wanted.len() == asked.len()
        && wanted.iter().zip(&asked).all(|(want, ask)| {
            want == ask
                || (!ask.is_empty()
                    && (want.starts_with(PARAM_PREFIX)
                        || (want.starts_with(TEMPLATE_OPEN) && want.ends_with(TEMPLATE_CLOSE))))
        })
}

/// One `// @endpoint` with how often the calls held hit it and when last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointRow {
    pub endpoint: CodeMockEndpoint,
    pub calls: usize,
    pub last: Option<u64>,
}

pub fn endpoint_rows(endpoints: &[CodeMockEndpoint], calls: &CallRing) -> Vec<EndpointRow> {
    endpoints
        .iter()
        .map(|endpoint| {
            let hits = calls
                .newest_first()
                .filter(|call| {
                    call.method.eq_ignore_ascii_case(&endpoint.method) && path_matches(&endpoint.path, &call.path)
                })
                .map(|call| call.at);
            let (mut count, mut last) = (0, None);
            for at in hits {
                count += 1;
                last = last.max(Some(at));
            }
            EndpointRow {
                endpoint: endpoint.clone(),
                calls: count,
                last,
            }
        })
        .collect()
}

/// The sessions that hold values, `shared` first.
pub fn state_sessions(values: &[MockStateValue]) -> Vec<String> {
    let mut sessions: Vec<String> = Vec::new();
    for value in values {
        if !sessions.contains(&value.session) {
            sessions.push(value.session.clone());
        }
    }
    sessions.sort_by_key(|session| (session != SHARED_SESSION, session.clone()));
    sessions
}

/// A kept value as the pane shows it: JSON laid out on lines, the text as kept when it is not.
pub fn value_text(value: &str) -> String {
    serde_json::from_str::<serde_json::Value>(value)
        .ok()
        .and_then(|parsed| serde_json::to_string_pretty(&parsed).ok())
        .unwrap_or_else(|| value.to_owned())
}

/// The first `limit` characters of a value on one line, for its row.
pub fn value_preview(value: &str, limit: usize) -> String {
    let line: String = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= limit {
        line
    } else {
        let mut cut: String = line.chars().take(limit).collect();
        cut.push(CUT_MARK);
        cut
    }
}

/// A new scenario's name as the manifest takes it.
pub fn scenario_name_problem(name: &str, mock: &CodeMock) -> Option<String> {
    let name = name.trim();
    if name.is_empty()
        || !name
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric() || letter == '-' || letter == '_')
    {
        Some("Use letters, digits, dashes and underscores.".to_owned())
    } else if mock.scenarios.iter().any(|scenario| scenario.name == name) {
        Some(format!("The mock has a scenario named \u{201c}{name}\u{201d}."))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::mock::{CodeMockScenario, ScriptNote};

    fn record(seq: u64) -> MockLogRecord {
        MockLogRecord {
            seq,
            at: seq,
            note: ScriptNote {
                kind: "log".to_owned(),
                text: format!("line {seq}"),
                detail: None,
            },
        }
    }

    fn endpoint(method: &str, path: &str) -> CodeMockEndpoint {
        CodeMockEndpoint {
            method: method.to_owned(),
            path: path.to_owned(),
            line: 1,
        }
    }

    fn call(id: u64, method: &str, path: &str) -> CapturedCall {
        serde_json::from_value(serde_json::json!({
            "id": id, "at": id * 10, "method": method, "path": path, "query": "", "headers": [], "body": "",
            "bodyEncoding": "text", "bodySize": 0, "clipped": false, "remote": "127.0.0.1:1",
            "answer": {"kind": "noMatch"}, "status": 200, "durationMs": 1
        }))
        .unwrap()
    }

    #[test]
    fn given_batches_crossing_a_read_when_merged_then_each_line_is_held_once_and_the_ring_is_capped() {
        let mut lines = LogLines::default();
        lines.replace((1..=3).map(record).collect());
        lines.merge((2..=LOG_KEPT as u64 + 5).map(record).collect());
        assert_eq!(lines.shown("").len(), LOG_KEPT);
        assert_eq!(lines.shown("").first().map(|record| record.seq), Some(6));
        assert_eq!(lines.shown("line 1005").len(), 1);
    }

    #[test]
    fn given_endpoint_patterns_when_paths_are_matched_then_parameters_take_one_segment() {
        assert!(path_matches("/cart/:id", "/cart/42"));
        assert!(path_matches("/cart/{{id}}", "/cart/42/"));
        assert!(!path_matches("/cart/:id", "/cart"));
        assert!(!path_matches("/cart/:id", "/cart/42/items"));
        assert!(path_matches("/", "/"));
    }

    #[test]
    fn given_calls_when_endpoints_are_counted_then_method_and_path_must_both_match() {
        let mut ring = CallRing::default();
        ring.replace(vec![
            call(1, "POST", "/cart/items"),
            call(2, "get", "/cart"),
            call(3, "POST", "/cart/items"),
        ]);
        let rows = endpoint_rows(&[endpoint("POST", "/cart/items"), endpoint("POST", "/checkout")], &ring);
        assert_eq!((rows[0].calls, rows[0].last), (2, Some(30)));
        assert_eq!((rows[1].calls, rows[1].last), (0, None));
    }

    #[test]
    fn given_values_in_sessions_when_grouped_then_shared_comes_first() {
        let value = |session: &str| MockStateValue {
            session: session.to_owned(),
            key: "k".to_owned(),
            value: "1".to_owned(),
            size: 1,
            changed_at: 0,
            caused_by: None,
        };
        let sessions = state_sessions(&[value("zed"), value("shared"), value("alice"), value("zed")]);
        assert_eq!(sessions, ["shared", "alice", "zed"]);
    }

    #[test]
    fn given_values_when_shown_then_json_is_laid_out_and_rows_are_cut() {
        assert_eq!(value_text("{\"a\":[1]}"), "{\n  \"a\": [\n    1\n  ]\n}");
        assert_eq!(value_text("not json"), "not json");
        assert_eq!(value_preview("[1, 2, 3]", 4), "[1, \u{2026}");
    }

    #[test]
    fn given_a_chosen_scenario_when_the_default_is_asked_then_a_gone_one_falls_back_to_the_manifest() {
        let mock = CodeMock {
            scenarios: vec![
                CodeMockScenario {
                    name: "default".to_owned(),
                    default: true,
                    ..CodeMockScenario::default()
                },
                CodeMockScenario {
                    name: "slow".to_owned(),
                    ..CodeMockScenario::default()
                },
            ],
            ..CodeMock::default()
        };
        assert_eq!(default_scenario(&mock, Some("slow")), "slow");
        assert_eq!(default_scenario(&mock, Some("gone")), "default");
        assert_eq!(default_scenario(&mock, None), "default");
        assert!(scenario_name_problem("flaky", &mock).is_none());
        assert!(scenario_name_problem("slow", &mock).is_some());
        assert!(scenario_name_problem("two words", &mock).is_some());
    }
}
