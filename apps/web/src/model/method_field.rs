//! The Method field a new gRPC request is made with, in the `+` form and the sidebar's "New gRPC
//! request" alike: which methods it offers and which one a submit writes.

use protocol::MethodChoice;

use super::palette::{method_choice_id, stream_kind};

/// The field is optional: a request made without one says "Pick a method first" on Send and
/// offers the picker there.
pub const NO_METHOD: &str = "";
pub const NO_METHOD_LABEL: &str = "None yet";

/// Only declared methods: an undeclared proto, found because the workspace declares none, has no
/// request yet to write its location into.
pub fn declared(methods: Vec<MethodChoice>) -> Vec<MethodChoice> {
    methods.into_iter().filter(|method| !method.undeclared).collect()
}

/// The field's rows as `(value, label)`: "None yet" first, then each method with its proto, and
/// the kind of stream when it is one, as the picker says it.
pub fn offered(methods: &[MethodChoice]) -> Vec<(String, String)> {
    std::iter::once((NO_METHOD.to_owned(), NO_METHOD_LABEL.to_owned()))
        .chain(methods.iter().map(|choice| {
            let label = match stream_kind(choice) {
                Some(kind) => format!("{} · {} · {kind}", choice.method_path, choice.spec_label),
                None => format!("{} · {}", choice.method_path, choice.spec_label),
            };
            (method_choice_id(choice), label)
        }))
        .collect()
}

/// What a submit writes for the field's value: nothing for "None yet", or while the list is still
/// being read.
pub fn picked(methods: Option<&[MethodChoice]>, wanted: &str) -> Option<MethodChoice> {
    methods?
        .iter()
        .find(|choice| method_choice_id(choice) == wanted)
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: &str = "protos/echo.proto";

    fn choice(method_path: &str, streaming: bool, undeclared: bool) -> MethodChoice {
        MethodChoice {
            method_path: method_path.to_owned(),
            service_name: "test.Echo".to_owned(),
            method_name: method_path.rsplit('.').next().unwrap_or_default().to_owned(),
            spec: SPEC.to_owned(),
            spec_label: "echo.proto".to_owned(),
            request_type: "test.Req".to_owned(),
            response_type: "test.Res".to_owned(),
            streaming,
            request_stream: false,
            response_stream: streaming,
            schema_location: None,
            undeclared,
        }
    }

    #[test]
    fn given_an_undeclared_method_when_declared_then_it_is_left_out() {
        let kept = declared(vec![
            choice("test.Echo.Ping", false, false),
            choice("test.Echo.Found", false, true),
        ]);
        assert_eq!(kept, vec![choice("test.Echo.Ping", false, false)]);
    }

    #[test]
    fn given_methods_when_offered_then_none_comes_first_and_a_stream_says_its_kind() {
        let rows = offered(&[
            choice("test.Echo.Ping", false, false),
            choice("test.Echo.Watch", true, false),
        ]);
        assert_eq!(
            rows,
            vec![
                (NO_METHOD.to_owned(), NO_METHOD_LABEL.to_owned()),
                (
                    format!("{SPEC}#test.Echo.Ping"),
                    "test.Echo.Ping · echo.proto".to_owned()
                ),
                (
                    format!("{SPEC}#test.Echo.Watch"),
                    "test.Echo.Watch · echo.proto · server stream".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn given_no_methods_when_offered_then_only_none_is_offered() {
        assert_eq!(offered(&[]), vec![(NO_METHOD.to_owned(), NO_METHOD_LABEL.to_owned())]);
    }

    #[test]
    fn given_a_chosen_id_when_picked_then_its_method_is_written() {
        let methods = [
            choice("test.Echo.Ping", false, false),
            choice("test.Echo.Pong", false, false),
        ];
        let wanted = format!("{SPEC}#test.Echo.Pong");
        assert_eq!(
            picked(Some(&methods), &wanted),
            Some(choice("test.Echo.Pong", false, false))
        );
    }

    #[test]
    fn given_none_yet_when_picked_then_nothing_is_written() {
        let methods = [choice("test.Echo.Ping", false, false)];
        assert_eq!(picked(Some(&methods), NO_METHOD), None);
    }

    #[test]
    fn given_the_list_still_loading_when_picked_then_nothing_is_written() {
        assert_eq!(picked(None, &format!("{SPEC}#test.Echo.Ping")), None);
    }
}
