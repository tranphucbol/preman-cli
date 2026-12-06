//! A packet's value as the page can show it. An event carries a packet's first bytes and, when
//! the JSON is longer, a body handle to read the rest by: a handle, never the value. The body
//! store keeps a handful of bodies, so the rest comes from the store while it holds it, else from
//! the run's history, else the preview stands with a note saying so.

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
            None
        } else {
            serde_json::from_str(&text).ok().map(Rc::new)
        };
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
    let preview = |note: Option<String>| Shown {
        value: None,
        text: packet.preview.as_str().into(),
        note,
    };
    if !wanted(packet) {
        let whole = packet.preview.len() as u64 >= packet.bytes;
        return Shown {
            value: if whole {
                serde_json::from_str(&packet.preview).ok().map(Rc::new)
            } else {
                None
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
    fn given_a_packet_the_history_cut_when_shown_then_it_is_text_and_says_how_much() {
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
}
