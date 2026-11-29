//! `report/xml.ts`: the little XML writer the JUnit report is built on.

const INDENT: &str = "  ";

/// Characters XML 1.0 rejects outright: C0 controls other than tab, newline and carriage return.
fn invalid_control(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}')
}

/// `escapeXml`: XML metacharacters escaped, control characters XML 1.0 rejects stripped.
pub fn escape_xml(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars().filter(|c| !invalid_control(*c)) {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

/// `XmlElement`. Attributes are in the order given; a `None` value is left out, as `undefined`
/// is in the TypeScript.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct XmlElement {
    pub name: String,
    pub attributes: Vec<(String, Option<String>)>,
    pub children: Vec<XmlElement>,
    pub text: Option<String>,
}

impl XmlElement {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    pub fn attribute(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.attributes.push((name.into(), Some(value.into())));
        self
    }

    pub fn optional_attribute(mut self, name: impl Into<String>, value: Option<String>) -> Self {
        self.attributes.push((name.into(), value));
        self
    }

    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }

    pub fn children(mut self, children: Vec<XmlElement>) -> Self {
        self.children = children;
        self
    }
}

fn render_element(element: &XmlElement, depth: usize, out: &mut String) {
    let indent = INDENT.repeat(depth);
    out.push_str(&indent);
    out.push('<');
    out.push_str(&element.name);
    for (name, value) in &element.attributes {
        if let Some(value) = value {
            out.push_str(&format!(" {name}=\"{}\"", escape_xml(value)));
        }
    }
    let text = element.text.as_deref().map(escape_xml).unwrap_or_default();
    if element.children.is_empty() {
        if text.is_empty() {
            out.push_str("/>");
        } else {
            out.push_str(&format!(">{text}</{}>", element.name));
        }
        return;
    }
    out.push_str(">\n");
    if !text.is_empty() {
        out.push_str(&INDENT.repeat(depth + 1));
        out.push_str(&text);
        out.push('\n');
    }
    for (i, child) in element.children.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        render_element(child, depth + 1, out);
    }
    out.push('\n');
    out.push_str(&indent);
    out.push_str(&format!("</{}>", element.name));
}

/// `renderXml`.
pub fn render_xml(root: &XmlElement) -> String {
    let mut out = String::new();
    render_element(root, 0, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_ampersand_and_angles_when_escape_then_entities_emitted() {
        assert_eq!(escape_xml("a < b & c > d"), "a &lt; b &amp; c &gt; d");
    }

    #[test]
    fn given_control_character_when_escape_then_stripped() {
        assert_eq!(escape_xml("before\u{0}\u{8}\tafter"), "before\tafter");
    }

    #[test]
    fn given_quotes_in_attribute_when_render_then_escaped() {
        let xml =
            render_xml(&XmlElement::new("node").attribute("value", "\"quoted\" and 'single'"));
        assert!(xml.contains("value=\"&quot;quoted&quot; and &apos;single&apos;\""));
    }

    #[test]
    fn given_nested_elements_when_render_then_well_formed() {
        let xml = render_xml(
            &XmlElement::new("root").children(vec![XmlElement::new("child").text("value")]),
        );
        assert_eq!(xml, "<root>\n  <child>value</child>\n</root>");
    }

    #[test]
    fn given_undefined_attribute_when_render_then_omitted() {
        let xml = render_xml(
            &XmlElement::new("node")
                .attribute("present", "1")
                .optional_attribute("absent", None),
        );
        assert_eq!(xml, "<node present=\"1\"/>");
    }
}
