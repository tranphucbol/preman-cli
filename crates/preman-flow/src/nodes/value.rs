//! `value/reference@2`: a constant. Fires once at the start, or each time `@` gets a packet,
//! and sends its value out of `value`.

use std::borrow::Cow;

use futures::future::LocalBoxFuture;
use preman_errors::PremanError;
use serde_json::Value;

use crate::engine::{Inputs, NodeCtx, NodeError, Ports, WorkspaceView};
use crate::file::RawNode;
use crate::kind::{
    Behaviour, CompiledNode, Concurrency, FieldKind, FieldSpec, FireRule, Glyph, KindDescriptor,
    NodeKind, PaletteGroup, PortRole, PortSpec, Role, ValueShape, text,
};

const VALUE: &str = "value";
const TRIGGER: &str = "@";

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("value/reference@2"),
    title: text("Value"),
    group: PaletteGroup::Data,
    behaviour: Behaviour::Task,
    inputs: Cow::Borrowed(&[PortSpec {
        id: text(TRIGGER),
        label: text("Send again"),
        role: PortRole::Trigger,
        required: false,
        shape: ValueShape::Any,
    }]),
    outputs: Cow::Borrowed(&[PortSpec {
        id: text(VALUE),
        label: text("Value"),
        role: PortRole::Data,
        required: false,
        shape: ValueShape::Any,
    }]),
    dynamic_ports: Cow::Borrowed(&[]),
    fields: Cow::Borrowed(&[
        FieldSpec {
            key: text(VALUE),
            label: text("Value"),
            kind: FieldKind::Json,
            required: true,
            help: None,
        },
        FieldSpec {
            key: text("type"),
            label: text("Type"),
            kind: FieldKind::Text,
            required: false,
            help: Some(text("Postman's type name; kept as written.")),
        },
    ]),
    feature: None,
    item_noun: None,
    summary_field: Some(text(VALUE)),
    aliases: Cow::Borrowed(&[]),
    blurb: text("A value of its own"),
    glyph: Glyph::Group,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Plain,
};

pub struct Reference;

struct ValueNode {
    value: Value,
}

impl NodeKind for Reference {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        node: &RawNode,
        _ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        Ok(Box::new(ValueNode {
            value: node.config().get(VALUE).cloned().unwrap_or(Value::Null),
        }))
    }
}

impl CompiledNode for ValueNode {
    fn ports(&self) -> Ports {
        Ports::of(&DESCRIPTOR)
    }

    fn fire<'a>(
        &'a self,
        ctx: &'a NodeCtx,
        _inputs: Inputs,
    ) -> LocalBoxFuture<'a, Result<(), NodeError>> {
        Box::pin(async move {
            ctx.emit(VALUE, self.value.clone());
            Ok(())
        })
    }
}
