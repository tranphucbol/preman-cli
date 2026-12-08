//! `preman/list@1`, Postman's List: an ordered list of its entries, each its own value or read
//! from a wired packet, as a request variable is. It fires once all wired entries have a packet
//! of the same pass; with none wired, once as the run starts.
use std::borrow::Cow;

use futures::future::LocalBoxFuture;
use preman_errors::PremanError;
use serde_json::Value;

use super::data::{NO_PORTS, VALUE, value_port};
use super::vars::{self, Variables};
use crate::engine::{Inputs, NodeCtx, NodeError, Ports, WorkspaceView};
use crate::file::RawNode;
use crate::kind::{
    Behaviour, CompiledNode, Concurrency, DynamicPorts, FieldKind, FieldSpec, FireRule, Glyph,
    KindDescriptor, NodeKind, PaletteGroup, PortSide, PortSource, Role, ValueShape, text,
};

const ENTRIES: &str = "items";
const PREFIX: &str = "items|";

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("preman/list@1"),
    title: text("List"),
    group: PaletteGroup::Data,
    behaviour: Behaviour::Task,
    inputs: NO_PORTS,
    outputs: Cow::Borrowed(&[value_port("List", ValueShape::List)]),
    dynamic_ports: Cow::Borrowed(&[DynamicPorts {
        side: PortSide::Input,
        prefix: text(PREFIX),
        shape: ValueShape::Any,
        source: PortSource::ConfigList {
            list: text(ENTRIES),
            label: text("key"),
        },
        modes: Some(vars::MODES),
    }]),
    fields: Cow::Borrowed(&[FieldSpec {
        key: text(ENTRIES),
        label: text("Items"),
        kind: FieldKind::KeyValues,
        required: false,
        help: Some(text(
            "Each item holds a value or reads a wired packet; the list keeps their order.",
        )),
    }]),
    feature: None,
    item_noun: None,
    summary_field: Some(text(ENTRIES)),
    aliases: Cow::Borrowed(&[]),
    blurb: text("Outputs an ordered list of data"),
    glyph: Glyph::Brackets,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Plain,
    starts: None,
};

pub struct List;

struct ListNode {
    ports: Ports,
    entries: Variables,
}

impl NodeKind for List {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        node: &RawNode,
        ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        let mut ports = Ports::of(&DESCRIPTOR);
        let (entry_ports, entries) = Variables::compile(node, ws, ENTRIES, PREFIX, "item")?;
        ports.inputs.extend(entry_ports);
        Ok(Box::new(ListNode { ports, entries }))
    }
}

impl CompiledNode for ListNode {
    fn ports(&self) -> Ports {
        self.ports.clone()
    }

    fn fire<'a>(
        &'a self,
        ctx: &'a NodeCtx,
        inputs: Inputs,
    ) -> LocalBoxFuture<'a, Result<(), NodeError>> {
        Box::pin(async move {
            let entries = self.entries.resolve_entries(ctx, &inputs)?;
            ctx.emit(
                VALUE,
                Value::Array(entries.into_iter().map(|(_, value)| value).collect()),
            );
            Ok(())
        })
    }
}
