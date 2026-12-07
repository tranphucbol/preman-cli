//! `TYPE_NUMBER`, Postman's Number: a number of its own, sent once as the run starts. Postman
//! keeps it as text, `{"value": "1000"}`; an empty one is 0.

use std::borrow::Cow;

use preman_errors::PremanError;
use serde_json::Value;

use super::data::{Constant, NO_PORTS, VALUE, value_port};
use crate::engine::WorkspaceView;
use crate::file::RawNode;
use crate::kind::{
    Behaviour, CompiledNode, Concurrency, FieldKind, FieldSpec, FireRule, Glyph, KindDescriptor,
    NodeKind, PaletteGroup, Role, ValueShape, text,
};

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("TYPE_NUMBER"),
    title: text("Number"),
    group: PaletteGroup::Data,
    behaviour: Behaviour::Task,
    inputs: NO_PORTS,
    outputs: Cow::Borrowed(&[value_port("Number", ValueShape::Number)]),
    dynamic_ports: Cow::Borrowed(&[]),
    fields: Cow::Borrowed(&[FieldSpec {
        key: text(VALUE),
        label: text("Number"),
        kind: FieldKind::Number,
        required: false,
        help: None,
    }]),
    feature: None,
    item_noun: None,
    summary_field: Some(text(VALUE)),
    aliases: Cow::Borrowed(&[]),
    blurb: text("Outputs a numeric value"),
    glyph: Glyph::Hash,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Plain,
    starts: None,
};

pub struct Number;

impl NodeKind for Number {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        node: &RawNode,
        _ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        let value = match node.config().get(VALUE) {
            None | Some(Value::Null) => Value::from(0),
            Some(Value::Number(number)) => Value::Number(number.clone()),
            Some(Value::String(text)) if text.trim().is_empty() => Value::from(0),
            Some(Value::String(text)) => number(text.trim()).ok_or_else(|| {
                PremanError::new(format!("\"{VALUE}\" must be a number, not \"{text}\""))
            })?,
            Some(other) => {
                return Err(PremanError::new(format!(
                    "\"{VALUE}\" must be a number, not {other}"
                )));
            }
        };
        Ok(Box::new(Constant::of(&DESCRIPTOR, value)))
    }
}

/// A whole number stays whole: `1000`, not `1000.0`.
fn number(text: &str) -> Option<Value> {
    if let Ok(whole) = text.parse::<i64>() {
        return Some(Value::from(whole));
    }
    text.parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
        .map(Value::from)
}
