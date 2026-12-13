//! A request's saved examples: Postman's v3 `http-example` files, one per example, at
//! `<dir>/.resources/<Request>.resources/examples/*.example.yaml` beside `<Request>.request.yaml`
//! (plan mock-server, decision 2). The request walk skips `.resources`, so no request list sees
//! them; only a reader that asks for a request's examples does.

use std::path::Path;

use preman_errors::{PremanError, SourceLocation};
use preman_yaml::Value;
use preman_yaml::check::safe_parse;
use preman_yaml::parse::{Mode, parse};

use super::collections::{RequestEntry, compare_order_then_name, read_dir};
use super::discover::{ROOT_PATH, or_empty};
use super::path;
use super::paths::{REQUEST_SUFFIX, RESOURCES_DIR, node_id_for};
use super::schemas::HTTP_EXAMPLE;
use super::text::{exists, read_utf8};

pub const EXAMPLE_SUFFIX: &str = ".example.yaml";
pub const EXAMPLES_DIR: &str = "examples";
pub const EXAMPLE_KIND: &str = "http-example";

#[derive(Clone, Debug, PartialEq)]
pub struct ExampleEntry {
    /// Posix path relative to the workspace root; unique.
    pub file: String,
    /// The [`RequestEntry::file`] the example belongs to.
    pub request_file: String,
    /// `name` from the YAML, falling back to the file name less its suffix.
    pub name: String,
    pub order: Option<f64>,
    /// The file as the schema outputs it, unknown keys kept.
    pub example: serde_json::Value,
}

/// Where a request's examples live: `<dir>/.resources/<stem>.resources/examples`.
pub fn examples_dir(request: &RequestEntry) -> String {
    let base = path::basename(&request.file_path);
    let stem = base.strip_suffix(REQUEST_SUFFIX).unwrap_or(&base);
    path::join(&[
        &path::dirname(&request.file_path),
        RESOURCES_DIR,
        &format!("{stem}{RESOURCES_DIR}"),
        EXAMPLES_DIR,
    ])
}

/// The request's examples, by `order` then file name; none when the folder is missing. A file
/// that is not YAML, or not an `http-example`, fails the whole read: a mock that silently lost
/// an answer would answer something else.
pub fn examples_of(root: &Path, request: &RequestEntry) -> Result<Vec<ExampleEntry>, PremanError> {
    let dir = examples_dir(request);
    if !exists(&dir) {
        return Ok(Vec::new());
    }
    let root = root.to_string_lossy();
    let mut out = Vec::new();
    for (name, kind) in read_dir(&dir)? {
        if !kind.is_file() || name.starts_with('.') || !name.ends_with(EXAMPLE_SUFFIX) {
            continue;
        }
        let full = path::join(&[&dir, &name]);
        out.push(read_example(&root, &full, &name, request)?);
    }
    crate::js::sort(&mut out, |a, b| {
        compare_order_then_name((a.order, &a.file), (b.order, &b.file))
    });
    Ok(out)
}

fn read_example(
    root: &str,
    full: &str,
    base: &str,
    request: &RequestEntry,
) -> Result<ExampleEntry, PremanError> {
    let location = || {
        Some(SourceLocation {
            file: full.to_string(),
            line: None,
            column: None,
        })
    };
    let raw = read_utf8(full)
        .and_then(|text| parse(&text, Mode::Strict))
        .map_err(|message| {
            PremanError::new(format!("failed to parse {full}: {message}")).with_location(location())
        })?;
    let parsed = safe_parse(&HTTP_EXAMPLE, &or_empty(raw)).map_err(|issues| {
        PremanError::new(format!("unexpected shape in {full}"))
            .with_details(issues.iter().map(|i| i.line(ROOT_PATH)))
            .with_location(location())
    })?;
    let name = parsed
        .get("name")
        .and_then(Value::as_str)
        .filter(|n| !n.is_empty())
        .map_or_else(
            || base[..base.len() - EXAMPLE_SUFFIX.len()].to_string(),
            str::to_string,
        );
    Ok(ExampleEntry {
        file: node_id_for(root, full),
        request_file: request.file.clone(),
        name,
        order: match parsed.get("order") {
            Some(Value::Num(n)) => Some(*n),
            _ => None,
        },
        example: parsed.to_json(&crate::js::number),
    })
}
