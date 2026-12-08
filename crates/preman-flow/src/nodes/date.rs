//! `preman/date@1`, Postman's Date: a day, `YYYY-MM-DD`, sent as the milliseconds of its midnight
//! in UTC, the way Postman's date blocks send a date.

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
    type_id: text("preman/date@1"),
    title: text("Date"),
    group: PaletteGroup::Data,
    behaviour: Behaviour::Task,
    inputs: NO_PORTS,
    outputs: Cow::Borrowed(&[value_port("Milliseconds", ValueShape::Number)]),
    dynamic_ports: Cow::Borrowed(&[]),
    fields: Cow::Borrowed(&[FieldSpec {
        key: text(VALUE),
        label: text("Date"),
        kind: FieldKind::Date,
        required: true,
        help: Some(text(
            "Midnight of this day, UTC, sent as milliseconds since 1970.",
        )),
    }]),
    feature: None,
    item_noun: None,
    summary_field: Some(text(VALUE)),
    aliases: Cow::Borrowed(&[]),
    blurb: text("Outputs a specified date"),
    glyph: Glyph::Calendar,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Plain,
    starts: None,
};

pub struct Date;

impl NodeKind for Date {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        node: &RawNode,
        _ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        let day = node
            .config()
            .get(VALUE)
            .and_then(Value::as_str)
            .unwrap_or_default();
        let ms = utc_millis(day)
            .filter(|_| !day.contains(['T', ' ']))
            .ok_or_else(|| {
                PremanError::new(format!(
                    "\"{VALUE}\" must be a date as YYYY-MM-DD, not \"{day}\""
                ))
            })?;
        Ok(Box::new(Constant::of(&DESCRIPTOR, Value::from(ms))))
    }
}
