//! A request that reads its schema from its server (plan 037, D18), minus the pixels: what the
//! proto chip and the method picker say about the server's answer. The engine asks the server and
//! keeps the answer for its process (D19); the page only holds what it was told.

use std::collections::BTreeSet;

use protocol::{EngineError, MethodChoices, ReflectionSource, SchemaFailure};

use crate::model::palette::{PaletteItem, PaletteKind, method_item};
use crate::model::protos::{ChipTone, methods_label};

/// The chip's text: the request has no file to name.
pub const REFLECTION_CHIP: &str = "Reflection";
/// The popover's heading.
pub const REFLECTION_HEADING: &str = "Server reflection";
pub const ASK_AGAIN_LABEL: &str = "Ask the server again";
pub const CHOOSE_PROTO_LABEL: &str = "Choose a .proto file…";
/// The picker's rows that act rather than choose a method, by their ids.
pub const ASK_AGAIN_ID: &str = "ask-again";
pub const CHOOSE_PROTO_ID: &str = "choose-proto";
const ANSWERED: &str = "Answered.";

/// What the request's server answered, for the request it was asked for: the chip and the picker
/// share one, so the dot and the list cannot disagree.
#[derive(Clone, Debug, PartialEq)]
pub struct Reflected {
    pub node_id: String,
    pub choices: MethodChoices,
}

/// A call that failed before the server could be asked (no environment chosen, a draft that does
/// not parse) reads as the server's own failure would: the picker's row says why.
pub fn failed_reflection(error: EngineError) -> MethodChoices {
    MethodChoices {
        methods: Vec::new(),
        warnings: Vec::new(),
        protos: Vec::new(),
        reflection: Some(ReflectionSource {
            authority: String::new(),
            failure: Some(SchemaFailure {
                message: error.message,
                details: error.details,
                location: None,
                suggestion: None,
            }),
        }),
    }
}

/// Why the server gave no methods, when it did not answer.
pub fn reflection_failure(choices: &MethodChoices) -> Option<&SchemaFailure> {
    choices.reflection.as_ref()?.failure.as_ref()
}

/// The server that was asked, when the request's url resolved to one.
pub fn reflection_authority(choices: &MethodChoices) -> Option<&str> {
    choices
        .reflection
        .as_ref()
        .map(|reflection| reflection.authority.as_str())
        .filter(|authority| !authority.is_empty())
}

/// The chip's dot: `None` until the server has been asked, since nothing is known about it yet.
pub fn reflection_tone(choices: Option<&MethodChoices>) -> Option<ChipTone> {
    let choices = choices?;
    Some(if reflection_failure(choices).is_some() {
        ChipTone::Danger
    } else {
        ChipTone::Ok
    })
}

/// `Answered. 2 services, 4 methods.`
pub fn answered_note(choices: &MethodChoices) -> String {
    let services = choices
        .methods
        .iter()
        .map(|method| method.service_name.as_str())
        .collect::<BTreeSet<_>>()
        .len();
    let services = if services == 1 {
        "1 service".to_owned()
    } else {
        format!("{services} services")
    };
    format!("{ANSWERED} {services}, {}.", methods_label(choices.methods.len()))
}

/// The picker's rows for a reflected request: the server's methods under its authority, then the
/// two ways on, asking again and going back to a `.proto`. The failure is not a row: the picker
/// shows it above them, where a message that wraps has room.
pub fn reflected_items(choices: &MethodChoices) -> Vec<PaletteItem> {
    let group = reflection_authority(choices).map(str::to_owned);
    let mut items: Vec<PaletteItem> = choices
        .methods
        .iter()
        .map(|choice| {
            // The authority is the heading already; a row says only which side streams.
            let mut item = method_item(choice, group.clone());
            item.detail = item.note.clone();
            item
        })
        .collect();
    items.push(action_item(ASK_AGAIN_ID, ASK_AGAIN_LABEL));
    items.push(action_item(CHOOSE_PROTO_ID, CHOOSE_PROTO_LABEL));
    items
}

fn action_item(id: &str, label: &str) -> PaletteItem {
    PaletteItem {
        kind: PaletteKind::Action,
        id: id.to_owned(),
        label: label.to_owned(),
        detail: None,
        group: None,
        note: None,
    }
}

