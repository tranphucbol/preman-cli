//! `preman/delay@1`: holds each packet for a while, then sends it on. Its firings overlap, so
//! three packets that arrive together leave together after one delay, in the order they came.

use std::borrow::Cow;
use std::time::Duration;

use futures::future::LocalBoxFuture;
use preman_errors::PremanError;
use serde_json::Value;

use crate::engine::{Inputs, NodeCtx, NodeError, Ports, WorkspaceView};
use crate::file::RawNode;
use crate::kind::{
    Behaviour, CompiledNode, Concurrency, FieldKind, FieldSpec, FireRule, Glyph, KindDescriptor,
    NodeKind, PaletteGroup, PortRole, PortSpec, Role, ValueShape, text,
};

const IN: &str = "in";
const OUT: &str = "out";
const MS: &str = "ms";

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("preman/delay@1"),
    title: text("Delay"),
    group: PaletteGroup::Logic,
    behaviour: Behaviour::Task,
    inputs: Cow::Borrowed(&[PortSpec {
        id: text(IN),
        label: text("In"),
        role: PortRole::Data,
        required: true,
        shape: ValueShape::Any,
    }]),
    outputs: Cow::Borrowed(&[PortSpec {
        id: text(OUT),
        label: text("Out"),
        role: PortRole::Data,
        required: false,
        shape: ValueShape::Any,
    }]),
    dynamic_ports: Cow::Borrowed(&[]),
    fields: Cow::Borrowed(&[FieldSpec {
        key: text(MS),
        label: text("Wait"),
        kind: FieldKind::Duration,
        required: true,
        help: Some(text("How long each packet waits before it goes on.")),
    }]),
    feature: None,
    item_noun: None,
    summary_field: Some(text(MS)),
    aliases: Cow::Borrowed(&[]),
    blurb: text("Wait, then pass the packet on"),
    glyph: Glyph::Timer,
    fire: FireRule::All,
    concurrency: Concurrency::Each,
    role: Role::Plain,
    starts: None,
};

pub struct Delay;

struct DelayNode {
    wait: Duration,
}

impl NodeKind for Delay {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        node: &RawNode,
        _ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        let ms = node.config().get(MS);
        let wait = ms
            .and_then(Value::as_u64)
            .or_else(|| {
                ms.and_then(Value::as_f64)
                    .filter(|ms| *ms >= 0.0)
                    .map(|ms| ms.round() as u64)
            })
            .ok_or_else(|| {
                PremanError::new(format!(
                    "\"{MS}\" must be a number of milliseconds, not {}",
                    ms.map_or_else(|| "nothing".to_owned(), Value::to_string)
                ))
            })?;
        Ok(Box::new(DelayNode {
            wait: Duration::from_millis(wait),
        }))
    }
}

impl CompiledNode for DelayNode {
    fn ports(&self) -> Ports {
        Ports::of(&DESCRIPTOR)
    }

    fn fire<'a>(
        &'a self,
        ctx: &'a NodeCtx,
        inputs: Inputs,
    ) -> LocalBoxFuture<'a, Result<(), NodeError>> {
        Box::pin(async move {
            tokio::select! {
                () = tokio::time::sleep(self.wait) => {}
                () = ctx.until_stopped() => return Err(NodeError::Stopped),
            }
            ctx.emit(OUT, inputs.get(IN).cloned().unwrap_or(Value::Null));
            Ok(())
        })
    }
}
