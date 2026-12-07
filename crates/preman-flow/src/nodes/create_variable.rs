//! `preman/create-variable@1`, Postman's Create Variable: keeps the packet it gets under a name, for
//! Get Variable blocks to read anywhere in the flow. It has no output to draw: each Get Variable
//! naming it is wired to it by the engine (decision 112), so a Get Variable waits for it, reads the
//! value of its own pass inside a loop, and is skipped when it is.

use std::borrow::Cow;

use futures::future::LocalBoxFuture;
use preman_errors::PremanError;
use serde_json::Value;

use super::data::{NO_PORTS, VALUE, data_port};
use crate::engine::{Inputs, NodeCtx, NodeError, Ports, WorkspaceView};
use crate::file::RawNode;
use crate::kind::{
    Behaviour, CompiledNode, Concurrency, FieldKind, FieldSpec, FireRule, Glyph, KindDescriptor,
    NodeKind, PaletteGroup, Role, text,
};

const DATA: &str = "data";
const NAME: &str = "name";
/// Where the kept value goes: the output Get Variable's field names, never drawn.
pub(crate) const KEPT: &str = VALUE;

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("preman/create-variable@1"),
    title: text("Create Variable"),
    group: PaletteGroup::Data,
    behaviour: Behaviour::Task,
    inputs: Cow::Borrowed(&[data_port(DATA, "Data", true)]),
    outputs: NO_PORTS,
    dynamic_ports: Cow::Borrowed(&[]),
    fields: Cow::Borrowed(&[FieldSpec {
        key: text(NAME),
        label: text("Name"),
        kind: FieldKind::Text,
        required: false,
        help: Some(text("What Get Variable blocks list it as.")),
    }]),
    feature: None,
    item_noun: None,
    summary_field: Some(text(NAME)),
    aliases: Cow::Borrowed(&[]),
    blurb: text("Creates a new variable"),
    glyph: Glyph::VariableSet,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Plain,
    starts: None,
};

pub struct CreateVariable;

struct CreateVariableNode {
    name: Option<String>,
}

impl NodeKind for CreateVariable {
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
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned);
        Ok(Box::new(CreateVariableNode { name }))
    }
}

impl CompiledNode for CreateVariableNode {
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
            ctx.emit(KEPT, inputs.get(DATA).cloned().unwrap_or(Value::Null));
            Ok(())
        })
    }
}
