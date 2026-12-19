//! Port of `schemas.ts`: the zod schemas as `preman_yaml::check` trees, field for field and in
//! the same order, because zod reports issues in shape order (ADR-013).

use preman_yaml::check::{
    Default::{EmptyArray, Str as DefaultStr},
    Field,
    Schema::{self, Array, Bool, Enum, Literal, Null, Num, Object, Record, Str, Union, Unknown},
    default, field, optional,
};

pub static RESOURCES_FILE: Schema = Object(&[
    optional("workspace", Object(&[optional("id", Str)])),
    optional(
        "localResources",
        Object(&[
            optional("specs", Array(&Str)),
            optional("collections", Array(&Str)),
            optional("environments", Array(&Str)),
        ]),
    ),
]);

pub static PREMAN_CONFIG: Schema = Object(&[
    optional(
        "tls",
        Object(&[
            optional("extraCaCerts", Str),
            optional("clientCert", Str),
            optional("clientKey", Str),
            optional("clientPassphrase", Str),
            optional("insecure", Bool),
        ]),
    ),
    optional("safeEval", Bool),
    optional("protos", Object(&[optional("includeDirs", Array(&Str))])),
    // preman's own, not zod's: the flow settings a workspace and each of its flows keep (record 115).
    optional(
        "flows",
        Object(&[
            optional("scriptsModifyEnvVars", Bool),
            optional(
                "files",
                Record(&Object(&[optional("scriptsModifyEnvVars", Bool)])),
            ),
        ]),
    ),
]);

static SCRIPT: Schema = Object(&[
    field("type", Str),
    optional("language", Str),
    optional("code", Str),
]);

static AUTH_CREDENTIAL_ROW: Schema = Object(&[field("key", Str), field("value", Unknown)]);

static AUTH_FIELDS: &[Field] = &[
    field("type", Str),
    optional(
        "credentials",
        Union(&[Record(&Unknown), Array(&AUTH_CREDENTIAL_ROW)]),
    ),
];

static SCALAR: Schema = Union(&[Str, Num, Bool, Null]);

static COLLECTION_VARIABLE: Schema = Object(&[
    field("key", Str),
    optional("value", Unknown),
    optional("enabled", Bool),
    optional("disabled", Bool),
]);

pub static GROUP_DEFINITION: Schema = Object(&[
    optional("$kind", Str),
    optional("name", Str),
    optional("description", Str),
    optional("order", Num),
    optional("scripts", Array(&SCRIPT)),
    optional("auth", Object(AUTH_FIELDS)),
    optional("variables", Array(&COLLECTION_VARIABLE)),
]);

static KEY_VALUE_ROW: Schema = Object(&[
    field("key", Str),
    optional("value", Union(&[Str, Num, Bool, Null])),
    optional("disabled", Bool),
]);

/// `keyValueSourceSchema`, `scriptSchema` arrays and `authSchema`, written where a field holds
/// them: a schema tree is built of `static` borrows, so a shared node cannot be returned by value.
macro_rules! key_value_source {
    () => {
        Union(&[Record(&SCALAR), Array(&KEY_VALUE_ROW)])
    };
}

pub static GRPC_REQUEST: Schema = Object(&[
    field("$kind", Literal("grpc-request")),
    field("name", Str),
    default("url", Str, DefaultStr("")),
    field("methodPath", Str),
    optional("methodDescriptor", Str),
    optional("message", Object(&[optional("content", Str)])),
    optional("metadata", key_value_source!()),
    optional("auth", Object(AUTH_FIELDS)),
    optional("settings", Record(&Unknown)),
    optional(
        "schema",
        Object(&[optional("source", Str), optional("location", Str)]),
    ),
    optional("scripts", Array(&SCRIPT)),
    optional("order", Num),
]);

static FORM_DATA_ENTRY: Schema = Object(&[
    field("key", Str),
    default("type", Enum(&["text", "file"]), DefaultStr("text")),
    optional("value", Union(&[Str, Num, Bool, Null])),
    optional("src", Str),
    optional("contentType", Str),
    optional("disabled", Bool),
]);

