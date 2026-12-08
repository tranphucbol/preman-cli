//! `preman/now@1`, Postman's Now: the moment the run reaches it, as Postman's date blocks send
//! one: milliseconds since 1970-01-01 UTC. A number carries no time zone; the card shows it in UTC.

use std::borrow::Cow;
use std::time::{SystemTime, UNIX_EPOCH};

use preman_errors::PremanError;
use serde_json::Value;

use super::data::{Constant, NO_PORTS, value_port};
use crate::engine::WorkspaceView;
use crate::file::RawNode;
use crate::kind::{
    Behaviour, CompiledNode, Concurrency, FireRule, Glyph, KindDescriptor, NodeKind, PaletteGroup,
    Role, ValueShape, text,
};

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("preman/now@1"),
    title: text("Now"),
    group: PaletteGroup::Data,
    behaviour: Behaviour::Task,
    inputs: NO_PORTS,
    outputs: Cow::Borrowed(&[value_port("Milliseconds", ValueShape::Number)]),
    dynamic_ports: Cow::Borrowed(&[]),
    fields: Cow::Borrowed(&[]),
    feature: None,
    item_noun: None,
    summary_field: None,
    aliases: Cow::Borrowed(&[]),
    blurb: text("Outputs the current date and time"),
    glyph: Glyph::Clock,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Plain,
    starts: None,
};

pub struct Now;

impl NodeKind for Now {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        _node: &RawNode,
        _ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        Ok(Box::new(Constant {
            descriptor: &DESCRIPTOR,
            make: Box::new(|| {
                let since = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default();
                Value::from(i64::try_from(since.as_millis()).unwrap_or(i64::MAX))
            }),
        }))
    }
}
