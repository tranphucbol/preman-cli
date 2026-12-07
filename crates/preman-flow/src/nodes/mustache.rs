//! `{{name}}` text as Template and a configuration's value write it: Mustache's variables,
//! sections and inverted sections, read from the block's variables. Nothing is HTML-escaped: a
//! flow's text goes into requests and JSON, never into a page, so `{{x}}`, `{{{x}}}` and `{{&x}}`
//! all write the value as it is.

use preman_errors::PremanError;
use serde_json::Value;

const OPEN: &str = "{{";
const CLOSE: &str = "}}";
/// The name that reads a section's own item: `{{#items}}{{.}}{{/items}}`.
const ITEM: &str = ".";

#[derive(Debug, Clone, PartialEq)]
enum Part {
    Text(String),
    Name(String),
    Section {
        name: String,
        inverted: bool,
        body: Vec<Part>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Mustache {
    parts: Vec<Part>,
}

/// What one render wrote, and the names it found no value for, each once, in order.
pub(crate) struct Rendered {
    pub(crate) text: String,
    pub(crate) missing: Vec<String>,
}

impl Mustache {
    pub(crate) fn parse(source: &str) -> Result<Self, PremanError> {
        let mut stack: Vec<(String, bool, Vec<Part>)> = Vec::new();
        let mut parts = Vec::new();
        let mut rest = source;
        while let Some(start) = rest.find(OPEN) {
            if start > 0 {
                parts.push(Part::Text(rest[..start].to_owned()));
            }
            let after = &rest[start + OPEN.len()..];
            let (tag, skip) = if let Some(inner) = after.strip_prefix('{') {
                let end = inner
                    .find("}}}")
                    .ok_or_else(|| unclosed(source, &rest[start..]))?;
                (format!("&{}", &inner[..end]), 1 + end + 3)
            } else {
                let end = after
                    .find(CLOSE)
                    .ok_or_else(|| unclosed(source, &rest[start..]))?;
                (after[..end].to_owned(), end + CLOSE.len())
            };
            rest = &after[skip..];
            let tag = tag.trim();
            let (sigil, name) = match tag.chars().next() {
                Some(sigil @ ('#' | '^' | '/' | '!' | '&')) => (Some(sigil), tag[1..].trim()),
                _ => (None, tag),
            };
            match sigil {
                Some('!') => {}
                Some('#' | '^') => {
                    stack.push((name.to_owned(), sigil == Some('^'), parts));
                    parts = Vec::new();
                }
                Some('/') => match stack.pop() {
                    Some((open, inverted, outer)) if open == name => {
                        let body = std::mem::replace(&mut parts, outer);
                        parts.push(Part::Section {
                            name: open,
                            inverted,
                            body,
                        });
                    }
                    Some((open, ..)) => {
                        return Err(PremanError::new(format!(
                            "the template closes {{{{/{name}}}}} where {{{{#{open}}}}} is open"
                        )));
                    }
                    None => {
                        return Err(PremanError::new(format!(
                            "the template closes {{{{/{name}}}}}, which is not open"
                        )));
                    }
                },
                _ => parts.push(Part::Name(name.to_owned())),
            }
        }
        if !rest.is_empty() {
            parts.push(Part::Text(rest.to_owned()));
        }
        if let Some((open, ..)) = stack.pop() {
            return Err(PremanError::new(format!(
                "the template never closes {{{{#{open}}}}}"
            )));
        }
        Ok(Self { parts })
    }

    pub(crate) fn render(&self, root: &dyn Fn(&str) -> Option<Value>) -> Rendered {
        let mut rendered = Rendered {
            text: String::new(),
            missing: Vec::new(),
        };
        let mut stack = Vec::new();
        write(&self.parts, root, &mut stack, &mut rendered);
        rendered
    }
}

fn unclosed(source: &str, rest: &str) -> PremanError {
    let at = source.len() - rest.len();
    let line = source[..at].matches('\n').count() + 1;
    PremanError::new(format!(
        "the template opens {{{{ on line {line} and never closes it"
    ))
}

fn write(
    parts: &[Part],
    root: &dyn Fn(&str) -> Option<Value>,
    stack: &mut Vec<Value>,
    out: &mut Rendered,
) {
    for part in parts {
        match part {
            Part::Text(text) => out.text.push_str(text),
            Part::Name(name) => match lookup(name, root, stack) {
                Some(value) => out.text.push_str(&as_text(&value)),
                None => {
                    if !out.missing.contains(name) {
                        out.missing.push(name.clone());
                    }
                }
            },
            Part::Section {
                name,
                inverted,
                body,
            } => {
                let value = lookup(name, root, stack);
                let items: Vec<Value> = match value {
                    None | Some(Value::Null | Value::Bool(false)) => Vec::new(),
                    Some(Value::Array(items)) => items,
                    Some(Value::String(text)) if text.is_empty() => Vec::new(),
                    Some(other) => vec![other],
                };
                if *inverted {
                    if items.is_empty() {
                        write(body, root, stack, out);
                    }
                    continue;
                }
                for item in items {
                    stack.push(item);
                    write(body, root, stack, out);
                    stack.pop();
                }
            }
        }
    }
}

/// `a.b.c`: `a` from the innermost section that has it, else from the variables, then down.
fn lookup(name: &str, root: &dyn Fn(&str) -> Option<Value>, stack: &[Value]) -> Option<Value> {
    if name == ITEM {
        return stack.last().cloned();
    }
    let mut segments = name.split('.');
    let first = segments.next()?;
    let mut value = stack
        .iter()
        .rev()
        .find_map(|context| context.get(first).cloned())
        .or_else(|| root(first))?;
    for segment in segments {
        value = match &value {
            Value::Array(items) => items.get(segment.parse::<usize>().ok()?)?.clone(),
            other => other.get(segment)?.clone(),
        };
    }
    Some(value)
}

fn as_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod unit {
    use serde_json::json;

    use super::*;

    fn render(source: &str, vars: Value) -> Rendered {
        Mustache::parse(source)
            .unwrap()
            .render(&|name| vars.get(name).cloned())
    }

    #[test]
    fn given_names_sections_and_inverted_sections_when_rendered_then_each_reads_its_variable() {
        let vars = json!({
            "name": "Ada",
            "order": {"id": 7, "lines": [{"sku": "a"}, {"sku": "b"}]},
            "tags": [],
            "paid": true,
        });
        let out = render(
            "{{name}} #{{order.id}}:{{#order.lines}} {{sku}}{{/order.lines}}{{^tags}} untagged{{/tags}}{{#paid}} paid{{/paid}}{{! hidden }}",
            vars,
        );
        assert_eq!(out.text, "Ada #7: a b untagged paid");
        assert!(out.missing.is_empty());
    }

    #[test]
    fn given_a_name_without_a_value_when_rendered_then_it_writes_nothing_and_is_named() {
        let out = render(
            "Hi {{who}}, {{{who}}} and {{&amount}}",
            json!({"amount": 5}),
        );
        assert_eq!(out.text, "Hi ,  and 5");
        assert_eq!(out.missing, vec!["who"]);
    }

    #[test]
    fn given_a_section_left_open_when_parsed_then_it_says_which() {
        let error = Mustache::parse("{{#items}}{{.}}").unwrap_err();
        assert_eq!(error.message, "the template never closes {{#items}}");
        let error = Mustache::parse("{{#a}}{{/b}}").unwrap_err();
        assert_eq!(
            error.message,
            "the template closes {{/b}} where {{#a}} is open"
        );
        let error = Mustache::parse("line\n{{name").unwrap_err();
        assert_eq!(
            error.message,
            "the template opens {{ on line 2 and never closes it"
        );
    }
}
