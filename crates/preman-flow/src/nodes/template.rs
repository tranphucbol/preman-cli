//! `preman/template@1`, Postman's Template: text with `{{name}}` holes, Mustache's sections
//! included, filled from the block's inserted variables. As Text it sends the text; as JSON it
//! sends what the text parses to, so `{"id": {{id}}}` sends an object. A name no variable has
//! writes nothing and leaves a note, as Mustache would.

use std::borrow::Cow;

use futures::future::LocalBoxFuture;
use preman_errors::PremanError;
use serde_json::Value;

use super::data::{NO_PORTS, VALUE, value_port};
use super::mustache::Mustache;
use super::script::{VARIABLE_PREFIX, VARIABLES};
use super::vars::{self, Variables};
use crate::engine::{Inputs, NodeCtx, NodeError, Ports, WorkspaceView};
use crate::file::RawNode;
use crate::kind::{
    Behaviour, CompiledNode, Concurrency, DynamicPorts, FieldKind, FieldSpec, FireRule, Glyph,
    KindDescriptor, NodeKind, PaletteGroup, PortSide, PortSource, Role, ValueShape, text,
};
use crate::wire::Level;

const LANGUAGE: &str = "language";
const TEXT: &str = "text";
const JSON: &str = "json";
const TEMPLATE: &str = "template";

static LANGUAGE_OPTIONS: [Cow<'static, str>; 2] = [text(TEXT), text(JSON)];
static LANGUAGE_LABELS: [Cow<'static, str>; 2] = [text("Text"), text("JSON")];

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("preman/template@1"),
    title: text("Template"),
    group: PaletteGroup::Data,
    behaviour: Behaviour::Task,
    inputs: NO_PORTS,
    outputs: Cow::Borrowed(&[value_port("Text", ValueShape::Any)]),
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
            label: text("Sends"),
            kind: FieldKind::Choice {
                options: Cow::Borrowed(&LANGUAGE_OPTIONS),
                labels: Cow::Borrowed(&LANGUAGE_LABELS),
            },
            required: false,
            help: None,
        },
        FieldSpec {
            key: text(TEMPLATE),
            label: text("Template"),
            kind: FieldKind::Code {
                lang: text(TEXT),
                language: Some(text(LANGUAGE)),
                shown_for: None,
            },
            required: false,
            help: Some(text(
                "{{name}} writes a variable; {{#list}}…{{/list}} repeats for each item.",
            )),
        },
        FieldSpec {
            key: text(VARIABLES),
            label: text("Variables"),
            kind: FieldKind::KeyValues,
            required: false,
            help: Some(text(
                "A connected port feeds each; the template reads it by its key.",
            )),
        },
    ]),
    feature: None,
    item_noun: None,
    summary_field: Some(text(TEMPLATE)),
    aliases: Cow::Borrowed(&[]),
    blurb: text("Merge data into text templates with variables"),
    glyph: Glyph::Template,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Plain,
    starts: None,
};

pub struct Template;

struct TemplateNode {
    ports: Ports,
    template: Mustache,
    json: bool,
    variables: Variables,
}

impl NodeKind for Template {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        node: &RawNode,
        ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        let json = match node.config().get(LANGUAGE).and_then(Value::as_str) {
            None | Some(TEXT) => false,
            Some(JSON) => true,
            Some(other) => {
                return Err(PremanError::new(format!(
                    "language \"{other}\" is not one of {TEXT}, {JSON}"
                )));
            }
        };
        let source = node
            .config()
            .get(TEMPLATE)
            .and_then(Value::as_str)
            .unwrap_or_default();
        let template = Mustache::parse(source)?;
        let mut ports = Ports::of(&DESCRIPTOR);
        let (variable_ports, variables) =
            Variables::compile(node, ws, VARIABLES, VARIABLE_PREFIX, "variable")?;
        ports.inputs.extend(variable_ports);
        Ok(Box::new(TemplateNode {
            ports,
            template,
            json,
            variables,
        }))
    }
}

impl CompiledNode for TemplateNode {
    fn ports(&self) -> Ports {
        self.ports.clone()
    }

    fn fire<'a>(
        &'a self,
        ctx: &'a NodeCtx,
        inputs: Inputs,
    ) -> LocalBoxFuture<'a, Result<(), NodeError>> {
        Box::pin(async move {
            let vars = self.variables.resolve(ctx, &inputs)?;
            let rendered = self.template.render(&|name| vars.get(name).cloned());
            for name in &rendered.missing {
                ctx.note(
                    Level::Warn,
                    format!("{{{{{name}}}}} has no variable; it wrote nothing"),
                    None,
                );
            }
            let value = if self.json {
                serde_json::from_str(&rendered.text).map_err(|error| {
                    PremanError::new(format!("the template's JSON does not parse: {error}"))
                })?
            } else {
                Value::String(rendered.text)
            };
            ctx.emit(VALUE, value);
            Ok(())
        })
    }
}
