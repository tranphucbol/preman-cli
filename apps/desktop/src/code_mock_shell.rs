//! What the shell adds to the engine calls about a code mock (record 125): it remembers the
//! settings the window started it with, hands the host the `pm.state` history kept for it, keeps
//! each change the host pushes back, and answers from history when the mock does not run.

use preman_history::History;
use preman_history::model::{MockStateChange as KeptChange, MockStateRow};
use protocol::mock::{CapturedCall, CodeMockState, MockStateChange, MockStateValue};
use protocol::{EngineCall, EngineError, EngineResponse};

use crate::hosts::{Hosts, Reply};
use crate::store::Store;

/// Fills in what the host cannot know before the call goes to it.
pub fn prepare(store: &Store, history: Option<&History>, root: &str, call: &mut EngineCall) -> Result<(), String> {
    if let EngineCall::CodeMockStart {
        mock, settings, kept, ..
    } = call
    {
        store
            .save_code_mock_settings(root, mock, settings)
            .map_err(|error| format!("the code mock settings could not be saved: {error}"))?;
        if let Some(history) = history {
            *kept = history
                .mock_state(root, mock, None)
                .unwrap_or_default()
                .into_iter()
                .map(value_of)
                .collect();
        }
    }
    Ok(())
}

/// The host's answer, or history's when it said the mock does not run (`null`).
pub fn settle(history: Option<&History>, root: &str, call: &EngineCall, reply: Option<Reply>) -> Option<Reply> {
    let Some(Reply::Json(text)) = &reply else {
        return reply;
    };
    let Ok(EngineResponse::Ok { id, data, .. }) = serde_json::from_str::<EngineResponse>(text) else {
        return reply;
    };
    if !data.is_null() {
        return reply;
    }
    let answer = match (call, history) {
        (EngineCall::CodeMockStateRead { mock, session }, Some(history)) => history
            .mock_state(root, mock, session.as_deref())
            .map(|rows| serde_json::json!(rows.into_iter().map(value_of).collect::<Vec<_>>())),
        (EngineCall::CodeMockStateRead { .. }, None) => Ok(serde_json::json!([])),
        (EngineCall::CodeMockStateDelete { mock, session, key }, Some(history)) => history
            .delete_mock_state(root, mock, Some(session), Some(key))
            .map(|gone| serde_json::json!(gone > 0)),
        (EngineCall::CodeMockStateClear { mock, session }, Some(history)) => history
            .delete_mock_state(root, mock, session.as_deref(), None)
            .map(|gone| serde_json::json!(gone)),
        (EngineCall::CodeMockStateDelete { .. }, None) => Ok(serde_json::json!(false)),
        (EngineCall::CodeMockStateClear { .. }, None) => Ok(serde_json::json!(0)),
        _ => return reply,
    };
    let response = match answer {
        Ok(data) => EngineResponse::ok(id, &data),
        Err(message) => EngineResponse::err(
            id,
            EngineError {
                message: format!("the mock's kept state could not be read: {message}"),
                details: Vec::new(),
                exit_code: 1,
            },
        ),
    };
    serde_json::to_string(&response).ok().map(Reply::Json)
}

/// A running code mock's calls into history, its state changes kept, and its host pinned while
/// it listens (decision 16). Answers whether `push` was a code mock's.
pub fn follow(hosts: &Hosts, history: Option<&History>, root: &str, push: &protocol::EnginePush) -> bool {
    use protocol::EnginePush;
    match push {
        EnginePush::CodeMockCalls { session, calls, .. } => {
            if let Some(history) = history {
                for call in calls {
                    history.observe_mock(root, session, call);
                }
            }
        }
        EnginePush::CodeMockStateChanged { mock, change } => {
            if let Some(history) = history {
                history.observe_mock_state(root, &kept_change(mock, change));
            }
        }
        EnginePush::CodeMockState { mock, state } => match state {
            CodeMockState::Listening { .. } => hosts.pin(root, mock),
            _ => hosts.unpin(root, mock),
        },
        EnginePush::CodeMocks { .. } | EnginePush::CodeMockLogs { .. } => {}
        _ => return false,
    }
    true
}

/// The calls as the window gets them: without bodies, which it reads one at a time.
pub fn summaries(calls: &[CapturedCall]) -> Vec<CapturedCall> {
    calls.iter().cloned().map(protocol::mock::mock_summary).collect()
}

fn value_of(row: MockStateRow) -> MockStateValue {
    MockStateValue {
        session: row.session,
        key: row.key,
        value: row.value,
        size: row.size,
        changed_at: row.changed_at,
        caused_by: row.caused_by,
    }
}

fn kept_change(mock: &str, change: &MockStateChange) -> KeptChange {
    KeptChange {
        mock: mock.to_owned(),
        session: change.session.clone(),
        key: change.key.clone(),
        value: change.value.clone(),
        at: change.at,
        caused_by: change.caused_by.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(data: serde_json::Value) -> Option<Reply> {
        serde_json::to_string(&EngineResponse::ok(1, &data))
            .ok()
            .map(Reply::Json)
    }

    fn data(reply: Option<Reply>) -> serde_json::Value {
        match reply {
            Some(Reply::Json(text)) => match serde_json::from_str::<EngineResponse>(&text).unwrap() {
                EngineResponse::Ok { data, .. } => data,
                EngineResponse::Err { error, .. } => panic!("{}", error.message),
            },
            _ => panic!("no answer"),
        }
    }

    #[test]
    fn given_a_running_mock_when_its_state_is_read_then_the_hosts_answer_stands() {
        let call = EngineCall::CodeMockStateRead {
            mock: "cart".to_owned(),
            session: None,
        };
        let values = serde_json::json!([{ "session": "shared", "key": "cart" }]);

        let settled = settle(None, "/ws", &call, reply(values.clone()));

        assert_eq!(data(settled), values);
    }

    #[test]
    fn given_a_stopped_mock_and_no_history_when_its_state_is_asked_then_nothing_is_kept() {
        let read = EngineCall::CodeMockStateRead {
            mock: "cart".to_owned(),
            session: None,
        };
        let delete = EngineCall::CodeMockStateDelete {
            mock: "cart".to_owned(),
            session: "shared".to_owned(),
            key: "cart".to_owned(),
        };
        let clear = EngineCall::CodeMockStateClear {
            mock: "cart".to_owned(),
            session: None,
        };

        let null = || reply(serde_json::Value::Null);

        assert_eq!(data(settle(None, "/ws", &read, null())), serde_json::json!([]));
        assert_eq!(data(settle(None, "/ws", &delete, null())), serde_json::json!(false));
        assert_eq!(data(settle(None, "/ws", &clear, null())), serde_json::json!(0));
        assert_eq!(
            data(settle(None, "/ws", &EngineCall::CodeMocks, null())),
            serde_json::Value::Null,
            "a call that is not about state is left as the host answered it"
        );
    }
}