/// A `body.content` row is a urlencoded field or a formdata part (record 103). Unlike
/// `FORM_DATA_ENTRY` it gives `type` no default, so a urlencoded field never gains one, and a
/// file part's `src` may name several files.
static BODY_CONTENT_ROW: Schema = Object(&[
    field("key", Str),
    optional("type", Str),
    optional("value", Union(&[Str, Num, Bool, Null])),
    optional("src", Union(&[Str, Array(&Str)])),
    optional("contentType", Str),
    optional("disabled", Bool),
]);

pub static HTTP_REQUEST: Schema = Object(&[
    field("$kind", Literal("http-request")),
    optional("name", Str),
    optional("description", Str),
    field("url", Str),
    default("method", Str, DefaultStr("GET")),
    optional("headers", key_value_source!()),
    optional("queryParams", key_value_source!()),
    optional(
        "body",
        Object(&[
            optional("type", Str),
            optional(
                "content",
                Union(&[Str, Record(&SCALAR), Array(&BODY_CONTENT_ROW)]),
            ),
            optional("formdata", Array(&FORM_DATA_ENTRY)),
            optional("urlencoded", key_value_source!()),
            optional("file", Object(&[field("src", Str)])),
            optional(
                "graphql",
                Object(&[field("query", Str), optional("variables", Str)]),
            ),
        ]),
    ),
    optional("auth", Object(AUTH_FIELDS)),
    optional("settings", Record(&Unknown)),
    optional("scripts", Array(&SCRIPT)),
    optional("order", Num),
]);

/// A `kafka-message` key or value, as Postman writes it.
static KAFKA_CONTENT: &[Field] = &[
    optional("contentType", Enum(&["text", "json", "hex", "base64"])),
    field("content", Str),
];

/// preman's own encoding for a key or value Postman cannot express (record 124): a protobuf
/// message type from a `.proto`, or Avro through the request's schema registry.
static PREMAN_CODEC: &[Field] = &[
    field("format", Enum(&["protobuf", "avro"])),
    optional("proto", Str),
    optional("message", Str),
    optional("subject", Str),
    optional("schemaId", Num),
];

static KAFKA_MESSAGE: Schema = Object(&[
    optional("$kind", Literal("kafka-message")),
    optional("id", Str),
    optional("name", Str),
    field("topic", Str),
    optional("key", Object(KAFKA_CONTENT)),
    optional("value", Object(KAFKA_CONTENT)),
    optional("headers", Array(&KEY_VALUE_ROW)),
    optional("partition", Num),
    optional("timestamp", Num),
    optional("schema", Record(&Unknown)),
    // preman's only addition to Postman's kafka-message; Postman rejects a file that has it.
    optional(
        "preman",
        Object(&[
            optional("key", Object(PREMAN_CODEC)),
            optional("value", Object(PREMAN_CODEC)),
        ]),
    ),
]);

/// How a consumer reads a key or value back when the bytes alone do not say (record 124).
static PREMAN_READ_CODEC: &[Field] = &[
    field(
        "format",
        Enum(&["text", "json", "hex", "base64", "protobuf", "avro"]),
    ),
    optional("proto", Str),
    optional("message", Str),
];

static KAFKA_TOPIC: Schema = Object(&[
    field("name", Str),
    optional("disabled", Bool),
    optional("description", Str),
    optional("schema", Record(&Unknown)),
    optional("partitions", Array(&Num)),
    optional("startOffset", Str),
    optional("endOffset", Str),
]);

