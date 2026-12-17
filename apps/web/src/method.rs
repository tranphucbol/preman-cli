//! The verb in the one colour the whole app agrees on: `ui/method.ts`, read by the sidebar and the
//! tab strip both.

use protocol::{CatalogNode, CatalogProtocol};

pub const GRPC_LABEL: &str = "gRPC";
/// What a Kafka producer shows where a request shows its verb.
pub const KAFKA_LABEL: &str = "PRODUCE";
/// What a Kafka consumer shows there.
pub const KAFKA_READ_LABEL: &str = "CONSUME";
pub const UNSUPPORTED_LABEL: &str = "n/a";
const UNKEYED_CLASS: &str = "text-ink-dim";

/// `methodClass`: exact keys, so `get` is an unkeyed verb as it is in TypeScript.
pub fn method_class(verb: Option<&str>) -> &'static str {
    match verb {
        Some("GET") => "text-method-get",
        Some("POST") => "text-method-post",
        Some("PUT") => "text-method-put",
        Some("PATCH") => "text-method-patch",
        Some("DELETE") => "text-method-delete",
        _ => UNKEYED_CLASS,
    }
}

/// What stands in a request's verb slot, and its colour.
pub enum Verb<'a> {
    Unsupported,
    Grpc,
    Http { label: &'a str, class: &'static str },
}

pub fn verb(node: &CatalogNode) -> Verb<'_> {
    match node.protocol {
        Some(CatalogProtocol::Grpc) => Verb::Grpc,
        Some(CatalogProtocol::Http) => {
            let label = node.label.as_deref();
            Verb::Http {
                label: label.unwrap_or_default(),
                class: method_class(label),
            }
        }
        Some(CatalogProtocol::Unsupported) | None => Verb::Unsupported,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_verbs_when_classed_then_only_the_five_exact_keys_are_coloured() {
        assert_eq!(method_class(Some("DELETE")), "text-method-delete");
        assert_eq!(method_class(Some("get")), UNKEYED_CLASS);
        assert_eq!(method_class(Some("OPTIONS")), UNKEYED_CLASS);
        assert_eq!(method_class(None), UNKEYED_CLASS);
    }
}
