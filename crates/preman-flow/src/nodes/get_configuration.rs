//! `portal/config@1`, Postman's Get Configuration: one of the flow's configurations, named
//! `@global/<id>` as Postman writes it on an inserted variable. The definition lives under
//! `flow.config.definitions`, its value in the file's `lockbox`. A value is text that may read the
//! environment, `{{baseUrl}}`: preman fills it from `--var`, then the run's environment, and reads
//! it as the definition's type (decision 112).

use std::borrow::Cow;
use std::cell::RefCell;

use futures::future::LocalBoxFuture;
use preman_errors::PremanError;
use serde_json::Value;

use super::data::{NO_PORTS, VALUE, value_port};
use super::mustache::Mustache;
use crate::engine::{Configuration, Inputs, NodeCtx, NodeError, Ports, WorkspaceView};
use crate::file::RawNode;
use crate::kind::{
    Behaviour, CompiledNode, Concurrency, FieldKind, FieldSpec, FireRule, Glyph, KindDescriptor,
    NodeKind, PaletteGroup, Role, ValueShape, text,
};

/// How Postman names a configuration in a reference: `@global/<definition id>`.
const GLOBAL_PREFIX: &str = "@global/";
const NUMBER_TYPE: &str = "number";
const INTEGER_TYPE: &str = "integer";
const BOOLEAN_TYPE: &str = "boolean";

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("portal/config@1"),
    title: text("Get Configuration"),
    group: PaletteGroup::Data,
    behaviour: Behaviour::Task,
    inputs: NO_PORTS,
    outputs: Cow::Borrowed(&[value_port("Value", ValueShape::Any)]),
    dynamic_ports: Cow::Borrowed(&[]),
    fields: Cow::Borrowed(&[FieldSpec {
        key: text(VALUE),
        label: text("Configuration"),
        kind: FieldKind::ConfigRef,
        required: true,
        help: Some(text(
            "Its {{variables}} come from --var, then the run's environment.",
        )),
    }]),
    feature: None,
    item_noun: None,
    summary_field: Some(text(VALUE)),
    aliases: Cow::Borrowed(&[]),
    blurb: text("Outputs the value of a configuration"),
    glyph: Glyph::Sliders,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Plain,
    starts: None,
};

/// The definition id in `@global/<id>`; a bare id is taken as it is.
pub(crate) fn configuration_id(reference: &str) -> &str {
    reference.strip_prefix(GLOBAL_PREFIX).unwrap_or(reference)
}

/// A configuration's value, its `{{variables}}` filled and read as its definition's type.
pub(crate) fn configuration_value(
    ctx: &NodeCtx,
    configuration: &Configuration,
) -> Result<Value, PremanError> {
    let name = &configuration.name;
    let text = match &configuration.value {
        None | Some(Value::Null) => {
            return Err(PremanError::new(format!(
                "configuration \"{name}\" has no value in this flow"
            )));
        }
        Some(Value::String(text)) => text.clone(),
        Some(other) => return Ok(other.clone()),
    };
    let failure = RefCell::new(None);
    let rendered = Mustache::parse(&text)?.render(&|variable| match ctx.variable(variable) {
        Ok(value) => value.map(Value::String),
        Err(error) => {
            failure.borrow_mut().get_or_insert(error);
            None
        }
    });
    if let Some(error) = failure.into_inner() {
        return Err(error);
    }
    if let Some(variable) = rendered.missing.first() {
        return Err(PremanError::new(format!(
            "configuration \"{name}\" reads {{{{{variable}}}}}, which neither --var nor the environment has"
        )));
    }
    let text = rendered.text;
    match configuration.schema_type.as_str() {
        NUMBER_TYPE | INTEGER_TYPE => {
            let trimmed = text.trim();
            trimmed
                .parse::<i64>()
                .map(Value::from)
                .ok()
                .or_else(|| trimmed.parse::<f64>().ok().map(Value::from))
                .ok_or_else(|| {
                    PremanError::new(format!(
                        "configuration \"{name}\" is a number, but its value is \"{text}\""
                    ))
                })
        }
        BOOLEAN_TYPE => match text.trim() {
            "true" => Ok(Value::Bool(true)),
            "false" => Ok(Value::Bool(false)),
            _ => Err(PremanError::new(format!(
                "configuration \"{name}\" is true or false, but its value is \"{text}\""
            ))),
        },
        _ => Ok(Value::String(text)),
    }
}

pub struct GetConfiguration;

struct GetConfigurationNode {
    configuration: Configuration,
}

impl NodeKind for GetConfiguration {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        node: &RawNode,
        ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        let reference = node
            .config()
            .get(VALUE)
            .and_then(Value::as_str)
            .unwrap_or_default();
        let id = configuration_id(reference);
        let configuration = ws.configuration(id).ok_or_else(|| {
            PremanError::new(format!("configuration {id} is not one this flow defines"))
        })?;
        Ok(Box::new(GetConfigurationNode { configuration }))
    }
}

impl CompiledNode for GetConfigurationNode {
    fn ports(&self) -> Ports {
        Ports::of(&DESCRIPTOR)
    }

    fn name(&self) -> Option<String> {
        Some(self.configuration.name.clone())
    }

    fn fire<'a>(
        &'a self,
        ctx: &'a NodeCtx,
        _inputs: Inputs,
    ) -> LocalBoxFuture<'a, Result<(), NodeError>> {
        Box::pin(async move {
            ctx.emit(VALUE, configuration_value(ctx, &self.configuration)?);
            Ok(())
        })
    }
}
