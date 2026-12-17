//! Which scenario and which session answer a call, and the scenario's conditions, which preman
//! runs before the handler as Postman does (decisions 12, 13 and 15).

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::SHARED_SESSION;

/// The header that picks a scenario.
pub const SCENARIO_HEADER: &str = "x-mock-scenario";
/// The header that picks a `pm.state` session, when the mock has `enableSession: true`.
pub const SESSION_HEADER: &str = "x-mock-session";
/// Session names Postman keeps for itself.
const RESERVED_SESSIONS: [&str; 2] = [SHARED_SESSION, "seed"];
const SIMULATION_PREFIX: &str = "sim-";
const SESSION_MAX: usize = 128;
const RATE_WINDOW: Duration = Duration::from_secs(60);
const CHAOS_STATUS: u16 = 500;
const RATE_LIMITED_STATUS: u16 = 429;
const PERCENT: f64 = 100.0;

/// The value of a call's header, by name in any case.
pub fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

/// The call's session: its `x-mock-session` when sessions are on and the name is one Postman
/// accepts, else the shared one.
pub fn session_of(headers: &[(String, String)], enabled: bool) -> String {
    let asked = header(headers, SESSION_HEADER)
        .map(str::trim)
        .filter(|_| enabled)
        .filter(|name| valid_session(name));
    asked.unwrap_or(SHARED_SESSION).to_string()
}

fn valid_session(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= SESSION_MAX
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && !RESERVED_SESSIONS.contains(&name)
        && !name.starts_with(SIMULATION_PREFIX)
}

/// A scenario's `conditions`, as far as preman runs them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Conditions {
    pub latency: Option<Duration>,
    pub rate_limit: Option<u32>,
    /// The share of calls that fail, 0 to 1, and their status.
    pub chaos: Option<(f64, u16)>,
    pub error: Option<u16>,
}

impl Conditions {
    pub fn of(conditions: &Value) -> Conditions {
        let field = |name: &str, key: &str| conditions.get(name).and_then(|c| c.get(key));
        let status = |value: Option<&Value>| {
            value
                .and_then(Value::as_u64)
                .and_then(|s| u16::try_from(s).ok())
                .filter(|s| (100..1000).contains(s))
        };
        Conditions {
            latency: field("latency", "delay_ms")
                .and_then(Value::as_u64)
                .map(Duration::from_millis),
            rate_limit: field("rate_limit", "requests_per_minute")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok()),
            chaos: field("chaos", "failure_rate")
                .and_then(Value::as_f64)
                .map(|rate| {
                    (
                        (rate / PERCENT).clamp(0.0, 1.0),
                        status(field("chaos", "status_code")).unwrap_or(CHAOS_STATUS),
                    )
                }),
            error: conditions
                .get("error")
                .map(|_| status(field("error", "status_code")).unwrap_or(CHAOS_STATUS)),
        }
    }
}

/// What a condition answers in place of the handler.
#[derive(Clone, Debug, PartialEq)]
pub struct Injected {
    pub condition: &'static str,
    pub status: u16,
    pub body: Value,
    pub retry_after: Option<u64>,
}

/// The calls one scenario answered in the last minute, for `rate_limit`.
#[derive(Debug, Default)]
pub struct RateWindow {
    calls: VecDeque<Instant>,
}

impl RateWindow {
    /// Counts the call, or says how many seconds until the window lets one through.
    fn admit(&mut self, limit: u32, now: Instant) -> Result<(), u64> {
        while self
            .calls
            .front()
            .is_some_and(|at| now.duration_since(*at) >= RATE_WINDOW)
        {
            self.calls.pop_front();
        }
        if self.calls.len() < limit as usize {
            self.calls.push_back(now);
            return Ok(());
        }
        let oldest = self.calls.front().copied().unwrap_or(now);
        let wait = (oldest + RATE_WINDOW).saturating_duration_since(now);
        Err(wait.as_millis().div_ceil(1000).max(1) as u64)
    }
}

/// A small seeded generator for `chaos`: the same seed fails the same calls.
#[derive(Debug)]
pub struct Dice(u64);

impl Dice {
    pub fn new(seed: u64) -> Dice {
        Dice(seed)
    }

