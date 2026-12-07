//! `logic/manipulate@1`, Postman's Evaluate: a script over the block's inserted variables. Its
//! value, the completion value of its last statement, goes out of `out`; the `pm.test`s it ran go
//! out of `tests`, and a failed one fails the block as a request's does.

use std::borrow::Cow;

use futures::future::LocalBoxFuture;
use preman_errors::PremanError;
use serde_json::Value;

use super::script::{
    self, Code, FQL, FQL_GRAMMAR, LANGUAGE, LANGUAGE_FIELD, TYPESCRIPT, TYPESCRIPT_GRAMMAR,
    VARIABLE_PREFIX, VARIABLES,
};
use super::vars::{self, Variables};
use crate::engine::{Inputs, NodeCtx, NodeError, Ports, ScriptLanguage, WorkspaceView};
use crate::file::RawNode;
use crate::kind::{
    Behaviour, CompiledNode, Concurrency, DynamicPorts, FieldKind, FieldSpec, FireRule, Glyph,
    KindDescriptor, NodeKind, PaletteGroup, PortRole, PortSide, PortSource, PortSpec, Role,
    ValueShape, text,
};

const SCRIPT: &str = "tscript";
const QUERY: &str = "query";
const OUT: &str = "out";
const TESTS: &str = "tests";

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("logic/manipulate@1"),
    title: text("Evaluate"),
    group: PaletteGroup::Logic,
    behaviour: Behaviour::Task,
    inputs: Cow::Borrowed(&[]),
    outputs: Cow::Borrowed(&[
        PortSpec {
            id: text(OUT),
            label: text("Result"),
            role: PortRole::Data,
            required: false,
            shape: ValueShape::Any,
        },
        PortSpec {
            id: text(TESTS),
            label: text("Tests"),
            role: PortRole::Data,
            required: false,
            shape: ValueShape::List,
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
            key: text(SCRIPT),
            label: text("Script"),
            kind: FieldKind::Code {
                lang: text(TYPESCRIPT_GRAMMAR),
                language: Some(text(LANGUAGE)),
                shown_for: Some(text(TYPESCRIPT)),
            },
            required: false,
            help: Some(text(
                "Its last statement is the result. Variables are globals; pm.test records a test.",
            )),
        },
        FieldSpec {
            key: text(QUERY),
            label: text("Query"),
            kind: FieldKind::Code {
                lang: text(FQL_GRAMMAR),
                language: Some(text(LANGUAGE)),
                shown_for: Some(text(FQL)),
            },
            required: false,
            help: Some(text(
                "An FQL query over the variables; type $ for its functions.",
            )),
        },
        FieldSpec {
            key: text(VARIABLES),
            label: text("Variables"),
            kind: FieldKind::KeyValues,
            required: false,
            help: Some(text(
                "A connected port feeds each; the script reads it by its key.",
            )),
        },
    ]),
    feature: None,
    item_noun: None,
    summary_field: Some(text(SCRIPT)),
    aliases: Cow::Borrowed(&[]),
    blurb: text("Compute a value with a script"),
    glyph: Glyph::Code,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Plain,
    starts: None,
};

pub struct Evaluate;

struct EvaluateNode {
    ports: Ports,
    code: Code,
    variables: Variables,
}

impl NodeKind for Evaluate {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        node: &RawNode,
        ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        let language = script::language(node)?;
        let (field, what) = match language {
            ScriptLanguage::Script => (SCRIPT, "the script"),
            ScriptLanguage::Query => (QUERY, "the query"),
        };
        let source = node
            .config()
            .get(field)
            .and_then(Value::as_str)
            .unwrap_or_default();
        let code = Code::compile(language, source, what)?;
        let mut ports = Ports::of(&DESCRIPTOR);
        let (variable_ports, variables) =
            Variables::compile(node, ws, VARIABLES, VARIABLE_PREFIX, "variable")?;
        ports.inputs.extend(variable_ports);
        Ok(Box::new(EvaluateNode {
            ports,
            code,
            variables,
        }))
    }
}

impl CompiledNode for EvaluateNode {
    fn ports(&self) -> Ports {
        self.ports.clone()
    }

    fn fire<'a>(
        &'a self,
        ctx: &'a NodeCtx,
        inputs: Inputs,
    ) -> LocalBoxFuture<'a, Result<(), NodeError>> {
        Box::pin(async move {
            let globals = self.variables.resolve(ctx, &inputs)?;
            let outcome = ctx.eval(self.code.job(globals)).await?;
            ctx.emit(TESTS, script::tests_packet(&outcome.tests));
            if let Some(failed) = script::tests_failed(&outcome.tests) {
                return Err(failed);
            }
            ctx.emit(OUT, outcome.value);
            Ok(())
        })
    }
}
