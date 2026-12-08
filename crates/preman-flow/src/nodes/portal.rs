//! `portal/in@1`: a named pass-through. Postman uses portals to carry a wire across the canvas;
//! the samples only show `config.value` as the portal's name, so preman passes the packet on
//! unchanged and keeps the name as the node's title.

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

const IN: &str = "in";
const OUT: &str = "out";
const NAME: &str = "value";

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("portal/in@1"),
    title: text("Portal"),
    group: PaletteGroup::Logic,
    behaviour: Behaviour::Task,
    inputs: Cow::Borrowed(&[PortSpec {
        id: text(IN),
        label: text("In"),
        role: PortRole::Data,
        required: true,
        shape: ValueShape::Any,
    }]),
    outputs: Cow::Borrowed(&[PortSpec {
        id: text(OUT),
        label: text("Out"),
        role: PortRole::Data,
        required: false,
        shape: ValueShape::Any,
    }]),
    dynamic_ports: Cow::Borrowed(&[]),
    fields: Cow::Borrowed(&[FieldSpec {
        key: text(NAME),
        label: text("Name"),
        kind: FieldKind::Text,
        required: false,
        help: None,
    }]),
    feature: None,
    item_noun: None,
    summary_field: Some(text(NAME)),
    aliases: Cow::Borrowed(&[]),
    blurb: text("Carry a wire across the canvas"),
    glyph: Glyph::Group,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Plain,
    starts: None,
};

pub struct In;

struct PortalNode {
    name: Option<String>,
}

impl NodeKind for In {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        node: &RawNode,
        _ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        let name = node
            .config()
            .get(NAME)
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .map(str::to_owned);
        Ok(Box::new(PortalNode { name }))
    }
}

impl CompiledNode for PortalNode {
    fn ports(&self) -> Ports {
        Ports::of(&DESCRIPTOR)
    }

    fn name(&self) -> Option<String> {
        self.name.clone()
    }

    fn fire<'a>(
        &'a self,
        ctx: &'a NodeCtx,
        inputs: Inputs,
    ) -> LocalBoxFuture<'a, Result<(), NodeError>> {
        Box::pin(async move {
            ctx.emit(OUT, inputs.get(IN).cloned().unwrap_or(Value::Null));
            Ok(())
        })
    }
}