    /// The next number in `[0, 1)`; splitmix64.
    pub fn roll(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Runs the scenario's conditions in Postman's order: the rate limit, a fixed error, then chaos.
pub fn inject(
    scenario: &str,
    conditions: &Conditions,
    window: &mut RateWindow,
    dice: &mut Dice,
    now: Instant,
) -> Option<Injected> {
    if let Some(limit) = conditions.rate_limit
        && let Err(retry_after) = window.admit(limit, now)
    {
        return Some(Injected {
            condition: "rate_limit",
            status: RATE_LIMITED_STATUS,
            body: error_body(
                scenario,
                RATE_LIMITED_STATUS,
                Some(json!(format!(
                    "scenario \"{scenario}\" allows {limit} requests per minute"
                ))),
                false,
            ),
            retry_after: Some(retry_after),
        });
    }
    if let Some(status) = conditions.error {
        return Some(Injected {
            condition: "error",
            status,
            body: error_body(scenario, status, None, false),
            retry_after: None,
        });
    }
    if let Some((rate, status)) = conditions.chaos
        && dice.roll() < rate
    {
        return Some(Injected {
            condition: "chaos",
            status,
            body: error_body(scenario, status, None, true),
            retry_after: None,
        });
    }
    None
}

fn error_body(scenario: &str, status: u16, hint: Option<Value>, chaos: bool) -> Value {
    let mut error = json!({ "message": reason(status), "statusCode": status });
    if chaos {
        error["chaos"] = Value::Bool(true);
    }
    if let Some(hint) = hint {
        error["hint"] = hint;
    }
    json!({ "error": error, "scenario": scenario })
}

/// The reason phrase Node's `http.STATUS_CODES` gives a status, which Postman's injected error
/// bodies carry as their message.
pub fn reason(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        101 => "Switching Protocols",
        102 => "Processing",
        103 => "Early Hints",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        203 => "Non-Authoritative Information",
        204 => "No Content",
        205 => "Reset Content",
        206 => "Partial Content",
        207 => "Multi-Status",
        208 => "Already Reported",
        226 => "IM Used",
        300 => "Multiple Choices",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        305 => "Use Proxy",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        407 => "Proxy Authentication Required",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        412 => "Precondition Failed",
        413 => "Payload Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        416 => "Range Not Satisfiable",
        417 => "Expectation Failed",
        418 => "I'm a Teapot",
        421 => "Misdirected Request",
        422 => "Unprocessable Entity",
        423 => "Locked",
        424 => "Failed Dependency",
        425 => "Too Early",
        426 => "Upgrade Required",
        428 => "Precondition Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        451 => "Unavailable For Legal Reasons",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        506 => "Variant Also Negotiates",
        507 => "Insufficient Storage",
        508 => "Loop Detected",
        509 => "Bandwidth Limit Exceeded",
        510 => "Not Extended",
        511 => "Network Authentication Required",
        _ => "Error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    #[test]
    fn given_session_header_when_read_then_only_names_postman_accepts_count() {
        let of = |value: &str| session_of(&headers(&[("X-Mock-Session", value)]), true);
        assert_eq!(of("alice_1-b"), "alice_1-b");
        assert_eq!(of("shared"), SHARED_SESSION);
        assert_eq!(of("seed"), SHARED_SESSION);
        assert_eq!(of("sim-checkout"), SHARED_SESSION);
        assert_eq!(of("has space"), SHARED_SESSION);
        assert_eq!(of(&"a".repeat(129)), SHARED_SESSION);
        assert_eq!(
            session_of(&headers(&[("x-mock-session", "alice")]), false),
            SHARED_SESSION
        );
    }

    #[test]
    fn given_postman_conditions_when_read_then_each_is_kept() {
        let conditions = Conditions::of(&json!({
            "latency": {"delay_ms": 300},
            "rate_limit": {"requests_per_minute": 2},
            "chaos": {"failure_rate": 25},
            "error": {"status_code": 503}
        }));
        assert_eq!(conditions.latency, Some(Duration::from_millis(300)));
        assert_eq!(conditions.rate_limit, Some(2));
        assert_eq!(conditions.chaos, Some((0.25, 500)));
        assert_eq!(conditions.error, Some(503));
        assert_eq!(Conditions::of(&Value::Null), Conditions::default());
    }

    #[test]
    fn given_error_condition_when_injected_then_body_is_postmans() {
        let conditions = Conditions::of(&json!({"error": {"status_code": 503}}));
        let injected = inject(
            "flaky",
            &conditions,
            &mut RateWindow::default(),
            &mut Dice::new(1),
            Instant::now(),
        )
        .expect("the error condition answers");
        assert_eq!(injected.status, 503);
        assert_eq!(
            injected.body,
            json!({"error": {"message": "Service Unavailable", "statusCode": 503}, "scenario": "flaky"})
        );
    }

    #[test]
    fn given_rate_limit_when_past_it_then_429_with_retry_after_until_the_window_frees() {
        let conditions = Conditions::of(&json!({"rate_limit": {"requests_per_minute": 2}}));
        let mut window = RateWindow::default();
        let mut dice = Dice::new(1);
        let start = Instant::now();
        let mut at = |seconds: u64| {
            inject(
                "busy",
                &conditions,
                &mut window,
                &mut dice,
                start + Duration::from_secs(seconds),
            )
        };
        assert_eq!(at(0), None);
        assert_eq!(at(10), None);
        let limited = at(20).expect("the third call in a minute is limited");
        assert_eq!((limited.status, limited.retry_after), (429, Some(40)));
        assert_eq!(at(60), None);
    }

    #[test]
    fn given_one_seed_when_chaos_rolls_then_the_same_calls_fail() {
        let conditions =
            Conditions::of(&json!({"chaos": {"failure_rate": 50, "status_code": 502}}));
        let fails = |seed: u64| {
            let mut dice = Dice::new(seed);
            let mut window = RateWindow::default();
            (0..32)
                .map(|_| inject("c", &conditions, &mut window, &mut dice, Instant::now()).is_some())
                .collect::<Vec<_>>()
        };
        assert_eq!(fails(7), fails(7));
        let failed = fails(7).iter().filter(|f| **f).count();
        assert!((8..=24).contains(&failed), "{failed} of 32 failed");
    }
}
