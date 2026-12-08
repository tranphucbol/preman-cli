//! `preman/get-variable@1`, Postman's Get Variable: the value a Create Variable keeps, named by that
//! block's id in `variable`. The engine wires the two (decision 112): this block fires once the
//! Create Variable has, with the value of the same pass, and never before it.

use std::borrow::Cow;

use futures::future::LocalBoxFuture;
use preman_errors::PremanError;
use serde_json::Value;

use super::create_variable::KEPT;
use super::data::{NO_PORTS, VALUE, value_port};
use crate::engine::{Inputs, NodeCtx, NodeError, Ports, WorkspaceView};
use crate::file::RawNode;
use crate::kind::{
    Behaviour, CompiledNode, Concurrency, FieldKind, FieldSpec, FireRule, Glyph, KindDescriptor,
    NodeKind, PaletteGroup, Role, ValueShape, text,
};

/// The field naming the Create Variable, and the hidden input its value arrives on.
const VARIABLE: &str = "variable";

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("preman/get-variable@1"),
    title: text("Get Variable"),
    group: PaletteGroup::Data,
    behaviour: Behaviour::Task,
    inputs: NO_PORTS,
    outputs: Cow::Borrowed(&[value_port("Value", ValueShape::Any)]),
    dynamic_ports: Cow::Borrowed(&[]),
    fields: Cow::Borrowed(&[FieldSpec {
        key: text(VARIABLE),
        label: text("Variable"),
        kind: FieldKind::NodeRef {
            of: text("preman/create-variable@1"),
            port: text(KEPT),
        },
        required: true,
        help: Some(text("The Create Variable block it reads.")),
    }]),
    feature: None,
    item_noun: None,
    summary_field: Some(text(VARIABLE)),
    aliases: Cow::Borrowed(&[]),
    blurb: text("Outputs the value of a variable"),
    glyph: Glyph::VariableGet,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Plain,
    starts: None,
};

pub struct GetVariable;

struct GetVariableNode;

impl NodeKind for GetVariable {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        _node: &RawNode,
        _ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        Ok(Box::new(GetVariableNode))
    }
}

impl CompiledNode for GetVariableNode {
    fn ports(&self) -> Ports {
        Ports::of(&DESCRIPTOR)
    }

    fn fire<'a>(
        &'a self,
        ctx: &'a NodeCtx,
        inputs: Inputs,
    ) -> LocalBoxFuture<'a, Result<(), NodeError>> {
        Box::pin(async move {
            ctx.emit(VALUE, inputs.get(VARIABLE).cloned().unwrap_or(Value::Null));
            Ok(())
        })
    }
}
