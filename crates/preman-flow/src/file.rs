//! A `.flow` file read once, kept as written. The parsed document answers questions; the text and
//! the byte span of every node and connection are what a write splices into (decision 4), so a
//! key preman does not know, a node type it cannot run and the file's own indentation all survive.

use std::ops::Range;
use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use preman_errors::PremanError;
use serde_json::Value;

const FLOW_KEY: &str = "flow";
const NODES_KEY: &str = "nodes";
const CONNECTIONS_KEY: &str = "connections";
const SCENARIOS_KEY: &str = "scenarios";

#[derive(Debug, Clone)]
pub struct RawFlow {
    pub path: PathBuf,
    pub text: String,
    pub doc: Value,
    /// In file order: the order every error and every dispatch tie follows.
    pub nodes: Vec<RawNode>,
    pub connections: Vec<RawConnection>,
}

#[derive(Debug, Clone)]
pub struct RawNode {
    pub id: String,
    pub type_id: String,
    /// The whole node object, `type`, `pos`, `config` and `ui` included.
    pub value: Value,
    /// The node object's bytes in [`RawFlow::text`].
    pub span: Range<usize>,
}

#[derive(Debug, Clone)]
pub struct RawConnection {
    pub id: String,
    pub source: String,
    pub source_port: String,
    pub target: String,
    pub target_port: String,
    pub span: Range<usize>,
}

/// A row of `flow.scenarios`: the Start inputs a named case runs with (decision 17).
#[derive(Debug, Clone, PartialEq)]
pub struct Scenario {
    pub id: String,
    pub name: String,
    pub data: IndexMap<String, Value>,
}

impl RawNode {
    #[must_use]
    pub fn config(&self) -> &Value {
        &self.value["config"]
    }

    #[must_use]
    pub fn ui(&self) -> &Value {
        &self.value["ui"]
    }
}

/// Reads and parses a `.flow` file.
pub fn read_flow(path: &Path) -> Result<RawFlow, PremanError> {
    let text = std::fs::read_to_string(path).map_err(|error| {
        PremanError::new(format!("cannot read flow \"{}\": {error}", path.display()))
    })?;
    RawFlow::parse(path, text)
}

fn not_a_flow(path: &Path, why: &str) -> PremanError {
    PremanError::new(format!("\"{}\" is not a flow file: {why}", path.display()))
}

impl RawFlow {
    pub fn parse(path: &Path, text: String) -> Result<Self, PremanError> {
        let doc: Value = serde_json::from_str(&text)
            .map_err(|error| not_a_flow(path, &format!("invalid JSON ({error})")))?;
        let nodes_value = doc
            .get(FLOW_KEY)
            .and_then(|flow| flow.get(NODES_KEY))
            .and_then(Value::as_object)
            .ok_or_else(|| not_a_flow(path, "it has no flow.nodes object"))?;
        let node_spans = spans::members(&text, &[FLOW_KEY, NODES_KEY]);
        let mut nodes = Vec::with_capacity(nodes_value.len());
        for (id, value) in nodes_value {
            let type_id = value
                .get("type")
                .and_then(Value::as_str)
                .ok_or_else(|| not_a_flow(path, &format!("node {id} has no type")))?;
            nodes.push(RawNode {
                id: id.clone(),
                type_id: type_id.to_owned(),
                value: value.clone(),
                span: span_of(&node_spans, id),
            });
        }
        let connection_spans = spans::members(&text, &[FLOW_KEY, CONNECTIONS_KEY]);
        let mut connections = Vec::new();
        if let Some(map) = doc[FLOW_KEY]
            .get(CONNECTIONS_KEY)
            .and_then(Value::as_object)
        {
            for (id, value) in map {
                let field = |key: &str| {
                    value
                        .get(key)
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .ok_or_else(|| not_a_flow(path, &format!("connection {id} has no {key}")))
                };
                connections.push(RawConnection {
                    id: id.clone(),
                    source: field("source")?,
                    source_port: field("sourcePort")?,
                    target: field("target")?,
                    target_port: field("targetPort")?,
                    span: span_of(&connection_spans, id),
                });
            }
        }
        Ok(Self {
            path: path.to_path_buf(),
            text,
            doc,
            nodes,
            connections,
        })
    }

    /// The flow's own name, else its file name.
    #[must_use]
    pub fn name(&self) -> String {
        match self.doc.get("name").and_then(Value::as_str) {
            Some(name) if !name.is_empty() => name.to_owned(),
            _ => self
                .path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default(),
        }
    }

    #[must_use]
    pub fn node(&self, id: &str) -> Option<&RawNode> {
        self.nodes.iter().find(|node| node.id == id)
    }

    /// `flow.scenarios`, in file order. A row is `{id, key, value}`; a row without a key is
    /// skipped, as Postman's own table shows it empty.
    #[must_use]
    pub fn scenarios(&self) -> Vec<Scenario> {
        let Some(map) = self.doc[FLOW_KEY]
            .get(SCENARIOS_KEY)
            .and_then(Value::as_object)
        else {
            return Vec::new();
        };
        map.iter()
            .map(|(id, scenario)| {
                let mut data = IndexMap::new();
                if let Some(rows) = scenario.get("data").and_then(Value::as_object) {
                    for row in rows.values() {
                        if let Some(key) = row.get("key").and_then(Value::as_str) {
                            data.insert(
                                key.to_owned(),
                                row.get("value").cloned().unwrap_or(Value::Null),
                            );
                        }
                    }
                }
                Scenario {
                    id: id.clone(),
                    name: scenario
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or(id)
                        .to_owned(),
                    data,
                }
            })
            .collect()
    }

