//! The ties the matcher would answer `ambiguous`, found from the table alone: routes of different
//! requests with the same method, segment shape and query set (decision 8).

use serde_json::{Value, json};

use crate::route::{QueryParam, Route, RouteId, RouteTable, Segment};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub method: String,
    /// The first route's path and query, as shown.
    pub path: String,
    /// Every route on the shape, in table order; at least two requests among them.
    pub routes: Vec<RouteId>,
}

/// A segment as it matches: a wildcard is a wildcard whatever its name.
type Shape<'a> = (&'a str, Vec<Option<&'a str>>, &'a [QueryParam]);

fn shape(route: &Route) -> Shape<'_> {
    (
        &route.method,
        route
            .segments
            .iter()
            .map(|segment| match segment {
                Segment::Literal(text) => Some(text.as_str()),
                Segment::Wildcard(_) => None,
            })
            .collect(),
        &route.query,
    )
}

pub fn conflicts(table: &RouteTable) -> Vec<Conflict> {
    let mut groups: Vec<(Shape<'_>, Vec<&Route>)> = Vec::new();
    for route in &table.routes {
        let key = shape(route);
        match groups.iter_mut().find(|(shape, _)| *shape == key) {
            Some((_, routes)) => routes.push(route),
            None => groups.push((key, vec![route])),
        }
    }
    groups
        .into_iter()
        .filter(|(_, routes)| {
            routes
                .iter()
                .any(|route| route.request_file != routes[0].request_file)
        })
        .map(|(_, routes)| Conflict {
            method: routes[0].method.clone(),
            path: routes[0].shown(),
            routes: routes.iter().map(|route| route.id).collect(),
        })
        .collect()
}

/// The table, its conflicts and what it skipped as one JSON document: what `preman mock routes
/// --json` prints beside the root, and what the listener answers `GET /__preman/routes` with.
pub fn routes_document(
    table: &RouteTable,
    conflicts: &[Conflict],
) -> serde_json::Map<String, Value> {
    let routes = table
        .routes
        .iter()
        .map(|route| {
            json!({
                "method": route.method,
                "path": route.shown(),
                "request": route.request,
                "requestFile": route.request_file,
                "examples": route.examples.iter().map(|id| {
                    let example = table.example(*id);
                    json!({ "name": example.name, "status": example.status, "file": example.file })
                }).collect::<Vec<_>>(),
            })
        })
        .collect::<Vec<_>>();
    let conflicts = conflicts
        .iter()
        .map(|conflict| {
            json!({
                "method": conflict.method,
                "path": conflict.path,
                "candidates": conflict.routes.iter().map(|id| {
                    let route = table.route(*id);
                    json!({
                        "request": route.request,
                        "example": table.example(route.examples[0]).name,
                    })
                }).collect::<Vec<_>>(),
            })
        })
        .collect::<Vec<_>>();
    let warnings = table
        .warnings
        .iter()
        .map(|warning| json!({ "file": warning.file, "message": warning.message }))
        .collect::<Vec<_>>();
    let mut document = serde_json::Map::new();
    document.insert("routes".into(), Value::Array(routes));
    document.insert("conflicts".into(), Value::Array(conflicts));
    document.insert("warnings".into(), Value::Array(warnings));
    document
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{saved, table};

    #[test]
    fn given_two_requests_same_shape_when_conflicts_then_reported() {
        let t = table(&[
            ("Side Login", &[saved("Side", "GET", "/profile", 200)]),
            (
                "Callback Login",
                &[saved("Callback", "GET", "/profile/", 200)],
            ),
            ("Profile", &[saved("Main", "GET", "/profile?tab=main", 200)]),
            ("User", &[saved("Any", "GET", "/users/{{id}}", 200)]),
            ("Other User", &[saved("Other", "GET", "/users/:uid", 200)]),
        ]);
        assert_eq!(
            conflicts(&t),
            [
                Conflict {
                    method: "GET".into(),
                    path: "/profile".into(),
                    routes: vec![RouteId(0), RouteId(1)],
                },
                Conflict {
                    method: "GET".into(),
                    path: "/users/{{id}}".into(),
                    routes: vec![RouteId(3), RouteId(4)],
                },
            ]
        );
    }

    #[test]
    fn given_examples_of_one_request_on_one_shape_when_conflicts_then_none() {
        let t = table(&[(
            "Login",
            &[
                saved("Signed in", "POST", "/login", 200),
                saved("Wrong password", "POST", "/login", 401),
            ],
        )]);
        assert!(conflicts(&t).is_empty());
    }
}
