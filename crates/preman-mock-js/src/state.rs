//! `pm.state`: one store per running code mock, one copy per session (decisions 14 and 15).
//! Values are JSON; every call is answered at once, the script sees a promise.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::SHARED_SESSION;

/// The most one value may weigh, as JSON.
pub const STATE_VALUE_MAX: usize = 1024 * 1024;
/// The most one session may weigh: its keys and values, as JSON.
pub const STATE_SESSION_MAX: usize = 16 * 1024 * 1024;
/// A changed value longer than this is told by its size in the call's notes.
pub const STATE_NOTE_VALUE_MAX: usize = 16 * 1024;

/// A change the store made, for the call's notes and for whatever keeps the store.
#[derive(Clone, Debug, PartialEq)]
pub struct StateChange {
    pub session: String,
    /// `set`, `delete`, `increment`, `push`, `addToSet`, `clear` or `reset`.
    pub action: String,
    /// `None` for `clear` and `reset`.
    pub key: Option<String>,
    /// The value after the change; `None` when the key is gone.
    pub value: Option<Value>,
    /// The call that made it, `POST /cart/items`; `None` for a timer or the person.
    pub caused_by: Option<String>,
}

/// One value kept from an earlier run.
#[derive(Clone, Debug, PartialEq)]
pub struct KeptValue {
    pub session: String,
    pub key: String,
    pub value: Value,
}

/// Whatever keeps a mock's state past the process: the front end's history file (decision 14).
/// The store answers the script from memory; the keeper is told each change after it is made.
pub trait StateKeeper: Send + Sync {
    /// What the mock left last time, in the order its keys were first set.
    fn kept(&self) -> Vec<KeptValue>;
    fn changed(&self, change: &StateChange);
}

impl StateChange {
    /// The note line: `pm.state set "cart" (shared)`.
    pub fn text(&self) -> String {
        match &self.key {
            Some(key) => format!(
                "pm.state {} {} ({})",
                self.action,
                Value::String(key.clone()),
                self.session
            ),
            None => format!("pm.state {} ({})", self.action, self.session),
        }
    }

    /// The value it wrote, as JSON, or its size when it is long.
    pub fn detail(&self) -> Option<String> {
        let value = self.value.as_ref()?;
        let text = value.to_string();
        if text.len() > STATE_NOTE_VALUE_MAX {
            return Some(format!("<{} bytes>", text.len()));
        }
        Some(text)
    }
}

#[derive(Clone, Debug, Default)]
struct Session {
    values: Map<String, Value>,
    bytes: usize,
}

impl Session {
    fn weight(key: &str, value: &Value) -> usize {
        key.len() + value.to_string().len()
    }

    fn put(&mut self, key: &str, value: Value) -> Result<(), String> {
        let added = Session::weight(key, &value);
        if added - key.len() > STATE_VALUE_MAX {
            return Err(format!(
                "pm.state cannot keep {}: its value is {} bytes, past the {STATE_VALUE_MAX} a value may hold",
                Value::String(key.into()),
                added - key.len()
            ));
        }
        let removed = self
            .values
            .get(key)
            .map_or(0, |old| Session::weight(key, old));
        let bytes = self.bytes - removed + added;
        if bytes > STATE_SESSION_MAX {
            return Err(format!(
                "pm.state cannot keep {}: the session would hold {bytes} bytes, past its {STATE_SESSION_MAX}",
                Value::String(key.into())
            ));
        }
        self.bytes = bytes;
        self.values.insert(key.to_string(), value);
        Ok(())
    }

    fn remove(&mut self, key: &str) -> Option<Value> {
        let old = self.values.shift_remove(key)?;
        self.bytes -= Session::weight(key, &old);
        Some(old)
    }
}

/// Every session's values. The shared session always exists; the others come with their first
/// write.
#[derive(Clone, Debug, Default)]
pub struct StateStore {
    sessions: BTreeMap<String, Session>,
}

/// What one operation answered and what it changed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StateAnswer {
    /// `None` is `undefined`.
    pub value: Option<Value>,
    pub change: Option<StateChange>,
}

impl StateStore {
    pub fn new() -> Self {
        StateStore::default()
    }

    /// A store holding what a keeper kept.
    pub fn from_kept(kept: Vec<KeptValue>) -> Self {
        let mut store = StateStore::new();
        for value in kept {
            store.restore(&value.session, &value.key, value.value);
        }
        store
    }

