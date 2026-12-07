//! `TYPE_STRING`, Postman's String: a text of its own, sent once as the run starts. Postman
//! writes it `{"value": "901"}` and names its output `value`.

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
    type_id: text("TYPE_STRING"),
    title: text("String"),
    group: PaletteGroup::Data,
    behaviour: Behaviour::Task,
    inputs: NO_PORTS,
    outputs: Cow::Borrowed(&[value_port("Text", ValueShape::Text)]),
    dynamic_ports: Cow::Borrowed(&[]),
    fields: Cow::Borrowed(&[FieldSpec {
        key: text(VALUE),
        label: text("Text"),
        kind: FieldKind::Text,
        required: false,
        help: None,
    }]),
    feature: None,
    item_noun: None,
    summary_field: Some(text(VALUE)),
    aliases: Cow::Borrowed(&[]),
    blurb: text("Outputs a string of text"),
    glyph: Glyph::Text,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Plain,
    starts: None,
};

pub struct Text;

impl NodeKind for Text {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        node: &RawNode,
        _ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        let value = match node.config().get(VALUE) {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(text)) => text.clone(),
            Some(other) => other.to_string(),
        };
        Ok(Box::new(Constant::of(&DESCRIPTOR, Value::String(value))))
    }
}
