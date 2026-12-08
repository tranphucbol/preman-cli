//! `preman/or@1`: joins two branches back into one wire. The first packet of a pass goes out;
//! a later one of the same pass is dropped with a note, and a pass in which both branches were
//! skipped is skipped.

use std::borrow::Cow;

use futures::future::LocalBoxFuture;
use preman_errors::PremanError;
use serde_json::Value;

use crate::engine::{Inputs, NodeCtx, NodeError, Ports, WorkspaceView};
use crate::file::RawNode;
use crate::kind::{
    Behaviour, CompiledNode, Concurrency, FireRule, Glyph, KindDescriptor, NodeKind, PaletteGroup,
    PortRole, PortSpec, Role, ValueShape, text,
};

const OUT: &str = "out";

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("preman/or@1"),
    title: text("OR"),
    group: PaletteGroup::Logic,
    behaviour: Behaviour::Task,
    inputs: Cow::Borrowed(&[
        PortSpec {
            id: text("a"),
            label: text("A"),
            role: PortRole::Data,
            required: false,
            shape: ValueShape::Any,
        },
        PortSpec {
            id: text("b"),
            label: text("B"),
            role: PortRole::Data,
            required: false,
            shape: ValueShape::Any,
        },
    ]),
    outputs: Cow::Borrowed(&[PortSpec {
        id: text(OUT),
        label: text("Out"),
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
    blurb: text("Pass on whichever branch arrives"),
    glyph: Glyph::Merge,
    fire: FireRule::Any,
    concurrency: Concurrency::Serial,
    role: Role::Plain,
    starts: None,
};

pub struct Or;

struct OrNode;

impl NodeKind for Or {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        _node: &RawNode,
        _ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        Ok(Box::new(OrNode))
    }
}

impl CompiledNode for OrNode {
    fn ports(&self) -> Ports {
        Ports::of(&DESCRIPTOR)
    }

    fn fire<'a>(
        &'a self,
        ctx: &'a NodeCtx,
        inputs: Inputs,
    ) -> LocalBoxFuture<'a, Result<(), NodeError>> {
        Box::pin(async move {
            let value = inputs.packets.into_values().next().unwrap_or(Value::Null);
            ctx.emit(OUT, value);
            Ok(())
        })
    }
}
