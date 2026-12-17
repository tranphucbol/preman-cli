//! Which example answers a call (decisions 7 and 8). Exact: a call that matches nothing is a
//! no-match with the routes it nearly hit, and two requests tied on one call are ambiguous.

use std::cell::OnceCell;

use serde_json::Value;

use crate::route::{
    ExampleId, QueryParam, Route, RouteExample, RouteId, RouteTable, Segment, json_of, key_values,
    parse_query, percent_decode, split_path,
};
use crate::{MATCH_BODY_HEADER, MATCH_HEADERS_HEADER, RESPONSE_CODE_HEADER, RESPONSE_NAME_HEADER};

/// The most near routes a no-match lists.
const NEAR_ROUTES: usize = 3;
const CONTENT_TYPE: &str = "content-type";
/// The value of [`MATCH_BODY_HEADER`] that turns body matching on.
const MATCH_ON: &str = "true";
const HEADER_LIST_SEPARATOR: char = ',';
const MEDIA_TYPE_END: char = ';';
/// A saved request `body.type`'s content type, as `preman-http` sends it, for an example whose
/// headers name none.
const REQUEST_BODY_TYPES: [(&str, &str); 7] = [
    ("json", "application/json"),
    ("graphql", "application/json"),
    ("text", "text/plain"),
    ("xml", "application/xml"),
    ("html", "text/html"),
    ("javascript", "application/javascript"),
    ("urlencoded", "application/x-www-form-urlencoded"),
];

/// What the mock reads of a call. The body is only looked at when the call asks for body
/// matching ([`MATCH_BODY_HEADER`]) or an answer's template reads it.
#[derive(Clone, Copy, Debug)]
pub struct CallHead<'a> {
    pub method: &'a str,
    /// Raw, before decoding; no query.
    pub path: &'a str,
    /// Raw, without the `?`.
    pub query: &'a str,
    pub headers: &'a [(String, String)],
    /// The whole body as received.
    pub body: &'a [u8],
}

/// One request's example among tied ones.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub route: RouteId,
    pub example: ExampleId,
    /// The request's label.
    pub request: String,
    pub example_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Match {
    Example {
        route: RouteId,
        example: ExampleId,
    },
    /// One candidate per request, in table order.
    Ambiguous {
        candidates: Vec<Candidate>,
    },
    /// At most [`NEAR_ROUTES`], nearest first.
    NoMatch {
        near: Vec<RouteId>,
    },
}

/// How near a route that did not match is, nearest first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Nearness {
    /// Same method and path; the query or a response header left nothing.
    SameRoute,
    /// Same path, another method.
    OtherMethod,
    /// The path differs only by case.
    OtherCase,
    /// The path has one segment more or fewer.
    OneSegment,
}

pub fn match_call(table: &RouteTable, call: &CallHead<'_>) -> Match {
    let path: Vec<String> = split_path(call.path)
        .into_iter()
        .map(|segment| percent_decode(segment, false))
        .collect();
    let query = parse_query(call.query);
    let name = header(call.headers, RESPONSE_NAME_HEADER);
    let code = header(call.headers, RESPONSE_CODE_HEADER);
    let asked = RequestMatch::asked_by(call);

    let mut hits: Vec<(&Route, Vec<ExampleId>)> = table
        .routes
        .iter()
        .filter(|route| {
            route.method.eq_ignore_ascii_case(call.method)
                && segments_match(&route.segments, &path, false)
                && carries(&query, &route.query)
        })
        .map(|route| {
            let examples: Vec<ExampleId> = route
                .examples
                .iter()
                .copied()
                .filter(|id| {
                    let example = table.example(*id);
                    name.is_none_or(|name| example.name == name)
                        && code.is_none_or(|code| example.status.to_string() == code)
                        && asked.keeps(example, call)
                })
                .collect();
            (route, examples)
        })
        .filter(|(_, examples)| !examples.is_empty())
        .collect();

    let Some(best) = hits.iter().map(|(route, _)| specificity(route)).max() else {
        return Match::NoMatch {
            near: near_routes(table, call.method, &path),
        };
    };
    hits.retain(|(route, _)| specificity(route) == best);

    let mut candidates: Vec<Candidate> = Vec::new();
    for (route, examples) in &hits {
        let first = examples[0];
        match candidates
            .iter_mut()
            .find(|c| table.route(c.route).request_file == route.request_file)
        {
            Some(candidate) if candidate.example <= first => {}
            Some(candidate) => {
                candidate.route = route.id;
                candidate.example = first;
                candidate
                    .example_name
                    .clone_from(&table.example(first).name);
            }
            None => candidates.push(Candidate {
                route: route.id,
                example: first,
                request: route.request.clone(),
                example_name: table.example(first).name.clone(),
            }),
        }
    }
    if candidates.len() > 1 {
        return Match::Ambiguous { candidates };
    }
    let only = candidates.remove(0);
    Match::Example {
        route: only.route,
        example: only.example,
    }
}

