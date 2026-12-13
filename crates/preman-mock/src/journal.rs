//! The listener's own record of the calls it answered (decision 22), served under
//! [`RESERVED_PREFIX`] so a test asserts that a call arrived with a plain HTTP request and no
//! sleep. It lives in memory and only as long as the listener: history keeps captures across
//! runs, the journal answers the run in front of the test.
//!
//! Only a peer on loopback is answered; a journal call is never captured, so reading the journal
//! does not change it.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::json;
use tokio::sync::watch;
use tokio::time::Instant;

use crate::RESERVED_PREFIX;
use crate::answer::{Answer, allow_origin, header, preflight_answer};
use crate::capture::CapturedCall;
use crate::conflict::{conflicts, routes_document};
use crate::matcher::CallHead;
use crate::route::{RouteTable, parse_query, percent_decode};

/// The calls the journal keeps; the oldest go first.
pub const JOURNAL_CALLS: usize = 1000;
/// The longest a `wait` holds an answer.
pub const JOURNAL_WAIT_MAX_MS: u64 = 30_000;
/// `x-preman-mock` on the journal's own answers.
pub const ANSWER_JOURNAL: &str = "journal";

const CALLS_PATH: &str = "/__preman/calls";
const ROUTES_PATH: &str = "/__preman/routes";
const GET: &str = "GET";
const DELETE: &str = "DELETE";
const OPTIONS: &str = "OPTIONS";
const ORIGIN: &str = "origin";
const ACCESS_CONTROL_REQUEST_METHOD: &str = "access-control-request-method";
/// A path filter ending in it matches every path that starts with what is before it.
const PREFIX_MARK: char = '*';
const OK: u16 = 200;
const CLEARED: u16 = 204;
const BAD_QUERY: u16 = 400;
const FORBIDDEN: u16 = 403;
const NOT_FOUND: u16 = 404;
const WRONG_METHOD: u16 = 405;

/// `GET /__preman/calls`'s filters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JournalQuery {
    /// Case-insensitive.
    pub method: Option<String>,
    /// The call's path once percent-decoded: exact, or a prefix ending in `*`.
    pub path: Option<String>,
    /// A [`CapturedCall`] id; only later calls.
    pub since: Option<u64>,
    /// Hold the answer until one call matches, capped at [`JOURNAL_WAIT_MAX_MS`].
    pub wait_ms: u64,
    /// With `since`, the first this many after it; without, the newest this many.
    pub limit: usize,
}

impl Default for JournalQuery {
    fn default() -> Self {
        JournalQuery {
            method: None,
            path: None,
            since: None,
            wait_ms: 0,
            limit: JOURNAL_CALLS,
        }
    }
}

impl JournalQuery {
    /// The filters of a `GET /__preman/calls` query string; an unknown key is ignored.
    pub fn parse(query: &str) -> Result<JournalQuery, String> {
        let mut parsed = JournalQuery::default();
        for (key, value) in parse_query(query) {
            match key.as_str() {
                "method" if !value.is_empty() => parsed.method = Some(value),
                "path" if !value.is_empty() => parsed.path = Some(value),
                "since" => parsed.since = Some(number(&key, &value)?),
                "wait" => parsed.wait_ms = number(&key, &value)?.min(JOURNAL_WAIT_MAX_MS),
                "limit" => {
                    let limit = number(&key, &value)?;
                    parsed.limit = usize::try_from(limit).unwrap_or(usize::MAX).max(1);
                }
                _ => {}
            }
        }
        Ok(parsed)
    }

    pub fn matches(&self, call: &CapturedCall) -> bool {
        let method = self
            .method
            .as_deref()
            .is_none_or(|method| method.eq_ignore_ascii_case(&call.method));
        let since = self.since.is_none_or(|since| call.id > since);
        let path = self.path.as_deref().is_none_or(|wanted| {
            let path = percent_decode(&call.path, false);
            match wanted.strip_suffix(PREFIX_MARK) {
                Some(prefix) => path.starts_with(prefix),
                None => path == wanted,
            }
        });
        method && since && path
    }
}