/// The method paths whose request is a stream: the message editor says an array sends each item.
pub fn request_streams(choices: &MethodChoices) -> Vec<String> {
    choices
        .methods
        .iter()
        .filter(|method| method.request_stream)
        .map(|method| method.method_path.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use protocol::MethodChoice;

    use super::*;

    const AUTHORITY: &str = "127.0.0.1:50051";
    const REFUSED: &str =
        "server reflection failed: 12 UNIMPLEMENTED: unknown service grpc.reflection.v1.ServerReflection";
    const HINT: &str = "the server may not serve reflection; declare a .proto instead";

    fn method(path: &str, request_stream: bool, response_stream: bool) -> MethodChoice {
        let (service, name) = path.rsplit_once('.').unwrap();
        MethodChoice {
            method_path: path.to_owned(),
            service_name: service.to_owned(),
            method_name: name.to_owned(),
            spec: String::new(),
            spec_label: AUTHORITY.to_owned(),
            request_type: "test.echo.EchoRequest".to_owned(),
            response_type: "test.echo.EchoResponse".to_owned(),
            streaming: request_stream || response_stream,
            request_stream,
            response_stream,
            schema_location: None,
            undeclared: false,
        }
    }

    fn answered(methods: Vec<MethodChoice>) -> MethodChoices {
        MethodChoices {
            methods,
            warnings: Vec::new(),
            protos: Vec::new(),
            reflection: Some(ReflectionSource {
                authority: AUTHORITY.to_owned(),
                failure: None,
            }),
        }
    }

    fn served() -> MethodChoices {
        answered(vec![
            method("test.echo.EchoService.Echo", false, false),
            method("test.echo.StreamService.Chat", true, true),
            method("test.echo.StreamService.Download", false, true),
            method("test.echo.StreamService.Upload", true, false),
        ])
    }

    fn refused() -> MethodChoices {
        MethodChoices {
            reflection: Some(ReflectionSource {
                authority: AUTHORITY.to_owned(),
                failure: Some(SchemaFailure {
                    message: REFUSED.to_owned(),
                    details: vec![HINT.to_owned()],
                    location: None,
                    suggestion: None,
                }),
            }),
            ..answered(Vec::new())
        }
    }

    #[test]
    fn given_the_server_not_asked_when_the_chip_is_drawn_then_its_dot_is_unknown() {
        assert_eq!(reflection_tone(None), None);
        assert_eq!(reflection_tone(Some(&served())), Some(ChipTone::Ok));
        assert_eq!(reflection_tone(Some(&refused())), Some(ChipTone::Danger));
    }

    #[test]
    fn given_an_answer_when_noted_then_services_and_methods_are_counted() {
        assert_eq!(answered_note(&served()), "Answered. 2 services, 4 methods.");
        let one = answered(vec![method("test.echo.EchoService.Echo", false, false)]);
        assert_eq!(answered_note(&one), "Answered. 1 service, 1 method.");
        assert_eq!(answered_note(&answered(Vec::new())), "Answered. 0 services, 0 methods.");
    }

    #[test]
    fn given_an_answer_when_listed_then_the_methods_sit_under_the_authority_with_their_stream_kinds() {
        let items = reflected_items(&served());
        let rows: Vec<_> = items
            .iter()
            .map(|item| {
                (
                    item.kind,
                    item.label.as_str(),
                    item.group.as_deref(),
                    item.note.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                (PaletteKind::Method, "test.echo.EchoService.Echo", Some(AUTHORITY), None),
                (
                    PaletteKind::Method,
                    "test.echo.StreamService.Chat",
                    Some(AUTHORITY),
                    Some("bidi stream")
                ),
                (
                    PaletteKind::Method,
                    "test.echo.StreamService.Download",
                    Some(AUTHORITY),
                    Some("server stream")
                ),
                (
                    PaletteKind::Method,
                    "test.echo.StreamService.Upload",
                    Some(AUTHORITY),
                    Some("client stream")
                ),
                (PaletteKind::Action, ASK_AGAIN_LABEL, None, None),
                (PaletteKind::Action, CHOOSE_PROTO_LABEL, None, None),
            ]
        );
        assert_eq!(items[1].detail.as_deref(), Some("bidi stream"));
        assert_eq!(items[0].detail, None);
        assert_eq!(items[4].id, ASK_AGAIN_ID);
        assert_eq!(items[5].id, CHOOSE_PROTO_ID);
    }

    #[test]
    fn given_a_refusal_when_listed_then_only_the_ways_on_are_rows_and_the_failure_is_kept() {
        let choices = refused();
        let items = reflected_items(&choices);
        assert_eq!(
            items.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(),
            [ASK_AGAIN_ID, CHOOSE_PROTO_ID]
        );
        let failure = reflection_failure(&choices).unwrap();
        assert_eq!(failure.message, REFUSED);
        assert_eq!(failure.details, [HINT]);
    }

    #[test]
    fn given_a_call_that_failed_when_read_then_it_is_a_failure_with_no_authority() {
        let choices = failed_reflection(EngineError {
            message: "no environment is selected".to_owned(),
            details: vec!["choose one".to_owned()],
            exit_code: 1,
        });
        assert_eq!(reflection_authority(&choices), None);
        assert_eq!(reflection_tone(Some(&choices)), Some(ChipTone::Danger));
        assert_eq!(reflection_failure(&choices).unwrap().details, ["choose one"]);
        assert_eq!(reflection_authority(&served()), Some(AUTHORITY));
    }

    #[test]
    fn given_an_answer_when_streams_are_asked_then_the_client_and_bidi_methods_are_named() {
        assert_eq!(
            request_streams(&served()),
            ["test.echo.StreamService.Chat", "test.echo.StreamService.Upload"]
        );
    }
}
