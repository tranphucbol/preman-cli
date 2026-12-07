//! `preman/repeat@1`: sends the numbers 0 to n-1 on, each as a pass of its own (plan 035,
//! decision 6). The Collect that closes the loop waits for every pass.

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

const COUNT: &str = "count";
const INDEX: &str = "index";

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("preman/repeat@1"),
    title: text("Repeat"),
    group: PaletteGroup::Looping,
    behaviour: Behaviour::Task,
    inputs: Cow::Borrowed(&[
        PortSpec {
            id: text(COUNT),
            label: text("Count"),
            role: PortRole::Data,
            required: true,
            shape: ValueShape::Number,
        },
        START_PORT,
    ]),
    outputs: Cow::Borrowed(&[PortSpec {
        id: text(INDEX),
        label: text("Index"),
        role: PortRole::Data,
        required: false,
        shape: ValueShape::Number,
    }]),
    dynamic_ports: Cow::Borrowed(&[]),
    fields: Cow::Borrowed(&[]),
    feature: None,
    item_noun: None,
    summary_field: None,
    aliases: Cow::Borrowed(&[]),
    blurb: text("Run a number of times"),
    glyph: Glyph::Repeat,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::LoopOpen,
    starts: None,
};

pub struct Repeat;

struct RepeatNode;

impl NodeKind for Repeat {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        _node: &RawNode,
        _ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        Ok(Box::new(RepeatNode))
    }
}

/// How many passes a packet asks for: a whole number, or text that reads as one.
fn count(value: &Value) -> Result<u32, PremanError> {
    let whole = match value {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.trim().parse::<u64>().ok(),
        _ => None,
    };
    whole
        .and_then(|count| u32::try_from(count).ok())
        .ok_or_else(|| {
            PremanError::new(format!(
                "\"{COUNT}\" must be a whole number, not {}",
                kind_of(value)
            ))
        })
}

impl CompiledNode for RepeatNode {
    fn ports(&self) -> Ports {
        Ports::of(&DESCRIPTOR)
    }

    fn fire<'a>(
        &'a self,
        ctx: &'a NodeCtx,
        inputs: Inputs,
    ) -> LocalBoxFuture<'a, Result<(), NodeError>> {
        Box::pin(async move {
            let total =
                count(inputs.get(COUNT).unwrap_or(&Value::Null)).map_err(NodeError::Failed)?;
            let frame = ctx.open_frame(total as usize);
            for index in 0..total {
                frame.item(index, INDEX, Value::from(index));
            }
            Ok(())
        })
    }
}