fn number(key: &str, value: &str) -> Result<u64, String> {
    value
        .trim()
        .parse::<u64>()
        .map_err(|_| format!("{key} must be a whole number, not \"{value}\""))
}

/// The kept calls and a signal that moves with each one added.
pub(crate) struct Journal {
    calls: Mutex<VecDeque<CapturedCall>>,
    latest: watch::Sender<u64>,
}

impl Journal {
    pub(crate) fn new() -> Journal {
        Journal {
            calls: Mutex::new(VecDeque::new()),
            latest: watch::Sender::new(0),
        }
    }

    fn calls(&self) -> MutexGuard<'_, VecDeque<CapturedCall>> {
        self.calls.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn push(&self, call: CapturedCall) {
        let id = call.id;
        {
            let mut calls = self.calls();
            calls.push_back(call);
            while calls.len() > JOURNAL_CALLS {
                calls.pop_front();
            }
        }
        self.latest.send_replace(id);
    }

    pub(crate) fn clear(&self) {
        self.calls().clear();
    }

    pub(crate) fn read(&self, query: &JournalQuery) -> Vec<CapturedCall> {
        let calls = self.calls();
        let matching = calls.iter().filter(|call| query.matches(call));
        if query.since.is_some() {
            return matching.take(query.limit).cloned().collect();
        }
        let matching: Vec<&CapturedCall> = matching.collect();
        let skip = matching.len().saturating_sub(query.limit);
        matching.into_iter().skip(skip).cloned().collect()
    }

    /// What matches now, or, with a wait, the first calls that match before it runs out. A stop
    /// answers at once with what there is.
    pub(crate) async fn wait(
        &self,
        query: &JournalQuery,
        mut stopping: watch::Receiver<Option<Duration>>,
    ) -> Vec<CapturedCall> {
        let deadline = Instant::now() + Duration::from_millis(query.wait_ms);
        let mut added = self.latest.subscribe();
        loop {
            // Marked seen before the read, so a call added after it wakes the wait below.
            added.borrow_and_update();
            let found = self.read(query);
            if !found.is_empty() || query.wait_ms == 0 || stopping.borrow().is_some() {
                return found;
            }
            tokio::select! {
                changed = tokio::time::timeout_at(deadline, added.changed()) => {
                    if !matches!(changed, Ok(Ok(()))) {
                        return Vec::new();
                    }
                }
                _ = stopping.changed() => return Vec::new(),
            }
        }
    }
}

/// Whether the listener answers this path itself.
pub(crate) fn is_reserved(path: &str) -> bool {
    path.starts_with(RESERVED_PREFIX) || path == RESERVED_PREFIX.trim_end_matches('/')
}

/// `403`: the journal holds what the calls carried, so only this machine may read it.
pub(crate) fn forbidden_answer() -> Answer {
    Answer::json(
        FORBIDDEN,
        &json!({ "error": "the mock's journal answers only calls from this machine" }),
        crate::answer::ANSWER_REFUSED,
    )
}

/// The journal's answer to one call under [`RESERVED_PREFIX`] from loopback.
pub(crate) async fn journal_answer(
    journal: &Journal,
    table: &RouteTable,
    call: &CallHead<'_>,
    stopping: watch::Receiver<Option<Duration>>,
) -> Answer {
    let origin = header(call.headers, ORIGIN);
    let method = call.method.to_uppercase();
    let mut answer =
        if method == OPTIONS && header(call.headers, ACCESS_CONTROL_REQUEST_METHOD).is_some() {
            preflight_answer(call)
        } else {
            match (call.path, method.as_str()) {
                (CALLS_PATH, GET) => match JournalQuery::parse(call.query) {
                    Ok(query) => {
                        let calls = journal.wait(&query, stopping).await;
                        Answer::json(OK, &json!({ "calls": calls }), ANSWER_JOURNAL)
                    }
                    Err(message) => {
                        Answer::json(BAD_QUERY, &json!({ "error": message }), ANSWER_JOURNAL)
                    }
                },
                (CALLS_PATH, DELETE) => {
                    journal.clear();
                    Answer::new(CLEARED, Vec::new(), Vec::new(), ANSWER_JOURNAL)
                }
                (ROUTES_PATH, GET) => {
                    let document = routes_document(table, &conflicts(table));
                    Answer::json(OK, &serde_json::Value::Object(document), ANSWER_JOURNAL)
                }
                (CALLS_PATH, _) => not_allowed(&method, "GET, DELETE"),
                (ROUTES_PATH, _) => not_allowed(&method, GET),
                _ => Answer::json(
                    NOT_FOUND,
                    &json!({
                        "error": format!("the mock serves nothing at {} {}", method, call.path),
                        "paths": [CALLS_PATH, ROUTES_PATH],
                    }),
                    crate::answer::ANSWER_NO_MATCH,
                ),
            }
        };
    allow_origin(&mut answer, origin);
    answer
}

