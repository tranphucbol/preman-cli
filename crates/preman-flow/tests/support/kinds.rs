//! Two kinds that exist only in tests: a Source that publishes items onto a shared bus, and an
//! Await that waits on that bus for an item whose path holds a value. They prove the engine's
//! Source, Await and Resource contract before Kafka or callbacks ship (plan, Phase 1).

use std::borrow::Cow;
use std::cell::RefCell;
use std::time::Duration;

use futures::future::LocalBoxFuture;
use preman_errors::PremanError;
use preman_flow::Resource;
use preman_flow::engine::{Inputs, NodeCtx, NodeError, Ports, WorkspaceView};
use preman_flow::file::RawNode;
use preman_flow::kind::{
    Behaviour, CompiledNode, Concurrency, FieldKind, FieldSpec, FireRule, Glyph, KindDescriptor,
    NodeKind, PaletteGroup, PortRole, PortSpec, Role, ValueShape, text,
};
use preman_flow::path::ValuePath;
use preman_flow::wire::{ItemPreview, MissReason, Verdict};
use serde_json::Value;
use tokio::sync::Notify;

pub const TICKS: &str = "test/ticks@1";
pub const AWAIT: &str = "test/await@1";
pub const BUS: &str = "bus";
const TICK: &str = "tick";
const MATCHED: &str = "matched";
const ITEMS: &str = "items";
const EVERY: &str = "every";
const PATH: &str = "path";
const WANT: &str = "want";
const TIMEOUT: &str = "timeout";
/// The gap between items when `every` is not set.
const DEFAULT_EVERY_MS: u64 = 5;

pub static TEST_KINDS: &[&dyn NodeKind] = &[&Ticks, &Await];

/// The items published so far, and a wake-up for whoever waits on the next one.
#[derive(Default)]
pub struct Bus {
    items: RefCell<Vec<Value>>,
    notify: Notify,
}

impl Resource for Bus {}

impl Bus {
    fn push(&self, item: Value) {
        self.items.borrow_mut().push(item);
        self.notify.notify_waiters();
    }

    fn from(&self, at: usize) -> Vec<Value> {
        self.items
            .borrow()
            .get(at..)
            .map(<[Value]>::to_vec)
            .unwrap_or_default()
    }
}

async fn bus(ctx: &NodeCtx) -> Result<std::rc::Rc<Bus>, PremanError> {
    ctx.resource(BUS, || Box::pin(async { Ok(Bus::default()) }))
        .await
}

fn preview(ctx: &NodeCtx, at: usize, item: &Value) -> ItemPreview {
    ItemPreview {
        title: format!("item {at}"),
        key: None,
        headers: Vec::new(),
        body: Some(ctx.packet_ref(item.clone())),
    }
}

static TICKS_DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text(TICKS),
    title: text("Ticks"),
    group: PaletteGroup::Messaging,
    behaviour: Behaviour::Source,
    inputs: Cow::Borrowed(&[]),
    outputs: Cow::Borrowed(&[PortSpec {
        id: text(TICK),
        label: text("Tick"),
        role: PortRole::Data,
        required: false,
        shape: ValueShape::Any,
    }]),
    dynamic_ports: Cow::Borrowed(&[]),
    fields: Cow::Borrowed(&[
        FieldSpec {
            key: text(ITEMS),
            label: text("Items"),
            kind: FieldKind::Json,
            required: true,
            help: None,
        },
        FieldSpec {
            key: text(EVERY),
            label: text("Every"),
            kind: FieldKind::Duration,
            required: false,
            help: None,
        },
    ]),
    feature: None,
    item_noun: Some(text("record")),
    summary_field: None,
    aliases: Cow::Borrowed(&[]),
    blurb: text("Ticks on a timer"),
    glyph: Glyph::Group,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Plain,
    starts: None,
};

pub struct Ticks;

struct TicksNode {
    items: Vec<Value>,
    every: Duration,
}

impl NodeKind for Ticks {
    fn descriptor(&self) -> &'static KindDescriptor {
        &TICKS_DESCRIPTOR
    }

    fn compile(
        &self,
        node: &RawNode,
        _ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        let items = match node.config().get(ITEMS) {
            Some(Value::Array(items)) => items.clone(),
            Some(Value::Null) | None => Vec::new(),
            Some(_) => return Err(PremanError::new("\"items\" must be a list")),
        };
        let every = node
            .config()
            .get(EVERY)
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_EVERY_MS);
        Ok(Box::new(TicksNode {
            items,
            every: Duration::from_millis(every),
        }))
    }
}

impl CompiledNode for TicksNode {
    fn ports(&self) -> Ports {
        Ports::of(&TICKS_DESCRIPTOR)
    }