    /// Runs one `pm.state` method. `args` are the method's arguments after the key.
    pub fn apply(
        &mut self,
        session: &str,
        op: &str,
        key: Option<&str>,
        args: &[Value],
    ) -> Result<StateAnswer, String> {
        let needs_key = || key.ok_or_else(|| format!("pm.state.{op} needs a key"));
        let first = || args.first().cloned().unwrap_or(Value::Null);
        let answer = |value: Option<Value>| {
            Ok(StateAnswer {
                value,
                change: None,
            })
        };
        let changed =
            |value: Option<Value>, action: &str, key: Option<&str>, after: Option<Value>| {
                Ok(StateAnswer {
                    value,
                    change: Some(StateChange {
                        session: session.to_string(),
                        action: action.to_string(),
                        key: key.map(str::to_string),
                        value: after,
                        caused_by: None,
                    }),
                })
            };
        match op {
            "get" => answer(self.get(session, needs_key()?).cloned()),
            "has" => answer(Some(Value::Bool(self.get(session, needs_key()?).is_some()))),
            "keys" => answer(Some(Value::Array(
                self.values(session)
                    .map(|values| values.keys().cloned().map(Value::String).collect())
                    .unwrap_or_default(),
            ))),
            "size" => answer(Some(Value::from(self.values(session).map_or(0, Map::len)))),
            "toObject" => answer(Some(Value::Object(
                self.values(session).cloned().unwrap_or_default(),
            ))),
            "set" => {
                let key = needs_key()?;
                let value = first();
                self.session(session).put(key, value.clone())?;
                changed(None, op, Some(key), Some(value))
            }
            "delete" => {
                let key = needs_key()?;
                let removed = self.sessions.get_mut(session).and_then(|s| s.remove(key));
                if removed.is_none() {
                    return answer(Some(Value::Bool(false)));
                }
                changed(Some(Value::Bool(true)), op, Some(key), None)
            }
            "increment" => {
                let key = needs_key()?;
                let delta = match args.first() {
                    None | Some(Value::Null) => 1.0,
                    Some(value) => value
                        .as_f64()
                        .ok_or_else(|| format!("pm.state.increment needs a number, not {value}"))?,
                };
                let now = match self.get(session, key) {
                    None | Some(Value::Null) => 0.0,
                    Some(value) => value.as_f64().ok_or_else(|| {
                        format!(
                            "pm.state.increment({}): the value is not a number",
                            Value::String(key.into())
                        )
                    })?,
                };
                let next = number(now + delta);
                self.session(session).put(key, next.clone())?;
                changed(Some(next.clone()), op, Some(key), Some(next))
            }
            "push" => {
                let key = needs_key()?;
                let mut list = self.list(session, key, op)?;
                list.extend(args.iter().cloned());
                let length = list.len();
                let after = Value::Array(list);
                self.session(session).put(key, after.clone())?;
                changed(Some(Value::from(length)), op, Some(key), Some(after))
            }
            "addToSet" => {
                let key = needs_key()?;
                let mut list = self.list(session, key, op)?;
                let value = first();
                if list.contains(&value) {
                    return answer(Some(Value::Bool(false)));
                }
                list.push(value);
                let after = Value::Array(list);
                self.session(session).put(key, after.clone())?;
                changed(Some(Value::Bool(true)), op, Some(key), Some(after))
            }
            "clear" | "reset" => {
                self.clear(session);
                changed(None, op, None, None)
            }
            other => Err(format!("pm.state has no method {other}")),
        }
    }

    pub fn get(&self, session: &str, key: &str) -> Option<&Value> {
        self.sessions.get(session)?.values.get(key)
    }

    /// A session's values in the order they were first set.
    pub fn values(&self, session: &str) -> Option<&Map<String, Value>> {
        self.sessions.get(session).map(|s| &s.values)
    }

    /// The sessions that hold something, the shared one first.
    pub fn sessions(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .sessions
            .iter()
            .filter(|(_, s)| !s.values.is_empty())
            .map(|(name, _)| name.clone())
            .collect();
        names.sort_by_key(|name| name != SHARED_SESSION);
        names
    }

    /// Puts a value back as it was kept, without the size checks a script's write gets.
    pub fn restore(&mut self, session: &str, key: &str, value: Value) {
        let kept = self.session(session);
        if let Some(old) = kept.values.get(key) {
            kept.bytes -= Session::weight(key, old);
        }
        kept.bytes += Session::weight(key, &value);
        kept.values.insert(key.to_string(), value);
    }

    pub fn delete(&mut self, session: &str, key: &str) -> bool {
        self.sessions
            .get_mut(session)
            .and_then(|s| s.remove(key))
            .is_some()
    }

    pub fn clear(&mut self, session: &str) {
        self.sessions.remove(session);
    }

    /// The session's size in bytes, as the limits count it.
    pub fn bytes(&self, session: &str) -> usize {
        self.sessions.get(session).map_or(0, |s| s.bytes)
    }

    fn session(&mut self, session: &str) -> &mut Session {
        self.sessions.entry(session.to_string()).or_default()
    }

