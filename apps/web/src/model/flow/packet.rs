//! A packet's value as the page can show it. An event carries a packet's first bytes and, when
//! the JSON is longer, a body handle to read the rest by: a handle, never the value. The body
//! store keeps every packet of its last few runs, so the rest comes from the store while it holds
//! the run, else from the run's history, else the preview stands with a note saying so. A start
//! that is all there is still shows as a tree of what ended before the cut.

use std::rc::Rc;

use protocol::flow::PacketRef;
use protocol::history::FlowPacket;
use serde_json::Value;

use crate::model::body::format_bytes;

pub const LOADING: &str = "Reading the whole value…";
pub const GONE: &str = "The whole value is no longer kept; this is its start.";

/// What the page read of a packet beyond its preview.
#[derive(Debug, Clone, PartialEq)]
pub enum Kept {
    /// Asked for; the preview stands in until it comes.
    Loading,
    /// Its JSON as read: all of it, or its start when `cut` at a limit.
    Read {
        text: Rc<str>,
        value: Option<Rc<Value>>,
        cut: bool,
    },
    /// Neither the body store nor the history holds it any more.
    Gone,
}

impl Kept {
    /// Parsed once here, so a panel that repaints on every event does not parse it again.
    pub fn read(text: String, cut: bool) -> Self {
        let value = if cut {
            salvage(&text)
        } else {
            serde_json::from_str(&text).ok()
        }
        .map(Rc::new);
        Self::Read {
            text: text.into(),
            value,
            cut,
        }
    }

    pub fn of(packet: &FlowPacket) -> Self {
        Self::read(packet.data.clone(), packet.cut)
    }
}

/// A packet ready to paint: its value when its whole JSON is in hand, else its text, and a note
/// when what shows is not all of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    pub value: Option<Rc<Value>>,
    pub text: Rc<str>,
    pub note: Option<String>,
}

impl Shown {
    /// The value to draw: the parsed JSON, else the text as a string.
    pub fn json(&self) -> Value {
        self.value
            .as_deref()
            .cloned()
            .unwrap_or_else(|| Value::String(self.text.to_string()))
    }
}

/// Whether the page has to read the packet beyond the preview its event carried.
pub fn wanted(packet: &PacketRef) -> bool {
    packet.body_handle.is_some()
}

pub fn shown(packet: &PacketRef, kept: Option<&Kept>) -> Shown {
    let start = || salvage(&packet.preview).map(Rc::new);
    let preview = |note: Option<String>| Shown {
        value: start(),
        text: packet.preview.as_str().into(),
        note,
    };
    if !wanted(packet) {
        let whole = packet.preview.len() as u64 >= packet.bytes;
        return Shown {
            value: if whole {
                serde_json::from_str(&packet.preview).ok().map(Rc::new)
            } else {
                start()
            },
            text: packet.preview.as_str().into(),
            note: (!whole).then(|| first_of(packet.preview.len(), packet.bytes)),
        };
    }
    match kept {
        Some(Kept::Read { text, value, cut }) => Shown {
            value: value.clone(),
            text: text.clone(),
            note: cut.then(|| first_of(text.len(), packet.bytes)),
        },
        Some(Kept::Gone) => preview(Some(GONE.to_owned())),
        Some(Kept::Loading) | None => preview(Some(LOADING.to_owned())),
    }
}

