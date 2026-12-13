//! A workspace's saved examples as mock routes (record 122).
//!
//! - [`route`]: the route table, built from each request's `http-example` files with its
//!   variables resolved; an example that cannot route is a warning in the table, never a crash.
//! - [`matcher`]: which example answers a call, decided exactly (decisions 7 and 8): no fuzzy
//!   fallback, and a tie between requests is ambiguous, never a silent pick.
//! - [`conflict`]: the ties [`matcher`] would hit, found before any call arrives.
//! - [`answer`]: an example's response as status, headers and bytes, and preman's own answers.
//!
//! Nothing here opens a socket or knows a front end; the listener comes in a later phase.

pub mod answer;
pub mod conflict;
pub mod matcher;
pub mod route;
#[cfg(test)]
mod testing;

pub use answer::{Answer, ambiguous_answer, example_answer, no_match_answer};
pub use conflict::{Conflict, conflicts};
pub use matcher::{CallHead, Candidate, Match, match_call};
pub use route::{
    ExampleId, QueryParam, Route, RouteExample, RouteId, RouteTable, Segment, Transport, Warning,
    build_routes, routes_from,
};

/// Postman's header naming the example to answer with.
pub const RESPONSE_NAME_HEADER: &str = "x-mock-response-name";
/// Postman's header naming the status code to answer with.
pub const RESPONSE_CODE_HEADER: &str = "x-mock-response-code";
/// On every answer: `example`, `no-match`, `ambiguous` or `unmatched-answer` (decision 9).
pub const PREMAN_MOCK_HEADER: &str = "x-preman-mock";
/// On an example's answer: the example's root-relative file, percent-encoded.
pub const PREMAN_ROUTE_HEADER: &str = "x-preman-mock-route";
/// The listener's own paths (decision 22); no example may route under it.
pub const RESERVED_PREFIX: &str = "/__preman/";
