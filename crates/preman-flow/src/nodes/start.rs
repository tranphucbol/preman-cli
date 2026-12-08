//! `ev/endpoint@3`, the flow's Start: one output per typed input, `output|<inputId>`, and
//! `success` with every input in one object. Values come from the run (`--scenario` row, then
//! `--input`), else from the node's own `data`.

use std::borrow::Cow;

use futures::future::LocalBoxFuture;
use preman_errors::PremanError;
use serde_json::{Map, Value};

use super::{config_entries, entry_str, list_ports};
use crate::engine::{Inputs, NodeCtx, NodeError, Ports, WorkspaceView};
use crate::file::RawNode;
use crate::kind::{
    Behaviour, CompiledNode, Concurrency, DynamicPorts, FieldKind, FieldSpec, FireRule, FlowPort,
    Glyph, KindDescriptor, NodeKind, PaletteGroup, PortRole, PortSide, PortSource, PortSpec, Role,
    ValueShape, text,
};
use crate::wire::Level;

const INPUTS: &str = "inputs";
const OUTPUT_PREFIX: &str = "output|";
const ALL: &str = "success";
const DATA: &str = "data";
const KEY: &str = "key";

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("ev/endpoint@3"),
    title: text("Start"),
    group: PaletteGroup::Data,
    behaviour: Behaviour::Task,
    inputs: Cow::Borrowed(&[]),
    outputs: Cow::Borrowed(&[PortSpec {
        id: text(ALL),
        label: text("All inputs"),
        role: PortRole::Data,
        required: false,
        shape: ValueShape::Object,
    }]),
    dynamic_ports: Cow::Borrowed(&[DynamicPorts {
        side: PortSide::Output,
        prefix: text(OUTPUT_PREFIX),
        shape: ValueShape::Any,
        source: PortSource::ConfigList {
            list: text(INPUTS),
            label: text(KEY),
        },
        modes: None,
    }]),
    fields: Cow::Borrowed(&[FieldSpec {
        key: text(INPUTS),
        label: text("Inputs"),
        kind: FieldKind::KeyValues,
        required: false,
        help: Some(text(
            "What the flow takes; a scenario or --input gives each a value.",
        )),
    }]),
    feature: None,
    item_noun: None,
    summary_field: None,
    aliases: Cow::Borrowed(&[]),
    blurb: text("The flow's inputs"),
    glyph: Glyph::Group,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Plain,
    starts: None,
};

pub struct Start;

struct StartNode {
    ports: Ports,
    /// `(port, key)` per input, in the file's order.
    inputs: Vec<(String, String)>,
    defaults: Map<String, Value>,
}

impl NodeKind for Start {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        node: &RawNode,
        _ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        let mut ports = Ports::of(&DESCRIPTOR);
        ports.outputs.extend(list_ports(
            node,
            INPUTS,
            OUTPUT_PREFIX,
            KEY,
            PortRole::Data,
            |_| false,
        ));
        let inputs = config_entries(node, INPUTS)
            .map(|entry| {
                let id = entry_str(entry, "id").unwrap_or_default();
                let key = entry_str(entry, KEY).unwrap_or(id);
                (format!("{OUTPUT_PREFIX}{id}"), key.to_owned())
            })
            .collect();
        // Postman leaves `data` as the values typed into the node; a map of key to value is the
        // only shape the samples show.
        let defaults = node
            .config()
            .get(DATA)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        Ok(Box::new(StartNode {
            ports,
            inputs,
            defaults,
        }))
    }
}

impl CompiledNode for StartNode {
    fn ports(&self) -> Ports {
        self.ports.clone()
    }

    fn flow_inputs(&self) -> Vec<FlowPort> {
        self.inputs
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
        _inputs: Inputs,
    ) -> LocalBoxFuture<'a, Result<(), NodeError>> {
        Box::pin(async move {
            let mut all = Map::new();
            for (port, key) in &self.inputs {
                let value = ctx.run_inputs().get(key).or_else(|| self.defaults.get(key));
                let Some(value) = value else {
                    ctx.note(Level::Warn, format!("input \"{key}\" has no value"), None);
                    continue;
                };
                all.insert(key.clone(), value.clone());
                ctx.emit(port, value.clone());
            }
            ctx.emit(ALL, Value::Object(all));
            Ok(())
        })
    }
}
