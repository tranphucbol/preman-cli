//! `preman/if@1`: one expression picks a branch. A true value sends the packet on `data` out of
//! `then`, else out of `else`, and the branch not taken is skipped (record 108). Without a packet
//! on `data` the branch carries the expression's value.

use std::borrow::Cow;

use futures::future::LocalBoxFuture;
use preman_errors::PremanError;
use serde_json::Value;

use super::script::{
    self, DATA, LANGUAGE, LANGUAGE_FIELD, TYPESCRIPT_GRAMMAR, VARIABLE_PREFIX, VARIABLES,
};
use super::vars::{self, Variables};
use crate::engine::{Inputs, NodeCtx, NodeError, Ports, ScriptJob, WorkspaceView};
use crate::file::RawNode;
use crate::kind::{
    Behaviour, CompiledNode, Concurrency, DynamicPorts, FieldKind, FieldSpec, FireRule, Glyph,
    KindDescriptor, NodeKind, PaletteGroup, PortRole, PortSide, PortSource, PortSpec, Role,
    ValueShape, text,
};

const EXPRESSION: &str = "expression";
const THEN: &str = "then";
const ELSE: &str = "else";

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("preman/if@1"),
    title: text("If"),
    group: PaletteGroup::Logic,
    behaviour: Behaviour::Task,
    inputs: Cow::Borrowed(&[PortSpec {
        id: text(DATA),
        label: text("Data"),
        role: PortRole::Data,
        required: false,
        shape: ValueShape::Any,
    }]),
    outputs: Cow::Borrowed(&[
        PortSpec {
            id: text(THEN),
            label: text("Then"),
            role: PortRole::Data,
            required: false,
            shape: ValueShape::Any,
        },
        PortSpec {
            id: text(ELSE),
            label: text("Else"),
            role: PortRole::Data,
            required: false,
            shape: ValueShape::Any,
        },
    ]),
    dynamic_ports: Cow::Borrowed(&[DynamicPorts {
        side: PortSide::Input,
        prefix: text(VARIABLE_PREFIX),
        shape: ValueShape::Any,
        source: PortSource::ConfigList {
            list: text(VARIABLES),
            label: text("key"),
        },
        modes: Some(vars::MODES),
    }]),
    fields: Cow::Borrowed(&[
        FieldSpec {
            key: text(LANGUAGE),
            label: text("Language"),
            kind: LANGUAGE_FIELD,
            required: false,
            help: None,
        },
        FieldSpec {
            key: text(EXPRESSION),
            label: text("Expression"),
            kind: FieldKind::Code {
                lang: text(TYPESCRIPT_GRAMMAR),
                language: Some(text(LANGUAGE)),
                shown_for: None,
            },
            required: true,
            help: Some(text(
                "True by JavaScript's rules takes Then. It reads data and the variables.",
            )),
        },
        FieldSpec {
            key: text(VARIABLES),
            label: text("Variables"),
            kind: FieldKind::KeyValues,
            required: false,
            help: None,
        },
    ]),
    feature: None,
    item_noun: None,
    summary_field: Some(text(EXPRESSION)),
    aliases: Cow::Borrowed(&[]),
    blurb: text("Take one of two branches"),
    glyph: Glyph::Split,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Router,
};

pub struct If;

struct IfNode {
    ports: Ports,
    code: String,
    variables: Variables,
}

impl NodeKind for If {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        node: &RawNode,
        _ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        script::language(node)?;
        let source = node
            .config()
            .get(EXPRESSION)
            .and_then(Value::as_str)
            .unwrap_or_default();
        let code = script::compile_code(source, "the expression")?;
        let mut ports = Ports::of(&DESCRIPTOR);
        let (variable_ports, variables) =
            Variables::compile(node, VARIABLES, VARIABLE_PREFIX, "variable")?;
        ports.inputs.extend(variable_ports);
        Ok(Box::new(IfNode {
            ports,
            code,
            variables,
        }))
    }
}

impl CompiledNode for IfNode {
    fn ports(&self) -> Ports {
        self.ports.clone()
    }

    fn fire<'a>(
        &'a self,
        ctx: &'a NodeCtx,
        inputs: Inputs,
    ) -> LocalBoxFuture<'a, Result<(), NodeError>> {
        Box::pin(async move {
            let data = inputs.get(DATA).cloned();
            let mut globals = self.variables.resolve(ctx, &inputs)?;
            if let Some(data) = &data {
                globals
                    .entry(DATA.to_owned())
                    .or_insert_with(|| data.clone());
            }
            let outcome = ctx
                .eval(ScriptJob {
                    code: self.code.clone(),
                    globals,
                })
                .await?;
            if let Some(failed) = script::tests_failed(&outcome.tests) {
                return Err(failed);
            }
            let port = if script::truthy(&outcome.value) {
                THEN
            } else {
                ELSE
            };
            ctx.emit(port, data.unwrap_or(outcome.value));
            Ok(())
        })
    }
}
