//! `preman/for@1`: sends each element of a list on as a pass of its own (plan 035, decision 6).
//! The Collect that closes the loop waits for every pass.

use std::borrow::Cow;

use futures::future::LocalBoxFuture;
use preman_errors::PremanError;
use serde_json::Value;

use super::loops::{START_PORT, kind_of};
use crate::engine::{Inputs, NodeCtx, NodeError, Ports, WorkspaceView};
use crate::file::RawNode;
use crate::kind::{
    Behaviour, CompiledNode, Concurrency, FireRule, Glyph, KindDescriptor, NodeKind, PaletteGroup,
    PortRole, PortSpec, Role, ValueShape, text,
};

const LIST: &str = "list";
const ITEM: &str = "item";

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("preman/for@1"),
    title: text("For"),
    group: PaletteGroup::Looping,
    behaviour: Behaviour::Task,
    inputs: Cow::Borrowed(&[
        PortSpec {
            id: text(LIST),
            label: text("List"),
            role: PortRole::Data,
            required: true,
            shape: ValueShape::List,
        },
        START_PORT,
    ]),
    outputs: Cow::Borrowed(&[PortSpec {
        id: text(ITEM),
        label: text("Item"),
        role: PortRole::Data,
        required: false,
        shape: ValueShape::Any,
    }]),
    dynamic_ports: Cow::Borrowed(&[]),
    fields: Cow::Borrowed(&[]),
    feature: None,
    item_noun: None,
    summary_field: None,
    aliases: Cow::Borrowed(&[]),
    blurb: text("Run once for each item of a list"),
    glyph: Glyph::ListNumbers,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::LoopOpen,
    starts: None,
};

pub struct For;

struct ForNode;

impl NodeKind for For {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        _node: &RawNode,
        _ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        Ok(Box::new(ForNode))
    }
}

/// The list a packet holds: a JSON array, or text that reads as one.
fn list(value: &Value) -> Result<Vec<Value>, PremanError> {
    let parsed;
    let value = match value {
        Value::String(text) => match serde_json::from_str::<Value>(text) {
            Ok(found @ Value::Array(_)) => {
                parsed = found;
                &parsed
            }
            _ => value,
        },
        _ => value,
    };
    match value {
        Value::Array(items) => Ok(items.clone()),
        other => Err(PremanError::new(format!(
            "\"{LIST}\" must be a list, not {}",
            kind_of(other)
        ))),
    }
}

impl CompiledNode for ForNode {
    fn ports(&self) -> Ports {
        Ports::of(&DESCRIPTOR)
    }

    fn fire<'a>(
        &'a self,
        ctx: &'a NodeCtx,
        inputs: Inputs,
    ) -> LocalBoxFuture<'a, Result<(), NodeError>> {
        Box::pin(async move {
            let items =
                list(inputs.get(LIST).unwrap_or(&Value::Null)).map_err(NodeError::Failed)?;
            let frame = ctx.open_frame(items.len());
            for (index, item) in (0..).zip(items) {
                frame.item(index, ITEM, item);
            }
            Ok(())
        })
    }
}
