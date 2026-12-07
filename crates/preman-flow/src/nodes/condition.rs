//! `preman/condition@1`: a list of titled expressions, tried in order. The first true one sends
//! the packet on `data` out of its own port `conditions|<id>`; none true sends it out of
//! `default`. Every other port is skipped (record 108).

use std::borrow::Cow;

use futures::future::LocalBoxFuture;
use preman_errors::PremanError;
use serde_json::Value;

use super::script::{
    self, DATA, LANGUAGE, LANGUAGE_FIELD, TYPESCRIPT_GRAMMAR, VARIABLE_PREFIX, VARIABLES,
};
use super::vars::{self, Variables};
use super::{config_entries, entry_str, list_ports};
use crate::engine::{Inputs, NodeCtx, NodeError, Ports, ScriptJob, WorkspaceView};
use crate::file::RawNode;
use crate::kind::{
    Behaviour, CompiledNode, Concurrency, DynamicPorts, FieldKind, FieldSpec, FireRule, Glyph,
    KindDescriptor, NodeKind, PaletteGroup, PortRole, PortSide, PortSource, PortSpec, Role,
    ValueShape, text,
};

const CONDITIONS: &str = "conditions";
const CONDITION_PREFIX: &str = "conditions|";
const TITLE: &str = "title";
const EXPRESSION: &str = "expression";
const DEFAULT: &str = "default";

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("preman/condition@1"),
    title: text("Condition"),
    group: PaletteGroup::Logic,
    behaviour: Behaviour::Task,
    inputs: Cow::Borrowed(&[PortSpec {
        id: text(DATA),
        label: text("Data"),
        role: PortRole::Data,
        required: false,
        shape: ValueShape::Any,
    }]),
    outputs: Cow::Borrowed(&[PortSpec {
        id: text(DEFAULT),
        label: text("Default"),
        role: PortRole::Data,
        required: false,
        shape: ValueShape::Any,
    }]),
    dynamic_ports: Cow::Borrowed(&[
        DynamicPorts {
            side: PortSide::Input,
            prefix: text(VARIABLE_PREFIX),
            shape: ValueShape::Any,
            source: PortSource::ConfigList {
                list: text(VARIABLES),
                label: text("key"),
            },
            modes: Some(vars::MODES),
        },
        DynamicPorts {
            side: PortSide::Output,
            prefix: text(CONDITION_PREFIX),
            shape: ValueShape::Any,
            source: PortSource::ConfigList {
                list: text(CONDITIONS),
                label: text(TITLE),
            },
            modes: None,
        },
    ]),
    fields: Cow::Borrowed(&[
        FieldSpec {
            key: text(LANGUAGE),
            label: text("Language"),
            kind: LANGUAGE_FIELD,
            required: false,
            help: None,
        },
        FieldSpec {
            key: text(CONDITIONS),
            label: text("Conditions"),
            kind: FieldKind::CodeList {
                lang: text(TYPESCRIPT_GRAMMAR),
                language: Some(text(LANGUAGE)),
                title: text(TITLE),
                code: text(EXPRESSION),
            },
            required: false,
            help: Some(text(
                "Tried in order; the first true one takes its port, none takes Default.",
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
    summary_field: Some(text(CONDITIONS)),
    aliases: Cow::Borrowed(&[]),
    blurb: text("Take the first branch whose case is true"),
    glyph: Glyph::Split,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Router,
};

pub struct Condition;

struct Case {
    port: String,
    code: String,
}

struct ConditionNode {
    ports: Ports,
    cases: Vec<Case>,
    variables: Variables,
}

impl NodeKind for Condition {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        node: &RawNode,
        _ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        script::language(node)?;
        let mut cases = Vec::new();
        for (at, entry) in config_entries(node, CONDITIONS).enumerate() {
            let id = entry_str(entry, "id").unwrap_or_default();
            let title = entry_str(entry, TITLE).unwrap_or(id);
            let Some(source) = entry_str(entry, EXPRESSION) else {
                return Err(PremanError::new(format!(
                    "condition {} \"{title}\" has no expression",
                    at + 1
                )));
            };
            cases.push(Case {
                port: format!("{CONDITION_PREFIX}{id}"),
                code: script::compile_code(source, &format!("condition \"{title}\""))?,
            });
        }
        let mut ports = Ports::of(&DESCRIPTOR);
        let (variable_ports, variables) =
            Variables::compile(node, VARIABLES, VARIABLE_PREFIX, "variable")?;
        ports.inputs.extend(variable_ports);
        let case_ports = list_ports(
            node,
            CONDITIONS,
            CONDITION_PREFIX,
            TITLE,
            PortRole::Data,
            |_| false,
        );
        // The cases first, in their order, then Default, as the card lists them.
        ports.outputs.splice(0..0, case_ports);
        Ok(Box::new(ConditionNode {
            ports,
            cases,
            variables,
        }))
    }
}

impl CompiledNode for ConditionNode {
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
            for case in &self.cases {
                let outcome = ctx
                    .eval(ScriptJob {
                        code: case.code.clone(),
                        globals: globals.clone(),
                    })
                    .await?;
                if let Some(failed) = script::tests_failed(&outcome.tests) {
                    return Err(failed);
                }
                if script::truthy(&outcome.value) {
                    ctx.emit(&case.port, data.unwrap_or(outcome.value));
                    return Ok(());
                }
            }
            ctx.emit(DEFAULT, data.unwrap_or(Value::Null));
            Ok(())
        })
    }
}
