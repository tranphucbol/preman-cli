//! `preman/validate@1`: the packet on `data` checked against a JSON Schema. Valid data leaves on
//! `pass`; invalid data leaves on `fail` with the errors in Ajv's shape, the one Postman's scripts
//! and docs show (`instancePath`, `schemaPath`, `keyword`, `params`, `message`). The port not
//! taken is skipped (record 108).

use std::borrow::Cow;

use futures::future::LocalBoxFuture;
use jsonschema::error::{TypeKind, ValidationErrorKind};
use jsonschema::{ValidationError, Validator};
use preman_errors::PremanError;
use serde_json::{Map, Value, json};

use super::script::DATA;
use crate::engine::{Inputs, NodeCtx, NodeError, Ports, WorkspaceView};
use crate::file::RawNode;
use crate::kind::{
    Behaviour, CompiledNode, Concurrency, FieldKind, FieldSpec, FireRule, Glyph, KindDescriptor,
    NodeKind, PaletteGroup, PortRole, PortSpec, Role, ValueShape, text,
};

const SCHEMA: &str = "schema";
const PASS: &str = "pass";
const FAIL: &str = "fail";
const ERRORS: &str = "errors";
/// What [`schema_from_example`] writes as `$schema`.
const DRAFT_2020_12: &str = "https://json-schema.org/draft/2020-12/schema";

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("preman/validate@1"),
    title: text("Validate"),
    group: PaletteGroup::Logic,
    behaviour: Behaviour::Task,
    inputs: Cow::Borrowed(&[PortSpec {
        id: text(DATA),
        label: text("Data"),
        role: PortRole::Data,
        required: true,
        shape: ValueShape::Any,
    }]),
    outputs: Cow::Borrowed(&[
        PortSpec {
            id: text(PASS),
            label: text("Pass"),
            role: PortRole::Data,
            required: false,
            shape: ValueShape::Any,
        },
        PortSpec {
            id: text(FAIL),
            label: text("Fail"),
            role: PortRole::Data,
            required: false,
            shape: ValueShape::Object,
        },
    ]),
    dynamic_ports: Cow::Borrowed(&[]),
    fields: Cow::Borrowed(&[FieldSpec {
        key: text(SCHEMA),
        label: text("Schema"),
        kind: FieldKind::Schema,
        required: true,
        help: Some(text(
            "A JSON Schema, drafts 4 to 2020-12. $ref reaches only this schema.",
        )),
    }]),
    feature: None,
    item_noun: None,
    summary_field: Some(text(SCHEMA)),
    aliases: Cow::Borrowed(&[]),
    blurb: text("Check data against a schema"),
    glyph: Glyph::Braces,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Router,
    starts: None,
};

pub struct Validate;

struct ValidateNode {
    validator: Validator,
}

impl NodeKind for Validate {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        node: &RawNode,
        _ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        let schema = match node.config().get(SCHEMA) {
            // A schema typed as text into a plain field is still a schema.
            Some(Value::String(source)) => serde_json::from_str(source)
                .map_err(|error| PremanError::new(format!("the schema is not JSON: {error}")))?,
            Some(schema) => schema.clone(),
            None => Value::Null,
        };
        let validator = jsonschema::validator_for(&schema)
            .map_err(|error| PremanError::new(format!("the schema is not valid: {error}")))?;
        Ok(Box::new(ValidateNode { validator }))
    }
}

impl CompiledNode for ValidateNode {
    fn ports(&self) -> Ports {
        Ports::of(&DESCRIPTOR)
    }

    fn fire<'a>(
        &'a self,
        ctx: &'a NodeCtx,
        inputs: Inputs,
    ) -> LocalBoxFuture<'a, Result<(), NodeError>> {
        Box::pin(async move {
            let data = inputs.get(DATA).cloned().unwrap_or(Value::Null);
            let errors: Vec<Value> = self.validator.iter_errors(&data).map(|e| ajv(&e)).collect();
            if errors.is_empty() {
                ctx.emit(PASS, data);
            } else {
                ctx.emit(FAIL, json!({ DATA: data, ERRORS: errors }));
            }
            Ok(())
        })
    }
}