/// The JSON value the start of a cut text holds: every member and item that ended before the
/// cut, its open objects and lists closed after them. `None` when not even one did, or when the
/// text is not JSON at all.
pub fn salvage(text: &str) -> Option<Value> {
    if let Ok(value) = serde_json::from_str(text) {
        return Some(value);
    }
    // Each open container: its closer, and whether it is an object waiting for a member's value.
    let mut open: Vec<(u8, bool)> = Vec::new();
    let mut safe: Option<(usize, Vec<u8>)> = None;
    let mut scalar = false;
    let mut bytes = text.bytes().enumerate().peekable();
    let ended = |open: &mut Vec<(u8, bool)>, at: usize, safe: &mut Option<(usize, Vec<u8>)>| {
        if let Some((_, waiting)) = open.last_mut() {
            *waiting = false;
        }
        *safe = Some((at, open.iter().rev().map(|(closer, _)| *closer).collect()));
    };
    while let Some((at, byte)) = bytes.next() {
        if scalar && matches!(byte, b',' | b'}' | b']' | b' ' | b'\n' | b'\r' | b'\t') {
            scalar = false;
            ended(&mut open, at, &mut safe);
        }
        match byte {
            b'"' => {
                let mut end = None;
                while let Some((inner, byte)) = bytes.next() {
                    match byte {
                        b'\\' => {
                            bytes.next();
                        }
                        b'"' => {
                            end = Some(inner + 1);
                            break;
                        }
                        _ => {}
                    }
                }
                let Some(end) = end else {
                    break;
                };
                let key = matches!(open.last(), Some((b'}', false)));
                if !key {
                    ended(&mut open, end, &mut safe);
                }
            }
            b'{' => open.push((b'}', false)),
            b'[' => open.push((b']', true)),
            b'}' | b']' => {
                open.pop()?;
                ended(&mut open, at + 1, &mut safe);
            }
            b':' => {
                if let Some((_, waiting)) = open.last_mut() {
                    *waiting = true;
                }
            }
            b',' | b' ' | b'\n' | b'\r' | b'\t' => {}
            _ => scalar = true,
        }
    }
    let (end, closers) = safe?;
    let mut whole = text.get(..end)?.to_owned();
    whole.push_str(std::str::from_utf8(&closers).ok()?);
    serde_json::from_str(&whole).ok()
}

/// A failed validation's errors, one line each as `instancePath: message`, when `value` is what
/// Validate's Fail port sends: `{data, errors: [{instancePath, message, …}]}`. The whole value
/// is `/`.
pub fn validation_errors(value: &Value) -> Option<Vec<String>> {
    let errors = value.get("errors")?.as_array()?;
    value.get("data")?;
    errors
        .iter()
        .map(|error| {
            let path = error.get("instancePath")?.as_str()?;
            let message = error.get("message")?.as_str()?;
            let path = if path.is_empty() { ROOT_PATH } else { path };
            Some(format!("{path}: {message}"))
        })
        .collect()
}

/// How a validation error names the whole value.
const ROOT_PATH: &str = "/";