    /// The bytes of the node `id` as the file holds them.
    #[must_use]
    pub fn node_text(&self, id: &str) -> Option<&str> {
        self.node(id).map(|node| &self.text[node.span.clone()])
    }
}

fn span_of(spans: &[spans::Member], key: &str) -> Range<usize> {
    spans
        .iter()
        .find(|member| member.key == key)
        .map_or(0..0, |member| member.value.clone())
}

/// A JSON scanner that only measures: where each value starts and ends. The text has already
/// parsed, so a scan that fails returns nothing rather than an error.
pub(crate) mod spans {
    use std::ops::Range;

    #[derive(Debug, Clone)]
    pub struct Member {
        pub key: String,
        /// The key's opening quote.
        pub key_start: usize,
        pub value: Range<usize>,
    }

    pub fn skip_ws(bytes: &[u8], mut at: usize) -> usize {
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        at
    }

    fn string_end(bytes: &[u8], start: usize) -> Option<usize> {
        let mut at = start + 1;
        while at < bytes.len() {
            match bytes[at] {
                b'\\' => at += 2,
                b'"' => return Some(at + 1),
                _ => at += 1,
            }
        }
        None
    }

    /// The end of the value that starts at `start`.
    pub fn value_end(bytes: &[u8], start: usize) -> Option<usize> {
        match *bytes.get(start)? {
            b'"' => string_end(bytes, start),
            open @ (b'{' | b'[') => {
                let close = if open == b'{' { b'}' } else { b']' };
                let mut at = skip_ws(bytes, start + 1);
                if bytes.get(at) == Some(&close) {
                    return Some(at + 1);
                }
                loop {
                    if open == b'{' {
                        at = string_end(bytes, at)?;
                        at = skip_ws(bytes, at);
                        at = skip_ws(bytes, at + 1);
                    }
                    at = value_end(bytes, at)?;
                    at = skip_ws(bytes, at);
                    match *bytes.get(at)? {
                        b',' => at = skip_ws(bytes, at + 1),
                        byte if byte == close => return Some(at + 1),
                        _ => return None,
                    }
                }
            }
            _ => {
                let mut at = start;
                while at < bytes.len()
                    && !matches!(bytes[at], b',' | b'}' | b']')
                    && !bytes[at].is_ascii_whitespace()
                {
                    at += 1;
                }
                Some(at)
            }
        }
    }

    /// The members of the object that starts at `start`, in order.
    pub fn object_members(text: &str, start: usize) -> Option<Vec<Member>> {
        let bytes = text.as_bytes();
        if bytes.get(start) != Some(&b'{') {
            return None;
        }
        let mut members = Vec::new();
        let mut at = skip_ws(bytes, start + 1);
        if bytes.get(at) == Some(&b'}') {
            return Some(members);
        }
        loop {
            let key_end = string_end(bytes, at)?;
            let key: String = serde_json::from_str(&text[at..key_end]).ok()?;
            let colon = skip_ws(bytes, key_end);
            let value_start = skip_ws(bytes, colon + 1);
            let end = value_end(bytes, value_start)?;
            members.push(Member {
                key,
                key_start: at,
                value: value_start..end,
            });
            at = skip_ws(bytes, end);
            match *bytes.get(at)? {
                b',' => at = skip_ws(bytes, at + 1),
                b'}' => return Some(members),
                _ => return None,
            }
        }
    }

    /// The elements of the array that starts at `start`, in order.
    pub fn array_elements(text: &str, start: usize) -> Option<Vec<Range<usize>>> {
        let bytes = text.as_bytes();
        if bytes.get(start) != Some(&b'[') {
            return None;
        }
        let mut elements = Vec::new();
        let mut at = skip_ws(bytes, start + 1);
        if bytes.get(at) == Some(&b']') {
            return Some(elements);
        }
        loop {
            let end = value_end(bytes, at)?;
            elements.push(at..end);
            at = skip_ws(bytes, end);
            match *bytes.get(at)? {
                b',' => at = skip_ws(bytes, at + 1),
                b']' => return Some(elements),
                _ => return None,
            }
        }
    }

    /// The span of the value at `pointer`: object keys, or array indexes written as numbers.
    pub fn locate(text: &str, pointer: &[&str]) -> Option<Range<usize>> {
        let bytes = text.as_bytes();
        let start = skip_ws(bytes, 0);
        let mut span = start..value_end(bytes, start)?;
        for segment in pointer {
            span = match bytes.get(span.start)? {
                b'{' => {
                    object_members(text, span.start)?
                        .into_iter()
                        .find(|member| member.key == *segment)?
                        .value
                }
                b'[' => {
                    let index: usize = segment.parse().ok()?;
                    array_elements(text, span.start)?.into_iter().nth(index)?
                }
                _ => return None,
            };
        }
        Some(span)
    }

    /// The members of the object at `pointer`; none when it is absent or not an object.
    pub fn members(text: &str, pointer: &[&str]) -> Vec<Member> {
        locate(text, pointer)
            .and_then(|span| object_members(text, span.start))
            .unwrap_or_default()
    }
}
