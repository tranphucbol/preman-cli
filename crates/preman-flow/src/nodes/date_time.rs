//! `preman/date-time@1`, Postman's Date & Time: a moment, `YYYY-MM-DDTHH:MM`, read as UTC and
//! sent as milliseconds since 1970, the way Postman's date blocks send one.

use std::borrow::Cow;

use preman_errors::PremanError;
use serde_json::Value;

use super::data::{Constant, NO_PORTS, VALUE, utc_millis, value_port};
use crate::engine::WorkspaceView;
use crate::file::RawNode;
use crate::kind::{
    Behaviour, CompiledNode, Concurrency, FieldKind, FieldSpec, FireRule, Glyph, KindDescriptor,
    NodeKind, PaletteGroup, Role, ValueShape, text,
};

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("preman/date-time@1"),
    title: text("Date & Time"),
    group: PaletteGroup::Data,
    behaviour: Behaviour::Task,
    inputs: NO_PORTS,
    outputs: Cow::Borrowed(&[value_port("Milliseconds", ValueShape::Number)]),
    dynamic_ports: Cow::Borrowed(&[]),
    fields: Cow::Borrowed(&[FieldSpec {
        key: text(VALUE),
        label: text("Date and time"),
        kind: FieldKind::DateTime,
        required: true,
        help: Some(text("Read as UTC, sent as milliseconds since 1970.")),
    }]),
    feature: None,
    item_noun: None,
    summary_field: Some(text(VALUE)),
    aliases: Cow::Borrowed(&[]),
    blurb: text("Outputs a specified date and time"),
    glyph: Glyph::CalendarClock,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Plain,
    starts: None,
};

pub struct DateTime;

impl NodeKind for DateTime {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        node: &RawNode,
        _ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        let moment = node
            .config()
            .get(VALUE)
            .and_then(Value::as_str)
            .unwrap_or_default();
        let ms = utc_millis(moment).ok_or_else(|| {
            PremanError::new(format!(
                "\"{VALUE}\" must be a date and time as YYYY-MM-DDTHH:MM, not \"{moment}\""
            ))
        })?;
        Ok(Box::new(Constant::of(&DESCRIPTOR, Value::from(ms))))
    }
}