fn first_of(shown: usize, bytes: u64) -> String {
    format!(
        "Showing the first {} of {}.",
        format_bytes(shown as u64),
        format_bytes(bytes)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_a_validate_fail_packet_when_read_then_each_error_is_its_path_and_message() {
        let failed = serde_json::json!({
            "data": { "age": -1 },
            "errors": [
                { "instancePath": "", "message": "\"pet\" is a required property" },
                { "instancePath": "/age", "message": "-1 is less than the minimum of 0" },
            ],
        });

        assert_eq!(
            validation_errors(&failed),
            Some(vec![
                "/: \"pet\" is a required property".to_owned(),
                "/age: -1 is less than the minimum of 0".to_owned()
            ])
        );
        assert_eq!(validation_errors(&serde_json::json!({ "errors": [] })), None);
        assert_eq!(
            validation_errors(&serde_json::json!({ "data": 1, "errors": [{ "code": 1 }] })),
            None
        );
    }

    fn long() -> PacketRef {
        PacketRef {
            id: 5,
            bytes: 900,
            preview: "{\"token\":\"eyJ".to_owned(),
            body_handle: Some("body-5".to_owned()),
        }
    }

    #[test]
    fn given_a_packet_with_a_handle_when_not_read_yet_then_its_preview_shows_and_never_the_handle() {
        let shown = shown(&long(), None);
        assert_eq!(&*shown.text, "{\"token\":\"eyJ");
        assert_eq!(shown.value, None);
        assert_eq!(shown.note.as_deref(), Some(LOADING));
        assert!(!shown.json().to_string().contains("body-5"));
    }

    #[test]
    fn given_a_packet_read_whole_when_shown_then_it_is_its_json_without_a_note() {
        let whole = format!("{{\"token\":\"eyJ{}\"}}", "x".repeat(880));
        let kept = Kept::read(whole.clone(), false);
        let shown = shown(&long(), Some(&kept));
        assert_eq!(shown.note, None);
        assert_eq!(&*shown.text, whole.as_str());
        assert_eq!(
            shown
                .value
                .as_deref()
                .and_then(|value| value.get("token"))
                .and_then(Value::as_str)
                .map(str::len),
            Some(883)
        );
    }

    #[test]
    fn given_a_handle_the_store_and_the_history_let_go_when_shown_then_the_preview_says_so() {
        let shown = shown(&long(), Some(&Kept::Gone));
        assert_eq!(&*shown.text, "{\"token\":\"eyJ");
        assert_eq!(shown.note.as_deref(), Some(GONE));
    }

    #[test]
    fn given_a_packet_the_history_cut_in_its_first_value_when_shown_then_it_is_text_and_says_how_much() {
        let packet = FlowPacket {
            id: 5,
            bytes: 900,
            cut: true,
            data: "{\"token\":\"eyJxxxx".to_owned(),
        };
        let shown = shown(&long(), Some(&Kept::of(&packet)));
        assert_eq!(shown.value, None);
        assert_eq!(shown.json(), Value::String("{\"token\":\"eyJxxxx".to_owned()));
        assert!(
            shown
                .note
                .as_deref()
                .is_some_and(|note| note.starts_with("Showing the first"))
        );
    }

    #[test]
    fn given_a_small_packet_when_shown_then_its_preview_is_all_of_it() {
        let packet = PacketRef {
            id: 1,
            bytes: 7,
            preview: "\"admin\"".to_owned(),
            body_handle: None,
        };
        let shown = shown(&packet, None);
        assert_eq!(shown.note, None);
        assert_eq!(shown.value.as_deref(), Some(&Value::String("admin".to_owned())));
    }

    #[test]
    fn given_json_cut_inside_a_later_member_when_salvaged_then_the_members_before_it_stand() {
        let cut = r#"{"status": 200, "body": {"order_no": "A1", "items": [{"id": 7}, {"id": 8, "na"#;
        assert_eq!(
            salvage(cut),
            Some(
                serde_json::json!({ "status": 200, "body": { "order_no": "A1", "items": [{ "id": 7 }, { "id": 8 }] } })
            )
        );
    }

    #[test]
    fn given_json_cut_after_a_number_or_an_escaped_quote_when_salvaged_then_they_are_kept() {
        assert_eq!(salvage(r#"[1, 22, 3"#), Some(serde_json::json!([1, 22])));
        assert_eq!(
            salvage(r#"{"a": "say \"hi\"", "b": tr"#),
            Some(serde_json::json!({ "a": "say \"hi\"" }))
        );
    }

    #[test]
    fn given_text_that_is_not_json_when_salvaged_then_there_is_nothing() {
        assert_eq!(salvage("Showing the first 512 B"), None);
    }

    #[test]
    fn given_a_long_packet_the_preview_cut_when_shown_then_its_start_is_a_tree_with_a_note() {
        let packet = PacketRef {
            id: 9,
            bytes: 629,
            preview: r#"{"status": "OK", "body": {"order_no": "A1", "pad": "xx"#.to_owned(),
            body_handle: None,
        };
        let shown = shown(&packet, None);
        assert_eq!(
            shown.value.as_deref(),
            Some(&serde_json::json!({ "status": "OK", "body": { "order_no": "A1" } }))
        );
        assert!(shown.note.is_some_and(|note| note.starts_with("Showing the first")));
    }
}