    fn list(&self, session: &str, key: &str, op: &str) -> Result<Vec<Value>, String> {
        match self.get(session, key) {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(Value::Array(items)) => Ok(items.clone()),
            Some(_) => Err(format!(
                "pm.state.{op}({}): the value is not a list",
                Value::String(key.into())
            )),
        }
    }
}

/// A whole number stays an integer in JSON, as JavaScript prints it.
fn number(value: f64) -> Value {
    const SAFE: f64 = 9_007_199_254_740_991.0;
    if value.fract() == 0.0 && value.abs() <= SAFE {
        #[allow(clippy::cast_possible_truncation)]
        return Value::from(value as i64);
    }
    serde_json::Number::from_f64(value).map_or(Value::Null, Value::Number)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn run(store: &mut StateStore, op: &str, key: Option<&str>, args: &[Value]) -> Option<Value> {
        store
            .apply(SHARED_SESSION, op, key, args)
            .expect("the operation runs")
            .value
    }

    #[test]
    fn given_each_method_when_applied_then_answers_match_the_postman_api() {
        let mut store = StateStore::new();
        assert_eq!(run(&mut store, "get", Some("cart"), &[]), None);
        assert_eq!(run(&mut store, "set", Some("cart"), &[json!([1])]), None);
        assert_eq!(
            run(&mut store, "push", Some("cart"), &[json!(2), json!(3)]),
            Some(json!(3))
        );
        assert_eq!(
            run(&mut store, "addToSet", Some("cart"), &[json!(2)]),
            Some(json!(false))
        );
        assert_eq!(
            run(&mut store, "addToSet", Some("cart"), &[json!(4)]),
            Some(json!(true))
        );
        assert_eq!(
            run(&mut store, "increment", Some("orders"), &[]),
            Some(json!(1))
        );
        assert_eq!(
            run(&mut store, "increment", Some("orders"), &[json!(2.5)]),
            Some(json!(3.5))
        );
        assert_eq!(
            run(&mut store, "keys", None, &[]),
            Some(json!(["cart", "orders"]))
        );
        assert_eq!(run(&mut store, "size", None, &[]), Some(json!(2)));
        assert_eq!(
            run(&mut store, "toObject", None, &[]),
            Some(json!({"cart": [1, 2, 3, 4], "orders": 3.5}))
        );
        assert_eq!(run(&mut store, "has", Some("cart"), &[]), Some(json!(true)));
        assert_eq!(
            run(&mut store, "delete", Some("cart"), &[]),
            Some(json!(true))
        );
        assert_eq!(
            run(&mut store, "delete", Some("cart"), &[]),
            Some(json!(false))
        );
        assert_eq!(run(&mut store, "reset", None, &[]), None);
        assert_eq!(run(&mut store, "size", None, &[]), Some(json!(0)));
    }

    #[test]
    fn given_a_write_when_applied_then_change_names_session_key_and_value() {
        let mut store = StateStore::new();
        let answer = store
            .apply("alice", "set", Some("cart"), &[json!({"sku": "A1"})])
            .expect("set runs");
        let change = answer.change.expect("set changes the store");
        assert_eq!(change.text(), r#"pm.state set "cart" (alice)"#);
        assert_eq!(change.detail().as_deref(), Some(r#"{"sku":"A1"}"#));
        assert_eq!(store.get(SHARED_SESSION, "cart"), None);
        assert_eq!(store.sessions(), vec!["alice".to_string()]);
    }

    #[test]
    fn given_value_past_the_limit_when_set_then_error_and_store_unchanged() {
        let mut store = StateStore::new();
        let big = Value::String("x".repeat(STATE_VALUE_MAX));
        let error = store
            .apply(SHARED_SESSION, "set", Some("big"), &[big])
            .expect_err("too large");
        assert!(
            error.starts_with(r#"pm.state cannot keep "big""#),
            "{error}"
        );
        assert_eq!(store.bytes(SHARED_SESSION), 0);
    }

    #[test]
    fn given_wrong_types_when_incremented_or_pushed_then_errors_name_the_key() {
        let mut store = StateStore::new();
        run(&mut store, "set", Some("name"), &[json!("cart")]);
        let increment = store.apply(SHARED_SESSION, "increment", Some("name"), &[]);
        assert_eq!(
            increment.expect_err("not a number"),
            r#"pm.state.increment("name"): the value is not a number"#
        );
        let push = store.apply(SHARED_SESSION, "push", Some("name"), &[json!(1)]);
        assert_eq!(
            push.expect_err("not a list"),
            r#"pm.state.push("name"): the value is not a list"#
        );
        let get = store.apply(SHARED_SESSION, "get", None, &[]);
        assert_eq!(get.expect_err("no key"), "pm.state.get needs a key");
    }
}