/// One error the way Ajv reports it.
fn ajv(error: &ValidationError<'_>) -> Value {
    json!({
        "instancePath": error.instance_path().as_str(),
        "schemaPath": format!("#{}", error.schema_path().as_str()),
        "keyword": error.kind().keyword(),
        "params": params(error.kind()),
        "message": error.to_string(),
    })
}

/// Ajv's `params` for the keywords it names; `{}` for the rest.
fn params(kind: &ValidationErrorKind) -> Value {
    match kind {
        ValidationErrorKind::Required { property } => json!({ "missingProperty": property }),
        ValidationErrorKind::Type { kind } => json!({ "type": type_names(kind) }),
        ValidationErrorKind::AdditionalProperties { unexpected } => match unexpected.as_slice() {
            [one] => json!({ "additionalProperty": one }),
            many => json!({ "additionalProperties": many }),
        },
        ValidationErrorKind::Enum { options } => json!({ "allowedValues": options.as_ref() }),
        ValidationErrorKind::Constant { expected_value } => {
            json!({ "allowedValue": expected_value.as_ref() })
        }
        ValidationErrorKind::Pattern { pattern } => json!({ "pattern": pattern }),
        ValidationErrorKind::Format { format } => json!({ "format": format }),
        ValidationErrorKind::Minimum { limit }
        | ValidationErrorKind::Maximum { limit }
        | ValidationErrorKind::ExclusiveMinimum { limit }
        | ValidationErrorKind::ExclusiveMaximum { limit } => json!({ "limit": limit }),
        ValidationErrorKind::MinLength { limit }
        | ValidationErrorKind::MaxLength { limit }
        | ValidationErrorKind::MinItems { limit }
        | ValidationErrorKind::MaxItems { limit }
        | ValidationErrorKind::MinProperties { limit }
        | ValidationErrorKind::MaxProperties { limit } => json!({ "limit": limit }),
        ValidationErrorKind::MultipleOf { multiple_of } => json!({ "multipleOf": multiple_of }),
        _ => Value::Object(Map::new()),
    }
}

fn type_names(kind: &TypeKind) -> String {
    match kind {
        TypeKind::Single(one) => one.to_string(),
        TypeKind::Multiple(set) => set
            .iter()
            .map(|one| one.to_string())
            .collect::<Vec<_>>()
            .join(","),
    }
}

/// A draft 2020-12 schema the example satisfies: each value's type, an object's keys all
/// required, and an array's items shaped like its first element.
pub fn schema_from_example(example: &Value) -> Value {
    let mut schema = shape_of(example);
    if let Value::Object(fields) = &mut schema {
        let mut with_draft = Map::new();
        with_draft.insert("$schema".to_owned(), Value::from(DRAFT_2020_12));
        with_draft.extend(std::mem::take(fields));
        *fields = with_draft;
    }
    schema
}

fn shape_of(value: &Value) -> Value {
    match value {
        Value::Null => json!({ "type": "null" }),
        Value::Bool(_) => json!({ "type": "boolean" }),
        Value::Number(number) if number.is_i64() || number.is_u64() => {
            json!({ "type": "integer" })
        }
        Value::Number(_) => json!({ "type": "number" }),
        Value::String(_) => json!({ "type": "string" }),
        Value::Array(items) => match items.first() {
            Some(first) => json!({ "type": "array", "items": shape_of(first) }),
            None => json!({ "type": "array" }),
        },
        Value::Object(fields) => {
            let properties: Map<String, Value> = fields
                .iter()
                .map(|(key, value)| (key.clone(), shape_of(value)))
                .collect();
            let required: Vec<&String> = fields.keys().collect();
            json!({ "type": "object", "properties": properties, "required": required })
        }
    }
}