/// What a call asked to be matched on besides its route (Postman's opt-in headers): the example's
/// saved request body, and the values of the named headers.
struct RequestMatch<'c> {
    body: bool,
    headers: Vec<&'c str>,
    /// The call's body as JSON, parsed once for every example compared.
    sent: OnceCell<Option<Value>>,
}

impl<'c> RequestMatch<'c> {
    fn asked_by(call: &CallHead<'c>) -> Self {
        RequestMatch {
            body: header(call.headers, MATCH_BODY_HEADER)
                .is_some_and(|value| value.eq_ignore_ascii_case(MATCH_ON)),
            headers: header(call.headers, MATCH_HEADERS_HEADER)
                .map(|names| {
                    names
                        .split(HEADER_LIST_SEPARATOR)
                        .map(str::trim)
                        .filter(|name| !name.is_empty())
                        .collect()
                })
                .unwrap_or_default(),
            sent: OnceCell::new(),
        }
    }

    fn keeps(&self, example: &RouteExample, call: &CallHead<'_>) -> bool {
        if self.headers.is_empty() && !self.body {
            return true;
        }
        let saved_headers = key_values(&example.request["headers"]);
        let saved = |name: &str| {
            saved_headers
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.trim())
        };
        let headers_agree = self
            .headers
            .iter()
            .all(|name| header(call.headers, name).is_some_and(|sent| saved(name) == Some(sent)));
        headers_agree && (!self.body || self.body_agrees(example, call, saved(CONTENT_TYPE)))
    }

    /// Postman's rule: the content types agree, then the bodies do, as JSON values when both
    /// parse, else as text.
    fn body_agrees(
        &self,
        example: &RouteExample,
        call: &CallHead<'_>,
        saved_type: Option<&str>,
    ) -> bool {
        let body = &example.request["body"];
        let saved_type = saved_type.or_else(|| {
            REQUEST_BODY_TYPES
                .iter()
                .find(|(kind, _)| body["type"].as_str() == Some(kind))
                .map(|(_, content_type)| *content_type)
        });
        if saved_type.map(media_type) != header(call.headers, CONTENT_TYPE).map(media_type) {
            return false;
        }
        let sent = self.sent.get_or_init(|| json_of(call.body)).as_ref();
        match &body["content"] {
            Value::Null => call.body.is_empty(),
            Value::String(text) => match (json_of(text.as_bytes()), sent) {
                (Some(saved), Some(sent)) => saved == *sent,
                _ => text.as_bytes() == call.body,
            },
            other => sent == Some(other),
        }
    }
}

/// A content type's essence: `Application/JSON; charset=utf-8` is `application/json`.
fn media_type(content_type: &str) -> String {
    content_type
        .split(MEDIA_TYPE_END)
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

/// Literal segments beat wildcards left to right, then more required query parameters.
fn specificity(route: &Route) -> (Vec<bool>, usize) {
    (
        route.segments.iter().map(Segment::is_literal).collect(),
        route.query.len(),
    )
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim())
}

fn segments_match(route: &[Segment], path: &[String], fold_case: bool) -> bool {
    route.len() == path.len()
        && route
            .iter()
            .zip(path)
            .all(|(segment, given)| match segment {
                Segment::Wildcard(_) => true,
                Segment::Literal(text) if fold_case => text.to_lowercase() == given.to_lowercase(),
                Segment::Literal(text) => text == given,
            })
}

/// The call carries every parameter the route requires, with its value.
fn carries(query: &[(String, String)], required: &[QueryParam]) -> bool {
    required.iter().all(|param| {
        query.iter().any(|(key, value)| {
            *key == param.key && param.value.as_ref().is_none_or(|wanted| wanted == value)
        })
    })
}

