//! A workspace's saved examples as mock routes (record 122).
//!
//! - [`route`]: the route table, built from each request's `http-example` files with its
//!   variables resolved; an example that cannot route is a warning in the table, never a crash.
//! - [`matcher`]: which example answers a call, decided exactly (decisions 7 and 8): no fuzzy
//!   fallback, and a tie between requests is ambiguous, never a silent pick. The call's body and
//!   headers narrow the examples only when it asks ([`MATCH_BODY_HEADER`],
//!   [`MATCH_HEADERS_HEADER`]).
//! - [`conflict`]: the ties [`matcher`] would hit, found before any call arrives.
//! - [`answer`]: an example's response as status, headers and bytes, and preman's own answers.
//! - [`template`]: Postman's `{{...}}` tokens in an example's body and header values, filled from
//!   the call it answers (decision 24).
//! - [`capture`]: a received call as the front ends keep and print it. The only module built
//!   without feature `engine`, which brings the rest above.
//! - [`server`] (feature `server`): the listener, and [`journal`], the calls it keeps for tests
//!   to read under [`RESERVED_PREFIX`]. Without it the crate opens no socket, so a front end
//!   that only reads routes and captures builds without hyper or tokio.
//!
//! Nothing here knows a front end: printing, signals and history are the caller's.

#[cfg(feature = "engine")]
pub mod answer;
pub mod capture;
#[cfg(feature = "engine")]
pub mod conflict;
#[cfg(feature = "server")]
pub mod journal;
#[cfg(feature = "engine")]
pub mod matcher;
#[cfg(feature = "engine")]
pub mod route;
#[cfg(feature = "server")]
pub mod server;
#[cfg(feature = "engine")]
pub mod template;
#[cfg(all(test, feature = "engine"))]
mod testing;

#[cfg(feature = "engine")]
pub use answer::{
    Answer, UnmatchedAnswer, ambiguous_answer, answer_call, example_answer, no_match_answer,
};
pub use capture::{
    AmbiguousCandidate, AnswerKind, BodyEncoding, CapturedCall, CapturedHeader, CapturedResponse,
    MockLogRecord, ScriptAnswer, ScriptEnd, ScriptNote, encode_body,
};
#[cfg(feature = "engine")]
pub use conflict::{Conflict, conflicts, routes_document};
#[cfg(feature = "server")]
pub use journal::{JOURNAL_CALLS, JOURNAL_WAIT_MAX_MS, JournalQuery};
#[cfg(feature = "engine")]
pub use matcher::{CallHead, Candidate, Match, match_call};
#[cfg(feature = "engine")]
pub use route::{
    ExampleId, QueryParam, Route, RouteExample, RouteId, RouteTable, Segment, Transport, Warning,
    build_routes, routes_from,
};
#[cfg(feature = "server")]
pub use server::{
    Answerer, Answering, BoundListener, CAPTURE_BODY_LIMIT, CaptureSink, DEFAULT_HOST,
    MOCK_DRAIN_MS, MockCall, MockConfig, MockHandle, MockServer, REQUEST_BODY_MAX, Stopped,
};
#[cfg(feature = "engine")]
pub use template::{DynamicValues, Filler};

/// Postman's header naming the example to answer with.
pub const RESPONSE_NAME_HEADER: &str = "x-mock-response-name";
/// Postman's header naming the status code to answer with.
pub const RESPONSE_CODE_HEADER: &str = "x-mock-response-code";
/// On every answer: `example`, `no-match`, `ambiguous` or `unmatched-answer` (decision 9), and
/// the listener's own `refused`, `preflight` and, on its journal's answers, `journal`.
pub const PREMAN_MOCK_HEADER: &str = "x-preman-mock";
/// On an example's answer: the example's root-relative file, percent-encoded.
pub const PREMAN_ROUTE_HEADER: &str = "x-preman-mock-route";
/// Delays one answer by this many milliseconds, in place of the configured delay, at most
/// [`MOCK_DELAY_MAX_MS`]; a value that is not a whole number is ignored.
pub const DELAY_HEADER: &str = "x-preman-mock-delay";
/// The scenario that answered a code mock's call (record 126).
pub const SCENARIO_HEADER: &str = "x-preman-mock-scenario";
/// What `x-mock-scenario` asked for when the code mock has no such scenario.
pub const UNKNOWN_SCENARIO_HEADER: &str = "x-preman-mock-unknown-scenario";
/// The longest [`DELAY_HEADER`] is obeyed.
pub const MOCK_DELAY_MAX_MS: u64 = 60_000;
/// Postman's header asking, with `true`, that the example's saved request body equal the call's
/// (as JSON values when both parse) and their content types agree.
pub const MATCH_BODY_HEADER: &str = "x-mock-match-request-body";
/// Postman's header naming, comma-separated, headers whose values the example's saved request
/// must share with the call.
pub const MATCH_HEADERS_HEADER: &str = "x-mock-match-request-headers";
/// The listener's own paths (decision 22); no example may route under it.
pub const RESERVED_PREFIX: &str = "/__preman/";
