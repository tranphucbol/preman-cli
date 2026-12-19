//! The verb in the one colour the whole app agrees on: `ui/method.ts`, read by the sidebar and the
//! tab strip both.

use protocol::{CatalogNode, CatalogProtocol, RequestKind};

use crate::icons;

pub const GRPC_LABEL: &str = "gRPC";
pub const GRPC_CLASS: &str = "text-method-grpc";
/// A new HTTP request is a GET, so where a kind is picked HTTP wears GET's colour.
const NEW_HTTP_VERB: &str = "GET";
/// What a Kafka producer and a consumer show where a request shows its verb.
pub const PRODUCE_LABEL: &str = "PRODUCE";
pub const CONSUME_LABEL: &str = "CONSUME";
pub const KAFKA_CLASS: &str = "text-method-kafka";
/// What a SQL request shows where a request shows its verb (record 131).
pub const SQL_LABEL: &str = "SQL";
pub const SQL_CLASS: &str = "text-method-sql";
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
        Some(PRODUCE_LABEL | CONSUME_LABEL) => KAFKA_CLASS,
        Some(SQL_LABEL) => SQL_CLASS,
        _ => UNKEYED_CLASS,
    }
}

/// A request kind's mark and colour where a kind is picked before there is a request: the
/// sidebar's Add request menu and the `+` form's Type. A flow card draws the same marks.
pub fn kind_glyph(kind: RequestKind) -> (&'static str, &'static str) {
    match kind {
        RequestKind::HttpRequest => (icons::HTTP_REQUEST, method_class(Some(NEW_HTTP_VERB))),
        RequestKind::GrpcRequest => (icons::GRPC_REQUEST, GRPC_CLASS),
        RequestKind::KafkaProducer | RequestKind::KafkaConsumer => (icons::KAFKA_REQUEST, KAFKA_CLASS),
        RequestKind::SqlRequest => (icons::SQL_REQUEST, SQL_CLASS),
    }
}

/// What stands in a request's verb slot, and its colour.
pub enum Verb<'a> {
    Unsupported,
    Grpc,
    Http {
        label: &'a str,
        class: &'static str,
    },
    /// `PRODUCE` or `CONSUME`; a file with neither mode reads as the producer Postman writes.
    Kafka {
        label: &'static str,
    },
    Sql,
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
        Some(CatalogProtocol::Kafka) => Verb::Kafka {
            label: if node.label.as_deref() == Some(CONSUME_LABEL) {
                CONSUME_LABEL
            } else {
                PRODUCE_LABEL
            },
        },
        Some(CatalogProtocol::Sql) => Verb::Sql,
        Some(CatalogProtocol::Unsupported) | None => Verb::Unsupported,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_verbs_when_classed_then_only_the_exact_keys_are_coloured() {
        assert_eq!(method_class(Some("DELETE")), "text-method-delete");
        assert_eq!(method_class(Some("get")), UNKEYED_CLASS);
        assert_eq!(method_class(Some("OPTIONS")), UNKEYED_CLASS);
        assert_eq!(method_class(None), UNKEYED_CLASS);
        assert_eq!(method_class(Some(CONSUME_LABEL)), KAFKA_CLASS);
        assert_eq!(method_class(Some(SQL_LABEL)), SQL_CLASS);
    }
}
