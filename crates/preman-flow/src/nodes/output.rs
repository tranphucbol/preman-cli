//! `ev/output@2`, the flow's result: one input per entry of `outputs`, `outputs|<id>`, kept
//! under the entry's key. `output/viewer@1` shows what reaches it in the run log and keeps
//! nothing.

use std::borrow::Cow;

use futures::future::LocalBoxFuture;
use preman_errors::PremanError;
use serde_json::Value;

use super::{as_text, config_entries, entry_str, list_ports};
use crate::engine::{Inputs, NodeCtx, NodeError, Ports, WorkspaceView};
use crate::file::RawNode;
use crate::kind::{
    Behaviour, CompiledNode, Concurrency, DynamicPorts, FieldKind, FieldSpec, FireRule, FlowPort,
    Glyph, KindDescriptor, NodeKind, PaletteGroup, PortRole, PortSide, PortSource, PortSpec, Role,
    ValueShape, text,
};
use crate::wire::{Level, Record};

const OUTPUTS: &str = "outputs";
const OUTPUT_PREFIX: &str = "outputs|";
const KEY: &str = "key";
const VIEWED: &str = "value";
/// The viewer's display mode: only the page reads it.
const DISPLAY: &str = "display";
const DISPLAY_AUTO: &str = "auto";

static OUTPUT: KindDescriptor = KindDescriptor {
    type_id: text("ev/output@2"),
    title: text("Output"),
    group: PaletteGroup::Output,
    behaviour: Behaviour::Sink,
    inputs: Cow::Borrowed(&[]),
    outputs: Cow::Borrowed(&[]),
    dynamic_ports: Cow::Borrowed(&[DynamicPorts {
        side: PortSide::Input,
        prefix: text(OUTPUT_PREFIX),
        shape: ValueShape::Any,
        source: PortSource::ConfigList {
            list: text(OUTPUTS),
            label: text(KEY),
        },
        modes: None,
    }]),
    fields: Cow::Borrowed(&[FieldSpec {
        key: text(OUTPUTS),
        label: text("Outputs"),
        kind: FieldKind::KeyValues,
        required: false,
        help: Some(text(
            "What the flow returns; a module node's outputs are these.",
        )),
    }]),
    feature: None,
    item_noun: None,
    summary_field: None,
    aliases: Cow::Borrowed(&[]),
    blurb: text("The flow's result"),
    glyph: Glyph::Group,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Plain,
    starts: None,
};

static VIEWER: KindDescriptor = KindDescriptor {
    type_id: text("output/viewer@1"),
    title: text("Viewer"),
    group: PaletteGroup::Output,
    behaviour: Behaviour::Sink,
    inputs: Cow::Borrowed(&[PortSpec {
        id: text(VIEWED),
        label: text("Value"),
        role: PortRole::Data,
        required: false,
        shape: ValueShape::Any,
    }]),
    outputs: Cow::Borrowed(&[]),
    dynamic_ports: Cow::Borrowed(&[]),
    fields: Cow::Borrowed(&[FieldSpec {
        key: text(DISPLAY),
        label: text("Show as"),
        kind: FieldKind::Choice {
            options: Cow::Borrowed(&[text(DISPLAY_AUTO), text("json"), text("text")]),
            labels: Cow::Borrowed(&[]),
        },
        required: false,
        help: Some(text(
            "How the canvas shows the value; the run log prints it the same either way.",
        )),
    }]),
    feature: None,
    item_noun: None,
    summary_field: None,
    aliases: Cow::Borrowed(&[]),
    blurb: text("Show what arrives"),
    glyph: Glyph::Group,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Plain,
    starts: None,
};

pub struct Output;
pub struct Viewer;

struct OutputNode {
    ports: Ports,
    /// `(port, key)` per output, in the file's order.
    keys: Vec<(String, String)>,
}

struct ViewerNode;

impl NodeKind for Output {
    fn descriptor(&self) -> &'static KindDescriptor {
        &OUTPUT
    }

    fn compile(
        &self,
        node: &RawNode,
        _ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        let mut ports = Ports::of(&OUTPUT);
        ports.inputs.extend(list_ports(
            node,
            OUTPUTS,
            OUTPUT_PREFIX,
            KEY,
            PortRole::Data,
            |_| false,
        ));
        let keys = config_entries(node, OUTPUTS)
            .map(|entry| {
                let id = entry_str(entry, "id").unwrap_or_default();
                (
                    format!("{OUTPUT_PREFIX}{id}"),
                    entry_str(entry, KEY).unwrap_or(id).to_owned(),
                )
            })
            .collect();
        Ok(Box::new(OutputNode { ports, keys }))
    }
}

impl CompiledNode for OutputNode {
    fn ports(&self) -> Ports {
        self.ports.clone()
    }

    fn is_output(&self) -> bool {
        true
    }

    fn flow_outputs(&self) -> Vec<FlowPort> {
        self.keys
            .iter()
            .map(|(port, key)| FlowPort {
                id: port.strip_prefix(OUTPUT_PREFIX).unwrap_or(port).to_owned(),
                key: key.clone(),
            })
            .collect()
    }

    fn fire<'a>(
        &'a self,
        ctx: &'a NodeCtx,
        inputs: Inputs,
    ) -> LocalBoxFuture<'a, Result<(), NodeError>> {
        Box::pin(async move {
            for (port, key) in &self.keys {
                if let Some(value) = inputs.get(port) {
                    ctx.set_output(key, value.clone());
                }
            }
            Ok(())
        })
    }
}

impl NodeKind for Viewer {
    fn descriptor(&self) -> &'static KindDescriptor {
        &VIEWER
    }

    fn compile(
        &self,
        _node: &RawNode,
        _ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        Ok(Box::new(ViewerNode))
    }
}

impl CompiledNode for ViewerNode {
    fn ports(&self) -> Ports {
        Ports::of(&VIEWER)
    }

    fn fire<'a>(
        &'a self,
        ctx: &'a NodeCtx,
        inputs: Inputs,
    ) -> LocalBoxFuture<'a, Result<(), NodeError>> {
        Box::pin(async move {
            let value = inputs.get(VIEWED).cloned().unwrap_or(Value::Null);
            let record = Record {
                title: VIEWER.title.to_string(),
                fields: Vec::new(),
                body: Some(ctx.packet_ref(value.clone())),
            };
            ctx.note(Level::Info, as_text(&value), Some(record));
            Ok(())
        })
    }
}
