//! `preman/record@1`, Postman's Record: named data, one key per entry, each its own value or
//! read from a wired packet, as a request variable is. Keys are unique. It fires once all wired
//! entries have a packet of the same pass; with none wired, once as the run starts.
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

const ENTRIES: &str = "fields";
const PREFIX: &str = "fields|";

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("preman/record@1"),
    title: text("Record"),
    group: PaletteGroup::Data,
    behaviour: Behaviour::Task,
    inputs: NO_PORTS,
    outputs: Cow::Borrowed(&[value_port("Record", ValueShape::Object)]),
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
        label: text("Fields"),
        kind: FieldKind::KeyValues,
        required: false,
        help: Some(text(
            "Each key holds a value or reads a wired packet; keys are unique.",
        )),
    }]),
    feature: None,
    item_noun: None,
    summary_field: Some(text(ENTRIES)),
    aliases: Cow::Borrowed(&[]),
    blurb: text("Outputs named data"),
    glyph: Glyph::Parens,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Plain,
    starts: None,
};

pub struct Record;

struct RecordNode {
    ports: Ports,
    entries: Variables,
}

impl NodeKind for Record {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        node: &RawNode,
        ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        let mut ports = Ports::of(&DESCRIPTOR);
        let (entry_ports, entries) = Variables::compile(node, ws, ENTRIES, PREFIX, "field")?;
        ports.inputs.extend(entry_ports);
        let mut seen = std::collections::HashSet::new();
        if let Some(twice) = entries.keys().find(|key| !seen.insert(*key)) {
            return Err(PremanError::new(format!(
                "the key \"{twice}\" is used twice; a record's keys are unique"
            )));
        }
        Ok(Box::new(RecordNode { ports, entries }))
    }
}

impl CompiledNode for RecordNode {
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
            ctx.emit(VALUE, Value::Object(entries.into_iter().collect()));
            Ok(())
        })
    }
}