/// Postman 12's `kafka-request`, field for field (record 124).
pub static KAFKA_REQUEST: Schema = Object(&[
    field("$kind", Literal("kafka-request")),
    optional("id", Str),
    field("name", Str),
    optional("description", Str),
    optional("url", Array(&Str)),
    field("mode", Enum(&["producer", "consumer"])),
    optional("acknowledgements", Enum(&["none", "leader", "all"])),
    optional("auth", Object(AUTH_FIELDS)),
    optional(
        "settings",
        Object(&[
            optional("secureConnection", Bool),
            optional("strictSSL", Bool),
            optional(
                "compression",
                Enum(&["none", "gzip", "snappy", "lz4", "zstd"]),
            ),
        ]),
    ),
    optional(
        "schema",
        Object(&[optional("source", Str), optional("url", Str)]),
    ),
    optional("messages", Array(&KAFKA_MESSAGE)),
    optional("topics", Array(&KAFKA_TOPIC)),
    optional(
        "startPosition",
        Object(&[
            field("type", Enum(&["beginning", "end", "timestamp"])),
            optional("timestamp", Num),
        ]),
    ),
    optional(
        "stopAfter",
        Object(&[
            optional("maxRecords", Num),
            optional("maxDurationMs", Num),
            optional("idleMs", Num),
            optional(
                "endPosition",
                Object(&[field("type", Str), optional("timestamp", Num)]),
            ),
        ]),
    ),
    optional("scripts", Array(&SCRIPT)),
    optional("order", Num),
    // preman's addition to a consumer, where Postman has no field: start at the run's start, a
    // filter, read until the time is up, and how a key or value reads back. Postman rejects a
    // file that has it.
    optional(
        "preman",
        Object(&[
            optional("startPosition", Enum(&["run-start"])),
            optional(
                "filter",
                Object(&[optional("key", Str), optional("valueContains", Str)]),
            ),
            optional("stopAfter", Enum(&["never"])),
            optional("key", Object(PREMAN_READ_CODEC)),
            optional("value", Object(PREMAN_READ_CODEC)),
        ]),
    ),
]);

/// preman's own `sql-request` (record 131). Postman 12 has a `data-request`, but its strict
/// schema has no scripts and pastes `{{vars}}` into the SQL as text, so preman keeps its own kind
/// and uses Postman's setting names where they mean the same.
pub static SQL_REQUEST: Schema = Object(&[
    field("$kind", Literal("sql-request")),
    optional("id", Str),
    field("name", Str),
    optional("description", Str),
    field("connection", Str),
    default("query", Str, DefaultStr("")),
    optional(
        "settings",
        Object(&[
            optional("rowLimit", Num),
            optional("queryTimeoutMs", Num),
            optional("mutationsEnabled", Bool),
            optional("schema", Str),
        ]),
    ),
    optional("scripts", Array(&SCRIPT)),
    optional("order", Num),
]);

/// `.postman/connections.yaml`: the databases a workspace's SQL requests name (record 131).
pub static CONNECTIONS_FILE: Schema = Record(&Object(&[field("url", Str), optional("label", Str)]));

/// Postman's v3 `http-example` file (plan mock-server, decision 2). `request` is what the
/// example was saved from; `response` is what a mock answers. `statusCode` is the one field a
/// mock cannot do without.
pub static HTTP_EXAMPLE: Schema = Object(&[
    field("$kind", Literal("http-example")),
    optional("name", Str),
    optional("description", Str),
    optional(
        "request",
        Object(&[
            optional("method", Str),
            optional("url", Str),
            optional("headers", key_value_source!()),
            optional("queryParams", key_value_source!()),
            optional("body", Record(&Unknown)),
        ]),
    ),
    field(
        "response",
        Object(&[
            field("statusCode", Num),
            optional("statusText", Str),
            optional("headers", key_value_source!()),
            optional(
                "body",
                Object(&[optional("type", Str), optional("content", Unknown)]),
            ),
        ]),
    ),
    optional("order", Num),
]);

pub static OTHER_REQUEST: Schema = Object(&[
    field("$kind", Str),
    optional("name", Str),
    optional("order", Num),
]);

static ENVIRONMENT_VALUE: Schema = Object(&[
    field("key", Str),
    optional("value", Union(&[Str, Num, Bool, Null])),
    optional("enabled", Bool),
    optional("type", Str),
]);

pub static ENVIRONMENT: Schema = Object(&[
    optional("name", Str),
    default("values", Array(&ENVIRONMENT_VALUE), EmptyArray),
]);