    fn fire<'a>(
        &'a self,
        ctx: &'a NodeCtx,
        _inputs: Inputs,
    ) -> LocalBoxFuture<'a, Result<(), NodeError>> {
        Box::pin(async move {
            let bus = bus(ctx).await?;
            for (at, item) in self.items.iter().enumerate() {
                tokio::select! {
                    () = tokio::time::sleep(self.every) => {}
                    () = ctx.until_stopped() => return Ok(()),
                }
                ctx.received(BUS, preview(ctx, at, item), Verdict::Buffered);
                bus.push(item.clone());
                ctx.emit(TICK, item.clone());
            }
            // A source stays open until the run stops it.
            ctx.until_stopped().await;
            Ok(())
        })
    }
}

static AWAIT_DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text(AWAIT),
    title: text("Await"),
    group: PaletteGroup::Callbacks,
    behaviour: Behaviour::Await,
    inputs: Cow::Borrowed(&[]),
    outputs: Cow::Borrowed(&[PortSpec {
        id: text(MATCHED),
        label: text("Matched"),
        role: PortRole::Data,
        required: false,
        shape: ValueShape::Any,
    }]),
    dynamic_ports: Cow::Borrowed(&[]),
    fields: Cow::Borrowed(&[
        FieldSpec {
            key: text(PATH),
            label: text("Path"),
            kind: FieldKind::PathRef,
            required: true,
            help: None,
        },
        FieldSpec {
            key: text(WANT),
            label: text("Value"),
            kind: FieldKind::Json,
            required: true,
            help: None,
        },
        FieldSpec {
            key: text(TIMEOUT),
            label: text("Timeout"),
            kind: FieldKind::Duration,
            required: false,
            help: None,
        },
    ]),
    feature: None,
    item_noun: Some(text("callback")),
    summary_field: None,
    aliases: Cow::Borrowed(&[]),
    blurb: text("Wait for a callback"),
    glyph: Glyph::Group,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Plain,
    starts: None,
};

pub struct Await;

struct AwaitNode {
    path: ValuePath,
    want: Value,
    timeout: Option<Duration>,
}

impl NodeKind for Await {
    fn descriptor(&self) -> &'static KindDescriptor {
        &AWAIT_DESCRIPTOR
    }

    fn compile(
        &self,
        node: &RawNode,
        _ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        let config = node.config();
        let path = ValuePath::parse(config.get(PATH).and_then(Value::as_str).unwrap_or_default())?;
        let want = config.get(WANT).cloned().unwrap_or(Value::Null);
        let timeout = config
            .get(TIMEOUT)
            .and_then(Value::as_u64)
            .map(Duration::from_millis);
        Ok(Box::new(AwaitNode {
            path,
            want,
            timeout,
        }))
    }
}

impl CompiledNode for AwaitNode {
    fn ports(&self) -> Ports {
        Ports::of(&AWAIT_DESCRIPTOR)
    }

    fn fire<'a>(
        &'a self,
        ctx: &'a NodeCtx,
        _inputs: Inputs,
    ) -> LocalBoxFuture<'a, Result<(), NodeError>> {
        Box::pin(async move {
            let bus = bus(ctx).await?;
            let deadline = self
                .timeout
                .map(|timeout| tokio::time::Instant::now() + timeout);
            let mut next = 0;
            loop {
                // Created before the read: a push between the two still wakes it.
                let pushed = bus.notify.notified();
                for item in bus.from(next) {
                    let preview = preview(ctx, next, &item);
                    next += 1;
                    let verdict = match self.path.lookup(&item) {
                        Some(got) if *got == self.want => {
                            ctx.received(
                                BUS,
                                preview,
                                Verdict::Matched {
                                    by: self.path.text.clone(),
                                },
                            );
                            ctx.emit(MATCHED, item.clone());
                            return Ok(());
                        }
                        Some(got) => MissReason::ValueDiffers {
                            path: self.path.text.clone(),
                            got: got.clone(),
                            want: self.want.clone(),
                        },
                        None => MissReason::PathAbsent {
                            path: self.path.text.clone(),
                        },
                    };
                    ctx.received(BUS, preview, Verdict::Missed { reason: verdict });
                }
                let expired = async {
                    match deadline {
                        Some(deadline) => tokio::time::sleep_until(deadline).await,
                        None => std::future::pending().await,
                    }
                };
                tokio::select! {
                    () = pushed => {}
                    () = ctx.until_stopped() => return Err(NodeError::Stopped),
                    () = expired => return Err(NodeError::TimedOut),
                }
            }
        })
    }
}
