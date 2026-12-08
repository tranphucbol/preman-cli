//! `value/reference@2`, Postman's Select: the part of its packet a path names, `body.data.token`,
//! the same paths a request variable reads. Postman writes `{"value": "<path>", "type": "string"}`
//! with input `in` and output `out`; an empty path sends the packet whole. A path the packet does
//! not have fails the firing, as a request variable's does.

use std::borrow::Cow;

use futures::future::LocalBoxFuture;
use preman_errors::PremanError;
use serde_json::Value;

use super::data::data_port;
use crate::engine::{Inputs, NodeCtx, NodeError, Ports, WorkspaceView};
use crate::file::RawNode;
use crate::kind::{
    Behaviour, CompiledNode, Concurrency, FieldKind, FieldSpec, FireRule, Glyph, KindDescriptor,
    NodeKind, PaletteGroup, Role, text,
};
use crate::path::ValuePath;
use crate::wire::ResolvedInput;

const IN: &str = "in";
const OUT: &str = "out";
const PATH: &str = "value";

static DESCRIPTOR: KindDescriptor = KindDescriptor {
    type_id: text("value/reference@2"),
    title: text("Select"),
    group: PaletteGroup::Data,
    behaviour: Behaviour::Task,
    inputs: Cow::Borrowed(&[data_port(IN, "Data", true)]),
    outputs: Cow::Borrowed(&[data_port(OUT, "Selected", false)]),
    dynamic_ports: Cow::Borrowed(&[]),
    fields: Cow::Borrowed(&[
        FieldSpec {
            key: text(PATH),
            label: text("Path"),
            kind: FieldKind::PathRef,
            required: false,
            help: Some(text(
                "As body.data.token or items[0].id; empty sends the whole packet.",
            )),
        },
        FieldSpec {
            key: text("type"),
            label: text("Type"),
            kind: FieldKind::Text,
            required: false,
            help: Some(text("Postman's type name; kept as written.")),
        },
    ]),
    feature: None,
    item_noun: None,
    summary_field: Some(text(PATH)),
    aliases: Cow::Borrowed(&[]),
    blurb: text("Select data from the input using a path"),
    glyph: Glyph::Path,
    fire: FireRule::All,
    concurrency: Concurrency::Serial,
    role: Role::Plain,
    starts: None,
};

pub struct Select;

struct SelectNode {
    path: ValuePath,
}

impl NodeKind for Select {
    fn descriptor(&self) -> &'static KindDescriptor {
        &DESCRIPTOR
    }

    fn compile(
        &self,
        node: &RawNode,
        _ws: &WorkspaceView<'_>,
    ) -> Result<Box<dyn CompiledNode>, PremanError> {
        let path = node
            .config()
            .get(PATH)
            .and_then(Value::as_str)
            .unwrap_or_default();
        Ok(Box::new(SelectNode {
            path: ValuePath::parse(path.trim())?,
        }))
    }
}

impl CompiledNode for SelectNode {
    fn ports(&self) -> Ports {
        Ports::of(&DESCRIPTOR)
    }

    fn fire<'a>(
        &'a self,
        ctx: &'a NodeCtx,
        inputs: Inputs,
    ) -> LocalBoxFuture<'a, Result<(), NodeError>> {
        Box::pin(async move {
            let packet = inputs.get(IN).cloned().unwrap_or(Value::Null);
            let found = self.path.lookup(&packet).cloned();
            let miss = found
                .is_none()
                .then(|| format!("the packet has nothing at \"{}\"", self.path.text));
            ctx.resolved(vec![ResolvedInput {
                port: IN.to_owned(),
                name: self.path.text.clone(),
                path: Some(self.path.text.clone()),
                value: found.clone().map(|value| ctx.packet_ref(value)),
                miss: miss.clone(),
            }]);
            match found {
                Some(value) => {
                    ctx.emit(OUT, value);
                    Ok(())
                }
                None => Err(NodeError::Failed(PremanError::new(
                    miss.unwrap_or_default(),
                ))),
            }
        })
    }
}
