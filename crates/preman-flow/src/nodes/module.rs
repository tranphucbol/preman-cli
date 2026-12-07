//! `system/module@1`: another flow, run inside this one. Its ports are the nested flow's: one
//! input per Start input (`inputs|<id>`), one output per Output entry (`outputs|<id>`), and
//! `success` with every output in one object. Postman also writes the ports into
//! `config.ports`; preman reads them from the nested flow, which cannot go stale, and leaves the
//! config as written.

use std::borrow::Cow;
use std::sync::Arc;

use futures::future::LocalBoxFuture;
use indexmap::IndexMap;
use preman_errors::PremanError;
use serde_json::{Map, Value};

use crate::engine::{Compiled, Inputs, NodeCtx, NodeError, PortDef, Ports, WorkspaceView};
use crate::file::RawNode;
use crate::kind::{
    Behaviour, CompiledNode, Concurrency, DynamicPorts, FieldKind, FieldSpec, FireRule, FlowPort,
    Glyph, KindDescriptor, NodeKind, PaletteGroup, PortRole, PortSide, PortSource, PortSpec, Role,
    ValueShape, text,
};

const FLOW_ID: &str = "flowId";
const INPUT_PREFIX: &str = "inputs|";
const OUTPUT_PREFIX: &str = "outputs|";
const ALL: &str = "success";

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("system/module@1"),
    title: text("Module"),
    group: PaletteGroup::Logic,
    behaviour: Behaviour::Task,
    inputs: Cow::Borrowed(&[]),
    outputs: Cow::Borrowed(&[PortSpec {
        id: text(ALL),
        label: text("All outputs"),
        role: PortRole::Data,
        required: false,
        shape: ValueShape::Object,
    }]),
    dynamic_ports: Cow::Borrowed(&[
        DynamicPorts {
            side: PortSide::Input,
            prefix: text(INPUT_PREFIX),
            shape: ValueShape::Any,
            source: PortSource::ReferencedFlow {
                field: text(FLOW_ID),
            },
            modes: None,
        },
        DynamicPorts {
            side: PortSide::Output,
            prefix: text(OUTPUT_PREFIX),
            shape: ValueShape::Any,
            source: PortSource::ReferencedFlow {
                field: text(FLOW_ID),
            },
            modes: None,
        },
    ]),
    fields: Cow::Borrowed(&[FieldSpec {
        key: text(FLOW_ID),
        label: text("Flow"),
        kind: FieldKind::FlowRef,
        required: true,
        help: Some(text(
            "Postman writes an absolute path; preman also finds the file by name under postman/flows.",
        )),
    }]),
    feature: None,
    item_noun: None,
    summary_field: Some(text(FLOW_ID)),
    aliases: Cow::Borrowed(&[]),
    blurb: text("Run another flow"),
    glyph: Glyph::Group,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Plain,
    starts: None,
};

pub struct Module;

struct ModuleNode {
    ports: Ports,
    flow: Arc<Compiled>,
    inputs: Vec<FlowPort>,
    outputs: Vec<FlowPort>,
}

impl NodeKind for Module {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        node: &RawNode,
        ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        let flow_id = node
            .config()
            .get(FLOW_ID)
            .and_then(Value::as_str)
            .unwrap_or_default();
        let path = ws.resolve_flow(flow_id)?;
        let flow = ws.compile_flow(&path)?;
        let collect = |side: fn(&dyn CompiledNode) -> Vec<FlowPort>| -> Vec<FlowPort> {
            flow.nodes
                .iter()
                .filter_map(|entry| entry.node.as_deref())
                .flat_map(side)
                .collect()
        };
        let inputs = collect(|node| node.flow_inputs());
        let outputs = collect(|node| node.flow_outputs());
        let mut ports = Ports::of(&DESCRIPTOR);
        for port in &inputs {
            // A nested input with no value would leave the nested Start silent; a module waits
            // for each only when something is connected (the lint does not require it).
            ports.inputs.push(PortDef::new(
                format!("{INPUT_PREFIX}{}", port.id),
                port.key.clone(),
                PortRole::Data,
                false,
            ));
        }
        for port in &outputs {
            ports.outputs.push(PortDef::new(
                format!("{OUTPUT_PREFIX}{}", port.id),
                port.key.clone(),
                PortRole::Data,
                false,
            ));
        }
        Ok(Box::new(ModuleNode {
            ports,
            flow,
            inputs,
            outputs,
        }))
    }
}

impl CompiledNode for ModuleNode {
    fn ports(&self) -> Ports {
        self.ports.clone()
    }

    fn name(&self) -> Option<String> {
        Some(self.flow.name.clone())
    }

    fn fire<'a>(
        &'a self,
        ctx: &'a NodeCtx,
        inputs: Inputs,
    ) -> LocalBoxFuture<'a, Result<(), NodeError>> {
        Box::pin(async move {
            // The run's own inputs reach the nested Start too, under what its ports bring: a
            // nested flow that needs `base_url` gets the outer run's without a wire for it.
            let mut values = ctx.run_inputs().clone();
            for port in &self.inputs {
                if let Some(value) = inputs.get(&format!("{INPUT_PREFIX}{}", port.id)) {
                    values.insert(port.key.clone(), value.clone());
                }
            }
            let outputs: IndexMap<String, Value> = ctx.run_flow(&self.flow, values).await?;
            for port in &self.outputs {
                if let Some(value) = outputs.get(&port.key) {
                    ctx.emit(&format!("{OUTPUT_PREFIX}{}", port.id), value.clone());
                }
            }
            let all: Map<String, Value> = outputs.into_iter().collect();
            ctx.emit(ALL, Value::Object(all));
            Ok(())
        })
    }
}
