//! `preman/null@1`, Postman's Null: `null`, sent once as the run starts.

use std::borrow::Cow;

use preman_errors::PremanError;
use serde_json::Value;

use super::data::{Constant, NO_PORTS, value_port};
use crate::engine::WorkspaceView;
use crate::file::RawNode;
use crate::kind::{
    Behaviour, CompiledNode, Concurrency, FireRule, Glyph, KindDescriptor, NodeKind, PaletteGroup,
    Role, ValueShape, text,
};

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("preman/null@1"),
    title: text("Null"),
    group: PaletteGroup::Data,
    behaviour: Behaviour::Task,
    inputs: NO_PORTS,
    outputs: Cow::Borrowed(&[value_port("Null", ValueShape::Any)]),
    dynamic_ports: Cow::Borrowed(&[]),
    fields: Cow::Borrowed(&[]),
    feature: None,
    item_noun: None,
    summary_field: None,
    aliases: Cow::Borrowed(&[]),
    blurb: text("Outputs a null value"),
    glyph: Glyph::Null,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Plain,
    starts: None,
};

pub struct Null;

impl NodeKind for Null {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        _node: &RawNode,
        _ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        Ok(Box::new(Constant::of(&DESCRIPTOR, Value::Null)))
    }
}
