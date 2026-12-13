//! Tables built in memory for the unit tests: requests and examples as the workspace reader would
//! hand them over, without files.

use preman_workspace::collections::RequestEntry;
use preman_workspace::examples::ExampleEntry;
use preman_workspace::request_file::HTTP_KIND;
use serde_json::{Value, json};

use crate::matcher::{CallHead, Match, match_call};
use crate::route::{RouteTable, routes_from};

pub fn request(name: &str, method: &str) -> RequestEntry {
    RequestEntry {
        file_path: format!("/ws/postman/collections/admin/{name}.request.yaml"),
        file: format!("postman/collections/admin/{name}.request.yaml"),
        name: name.into(),
        kind: HTTP_KIND.into(),
        order: None,
        collection: "admin".into(),
        folders: Vec::new(),
        path: format!("admin/{name}"),
        ancestors: Vec::new(),
        label: Some(method.into()),
    }
}

pub struct Saved<'a> {
    pub name: &'a str,
    pub method: &'a str,
    pub url: &'a str,
    pub status: u16,
    pub order: Option<f64>,
}

pub fn saved<'a>(name: &'a str, method: &'a str, url: &'a str, status: u16) -> Saved<'a> {
    Saved {
        name,
        method,
        url,
        status,
        order: None,
    }
}

pub fn example(request: &RequestEntry, saved: &Saved<'_>, response: Value) -> ExampleEntry {
    let stem = request.name.clone();
    let mut response = response;
    response["statusCode"] = json!(saved.status);
    ExampleEntry {
        file: format!(
            "postman/collections/admin/.resources/{stem}.resources/examples/{}.example.yaml",
            saved.name
        ),
        request_file: request.file.clone(),
        name: saved.name.into(),
        order: saved.order,
        example: json!({
            "$kind": "http-example",
            "name": saved.name,
            "request": { "method": saved.method, "url": saved.url },
            "response": response,
        }),
    }
}

/// One request per entry, each with its examples, no variable resolved.
pub fn table(requests: &[(&str, &[Saved<'_>])]) -> RouteTable {
    let read: Vec<_> = requests
        .iter()
        .map(|(name, examples)| {
            let method = examples.first().map_or("GET", |e| e.method);
            let entry = request(name, method);
            let examples = examples
                .iter()
                .map(|saved| example(&entry, saved, json!({})))
                .collect();
            (entry, examples)
        })
        .collect();
    routes_from(&read, &|_, _| None)
}

pub fn call(table: &RouteTable, method: &str, target: &str, headers: &[(&str, &str)]) -> Match {
    call_with_body(table, method, target, headers, "")
}

pub fn call_with_body(
    table: &RouteTable,
    method: &str,
    target: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Match {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let headers: Vec<(String, String)> = headers
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
    match_call(
        table,
        &CallHead {
            method,
            path,
            query,
            headers: &headers,
            body: body.as_bytes(),
        },
    )
}

/// The name of the example a call is answered with, or the match when it is not one.
pub fn answered(table: &RouteTable, matched: &Match) -> Result<String, Match> {
    match matched {
        Match::Example { example, .. } => Ok(table.example(*example).name.clone()),
        other => Err(other.clone()),
    }
}
