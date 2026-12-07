//! `preman/bool@1`, Postman's Bool: true or false, sent once as the run starts.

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
    type_id: text("preman/bool@1"),
    title: text("Bool"),
    group: PaletteGroup::Data,
    behaviour: Behaviour::Task,
    inputs: NO_PORTS,
    outputs: Cow::Borrowed(&[value_port("Bool", ValueShape::Any)]),
    dynamic_ports: Cow::Borrowed(&[]),
    fields: Cow::Borrowed(&[FieldSpec {
        key: text(VALUE),
        label: text("Value"),
        kind: FieldKind::Bool,
        required: false,
        help: None,
    }]),
    feature: None,
    item_noun: None,
    summary_field: Some(text(VALUE)),
    aliases: Cow::Borrowed(&[]),
    blurb: text("Outputs a true or false value"),
    glyph: Glyph::Toggle,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Plain,
    starts: None,
};

pub struct Bool;

impl NodeKind for Bool {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        node: &RawNode,
        _ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        let value = match node.config().get(VALUE) {
            None | Some(Value::Null) => false,
            Some(Value::Bool(value)) => *value,
            Some(Value::String(text)) if text == "true" || text == "false" => text == "true",
            Some(other) => {
                return Err(PremanError::new(format!(
                    "\"{VALUE}\" must be true or false, not {other}"
                )));
            }
        };
        Ok(Box::new(Constant::of(&DESCRIPTOR, Value::Bool(value))))
    }
}