fn not_allowed(method: &str, allowed: &str) -> Answer {
    let mut answer = Answer::json(
        WRONG_METHOD,
        &json!({ "error": format!("{method} is not answered here; use {allowed}") }),
        ANSWER_JOURNAL,
    );
    answer.headers.push(("allow".into(), allowed.into()));
    answer
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::{AnswerKind, BodyEncoding};

    fn call(id: u64, method: &str, path: &str) -> CapturedCall {
        CapturedCall {
            id,
            at: id,
            method: method.into(),
            path: path.into(),
            query: String::new(),
            headers: Vec::new(),
            body: String::new(),
            body_encoding: BodyEncoding::Text,
            body_size: 0,
            clipped: false,
            remote: "127.0.0.1:1".into(),
            answer: AnswerKind::NoMatch,
            status: 404,
            duration_ms: 0,
            response: None,
        }
    }

    fn ids(calls: &[CapturedCall]) -> Vec<u64> {
        calls.iter().map(|call| call.id).collect()
    }

    #[test]
    fn given_query_string_when_parsed_then_filters_read() {
        let query = JournalQuery::parse("method=post&path=%2Fhooks%2F*&since=4&wait=99999&limit=2")
            .unwrap();
        assert_eq!(
            query,
            JournalQuery {
                method: Some("post".into()),
                path: Some("/hooks/*".into()),
                since: Some(4),
                wait_ms: JOURNAL_WAIT_MAX_MS,
                limit: 2,
            }
        );
        assert_eq!(
            JournalQuery::parse("wait=soon"),
            Err("wait must be a whole number, not \"soon\"".into())
        );
    }

    #[test]
    fn given_filters_when_read_then_method_path_and_since_narrow() {
        let journal = Journal::new();
        journal.push(call(1, "POST", "/hooks/payment"));
        journal.push(call(2, "GET", "/hooks/payment"));
        journal.push(call(3, "POST", "/hooks/refund%20one"));
        journal.push(call(4, "POST", "/login"));
        let read = |query: &str| ids(&journal.read(&JournalQuery::parse(query).unwrap()));
        assert_eq!(read("path=/hooks/payment"), [1, 2]);
        assert_eq!(read("path=/hooks/*&method=post"), [1, 3]);
        assert_eq!(read("path=/hooks/refund one"), [3]);
        assert_eq!(read("since=2"), [3, 4]);
        assert_eq!(read("since=1&limit=2"), [2, 3]);
        assert_eq!(read("limit=2"), [3, 4]);
    }

    #[test]
    fn given_more_calls_than_kept_when_pushed_then_oldest_dropped() {
        let journal = Journal::new();
        for id in 1..=(JOURNAL_CALLS as u64 + 1) {
            journal.push(call(id, "GET", "/"));
        }
        let kept = journal.read(&JournalQuery::default());
        assert_eq!(kept.len(), JOURNAL_CALLS);
        assert_eq!(kept[0].id, 2);
    }

    #[test]
    fn given_reserved_paths_when_checked_then_only_the_prefix_is_reserved() {
        assert!(is_reserved("/__preman/calls"));
        assert!(is_reserved("/__preman"));
        assert!(!is_reserved("/__premanx"));
        assert!(!is_reserved("/calls"));
    }
}
