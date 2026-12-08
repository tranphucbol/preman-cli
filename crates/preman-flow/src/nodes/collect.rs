//! `preman/collect@1`: closes a loop (plan 035, decision 9). The scheduler gathers what every pass
//! sent it and fires it once per loop firing, with the packets in pass order; a pass that sent a
//! skip is left out, and a loop with no passes sends `[]`.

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

const ITEM: &str = "item";
const LIST: &str = "list";
const FINISH: &str = "finish";

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("preman/collect@1"),
    title: text("Collect"),
    group: PaletteGroup::Looping,
    behaviour: Behaviour::Task,
    inputs: Cow::Borrowed(&[PortSpec {
        id: text(ITEM),
        label: text("Item"),
        role: PortRole::Data,
        required: true,
        shape: ValueShape::Any,
    }]),
    outputs: Cow::Borrowed(&[
        PortSpec {
            id: text(LIST),
            label: text("List"),
            role: PortRole::Data,
            required: false,
            shape: ValueShape::List,
        },
        PortSpec {
            id: text(FINISH),
            label: text("Finish"),
            role: PortRole::Trigger,
            required: false,
            shape: ValueShape::Number,
        },
    ]),
    dynamic_ports: Cow::Borrowed(&[]),
    fields: Cow::Borrowed(&[]),
    feature: None,
    item_noun: None,
    summary_field: None,
    aliases: Cow::Borrowed(&[]),
    blurb: text("Gather a loop's items into a list"),
    glyph: Glyph::Tray,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::LoopClose,
    starts: None,
};

pub struct Collect;

struct CollectNode;

impl NodeKind for Collect {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        _node: &RawNode,
        _ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        Ok(Box::new(CollectNode))
    }
}

impl CompiledNode for CollectNode {
    fn ports(&self) -> Ports {
        Ports::of(&DESCRIPTOR)
    }

    fn fire<'a>(
        &'a self,
        ctx: &'a NodeCtx,
        inputs: Inputs,
    ) -> LocalBoxFuture<'a, Result<(), NodeError>> {
        Box::pin(async move {
            let list = inputs
                .get(ITEM)
                .cloned()
                .unwrap_or_else(|| Value::Array(Vec::new()));
            let count = list.as_array().map_or(0, Vec::len);
            ctx.emit(LIST, list);
            // Finish only says the loop is done; how many items it gathered is what it carries.
            ctx.emit(FINISH, Value::from(count));
            Ok(())
        })
    }
}