fn near_routes(table: &RouteTable, method: &str, path: &[String]) -> Vec<RouteId> {
    let mut near: Vec<(Nearness, RouteId)> = table
        .routes
        .iter()
        .filter_map(|route| {
            let same_method = route.method.eq_ignore_ascii_case(method);
            let nearness = if segments_match(&route.segments, path, false) {
                if same_method {
                    Nearness::SameRoute
                } else {
                    Nearness::OtherMethod
                }
            } else if segments_match(&route.segments, path, true) {
                Nearness::OtherCase
            } else if one_segment_apart(&route.segments, path) {
                Nearness::OneSegment
            } else {
                return None;
            };
            Some((nearness, route.id))
        })
        .collect();
    near.sort_by_key(|(nearness, id)| (*nearness, *id));
    near.into_iter()
        .map(|(_, id)| id)
        .take(NEAR_ROUTES)
        .collect()
}

fn one_segment_apart(route: &[Segment], path: &[String]) -> bool {
    if route.len() + 1 == path.len() {
        segments_match(route, &path[..route.len()], false)
    } else if path.len() + 1 == route.len() {
        segments_match(&route[..path.len()], path, false)
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::route::routes_from;
    use crate::testing::{Saved, answered, call, call_with_body, example, request, saved, table};

    fn ordered<'a>(mut example: Saved<'a>, order: f64) -> Saved<'a> {
        example.order = Some(order);
        example
    }

    fn near_paths(table: &RouteTable, matched: &Match) -> Vec<String> {
        match matched {
            Match::NoMatch { near } => near
                .iter()
                .map(|id| {
                    let route = table.route(*id);
                    format!("{} {}", route.method, route.shown())
                })
                .collect(),
            other => panic!("expected a no-match, got {other:?}"),
        }
    }

    fn candidates(matched: &Match) -> Vec<(String, String)> {
        match matched {
            Match::Ambiguous { candidates } => candidates
                .iter()
                .map(|c| (c.request.clone(), c.example_name.clone()))
                .collect(),
            other => panic!("expected an ambiguous match, got {other:?}"),
        }
    }

    #[test]
    fn given_one_example_when_its_path_is_called_then_that_example() {
        let t = table(&[(
            "Profile",
            &[saved("Main", "GET", "{{http_url}}/profile", 200)],
        )]);
        assert_eq!(
            answered(&t, &call(&t, "GET", "/profile", &[])),
            Ok("Main".into())
        );
        assert_eq!(
            answered(&t, &call(&t, "get", "/profile", &[])),
            Ok("Main".into())
        );
    }

    #[test]
    fn given_literal_and_wildcard_route_when_literal_path_then_literal_wins() {
        let t = table(&[
            ("User", &[saved("Any", "GET", "/users/{{id}}", 200)]),
            ("Me", &[saved("Me", "GET", "/users/me", 200)]),
        ]);
        assert_eq!(
            answered(&t, &call(&t, "GET", "/users/me", &[])),
            Ok("Me".into())
        );
    }

    #[test]
    fn given_wildcard_route_when_any_segment_then_matches() {
        let t = table(&[
            ("User", &[saved("Any", "GET", "/users/{{id}}", 200)]),
            ("Me", &[saved("Me", "GET", "/users/me", 200)]),
        ]);
        assert_eq!(
            answered(&t, &call(&t, "GET", "/users/42", &[])),
            Ok("Any".into())
        );
        assert_eq!(
            answered(&t, &call(&t, "GET", "/users/a%20b", &[])),
            Ok("Any".into())
        );
    }

    #[test]
    fn given_trailing_slash_when_matching_then_same_route() {
        let t = table(&[("Profile", &[saved("Main", "GET", "/profile", 200)])]);
        assert_eq!(
            answered(&t, &call(&t, "GET", "/profile/", &[])),
            Ok("Main".into())
        );
    }

    #[test]
    fn given_different_case_when_matching_then_no_match() {
        let t = table(&[("Profile", &[saved("Main", "GET", "/profile", 200)])]);
        assert!(matches!(
            call(&t, "GET", "/PROFILE", &[]),
            Match::NoMatch { .. }
        ));
    }

    #[test]
    fn given_wrong_case_when_no_match_then_near_route_listed() {
        let t = table(&[("Profile", &[saved("Main", "GET", "/profile", 200)])]);
        let matched = call(&t, "GET", "/PROFILE", &[]);
        assert_eq!(near_paths(&t, &matched), ["GET /profile"]);
    }

    #[test]
    fn given_wrong_method_when_no_match_then_near_route_listed() {
        let t = table(&[("Login", &[saved("Signed in", "POST", "/login", 200)])]);
        let matched = call(&t, "DELETE", "/login", &[]);
        assert_eq!(near_paths(&t, &matched), ["POST /login"]);
    }

    #[test]
    fn given_extra_segment_when_no_match_then_shorter_route_listed() {
        let t = table(&[("Users", &[saved("All", "GET", "/users", 200)])]);
        let matched = call(&t, "GET", "/users/42", &[]);
        assert_eq!(near_paths(&t, &matched), ["GET /users"]);
    }

    #[test]
    fn given_route_requiring_query_when_query_missing_then_no_match() {
        let t = table(&[("Profile", &[saved("Main", "GET", "/profile?tab=main", 200)])]);
        assert_eq!(
            answered(&t, &call(&t, "GET", "/profile?tab=main&page=2", &[])),
            Ok("Main".into())
        );
        let matched = call(&t, "GET", "/profile?page=2", &[]);
        assert_eq!(near_paths(&t, &matched), ["GET /profile?tab=main"]);
    }

    #[test]
    fn given_query_value_differs_when_matching_then_no_match() {
        let t = table(&[("Users", &[saved("Admins", "GET", "/users?role=admin", 200)])]);
        assert!(matches!(
            call(&t, "GET", "/users?role=guest", &[]),
            Match::NoMatch { .. }
        ));
    }

    #[test]
    fn given_two_routes_when_one_requires_more_query_then_it_wins() {
        let t = table(&[
            ("Profile", &[saved("Plain", "GET", "/profile", 200)]),
            (
                "Main Profile",
                &[saved("Main", "GET", "/profile?tab=main", 200)],
            ),
        ]);
        assert_eq!(
            answered(&t, &call(&t, "GET", "/profile?tab=main", &[])),
            Ok("Main".into())
        );
        assert_eq!(
            answered(&t, &call(&t, "GET", "/profile", &[])),
            Ok("Plain".into())
        );
    }

    #[test]
    fn given_two_examples_of_one_request_when_no_header_then_first_by_order() {
        let t = table(&[(
            "Login",
            &[
                ordered(saved("Wrong password", "POST", "/login", 401), 2000.0),
                ordered(saved("Signed in", "POST", "/login", 200), 1000.0),
            ],
        )]);
        assert_eq!(
            answered(&t, &call(&t, "POST", "/login", &[])),
            Ok("Signed in".into())
        );
    }

    #[test]
    fn given_response_name_header_when_matching_then_named_example() {
        let t = table(&[(
            "Login",
            &[
                saved("Signed in", "POST", "/login", 200),
                saved("Locked", "POST", "/login", 423),
            ],
        )]);
        let named = call(&t, "POST", "/login", &[("X-Mock-Response-Name", "Locked")]);
        assert_eq!(answered(&t, &named), Ok("Locked".into()));
        let unknown = call(&t, "POST", "/login", &[(RESPONSE_NAME_HEADER, "Nobody")]);
        assert_eq!(near_paths(&t, &unknown), ["POST /login"]);
    }

    #[test]
    fn given_response_code_header_when_matching_then_first_with_code() {
        let t = table(&[(
            "Login",
            &[
                saved("Signed in", "POST", "/login", 200),
                saved("Wrong password", "POST", "/login", 401),
                saved("Wrong token", "POST", "/login", 401),
            ],
        )]);
        let coded = call(&t, "POST", "/login", &[(RESPONSE_CODE_HEADER, "401")]);
        assert_eq!(answered(&t, &coded), Ok("Wrong password".into()));
    }

    #[test]
    fn given_response_id_header_when_matching_then_ignored() {
        let t = table(&[("Login", &[saved("Signed in", "POST", "/login", 200)])]);
        let matched = call(&t, "POST", "/login", &[("x-mock-response-id", "7")]);
        assert_eq!(answered(&t, &matched), Ok("Signed in".into()));
    }

    #[test]
    fn given_examples_of_two_requests_on_one_route_when_matching_then_ambiguous_lists_both() {
        let t = table(&[
            ("Side Login", &[saved("Side", "GET", "/profile", 200)]),
            (
                "Callback Login",
                &[saved("Callback", "GET", "/profile", 200)],
            ),
        ]);
        assert_eq!(
            candidates(&call(&t, "GET", "/profile", &[])),
            [
                ("admin/Side Login (http-request)".into(), "Side".into()),
                (
                    "admin/Callback Login (http-request)".into(),
                    "Callback".into()
                ),
            ]
        );
    }

    #[test]
    fn given_name_header_naming_examples_of_two_requests_when_matching_then_ambiguous() {
        let t = table(&[
            (
                "Side Login",
                &[
                    saved("Side", "GET", "/profile", 200),
                    saved("Shared", "GET", "/profile", 200),
                ],
            ),
            ("Callback Login", &[saved("Shared", "GET", "/profile", 201)]),
        ]);
        let named = call(&t, "GET", "/profile", &[(RESPONSE_NAME_HEADER, "Shared")]);
        assert_eq!(
            candidates(&named),
            [
                ("admin/Side Login (http-request)".into(), "Shared".into()),
                (
                    "admin/Callback Login (http-request)".into(),
                    "Shared".into()
                ),
            ]
        );
    }

    /// `POST /orders` saved twice: `Created` for `{"sku":"A1"}` from tenant `acme`, then
    /// `Out of stock` for `{"sku":"B2"}` from tenant `other`.
    fn orders() -> RouteTable {
        let create = request("Create order", "POST");
        let saved_with = |name: &str, status: u16, sku: &str, tenant: &str| {
            let mut entry = example(&create, &saved(name, "POST", "/orders", status), json!({}));
            entry.example["request"]["headers"] = json!({ "X-Tenant": tenant });
            entry.example["request"]["body"] = json!({ "type": "json", "content": format!("{{\n  \"sku\": \"{sku}\" // saved\n}}") });
            entry
        };
        let examples = vec![
            saved_with("Created", 201, "A1", "acme"),
            saved_with("Out of stock", 409, "B2", "other"),
        ];
        routes_from(&[(create, examples)], &|_, _| None)
    }

    #[test]
    fn given_match_body_header_when_bodies_differ_then_matching_example() {
        let t = orders();
        let json = ("Content-Type", "application/json; charset=utf-8");
        let asked = (MATCH_BODY_HEADER, "true");
        let matched = call_with_body(&t, "POST", "/orders", &[json, asked], r#"{ "sku": "B2" }"#);
        assert_eq!(answered(&t, &matched), Ok("Out of stock".into()));
        let unknown = call_with_body(&t, "POST", "/orders", &[json, asked], r#"{"sku":"ZZ"}"#);
        assert_eq!(near_paths(&t, &unknown), ["POST /orders"]);
        let as_text = ("Content-Type", "text/plain");
        let other_type =
            call_with_body(&t, "POST", "/orders", &[as_text, asked], r#"{"sku":"B2"}"#);
        assert!(matches!(other_type, Match::NoMatch { .. }));
    }

    #[test]
    fn given_no_match_body_header_when_bodies_differ_then_default_example() {
        let t = orders();
        let json = ("Content-Type", "application/json");
        let matched = call_with_body(&t, "POST", "/orders", &[json], r#"{"sku":"B2"}"#);
        assert_eq!(answered(&t, &matched), Ok("Created".into()));
    }

    #[test]
    fn given_match_headers_header_when_values_differ_then_example_with_same_values() {
        let t = orders();
        let asked = (MATCH_HEADERS_HEADER, "x-tenant, ");
        let other = call(&t, "POST", "/orders", &[("X-Tenant", "other"), asked]);
        assert_eq!(answered(&t, &other), Ok("Out of stock".into()));
        let nobody = call(&t, "POST", "/orders", &[("X-Tenant", "nobody"), asked]);
        assert!(matches!(nobody, Match::NoMatch { .. }));
        let missing = call(&t, "POST", "/orders", &[asked]);
        assert!(matches!(missing, Match::NoMatch { .. }));
    }
}
