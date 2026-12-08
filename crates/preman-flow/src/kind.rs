//! What a node type is, as data (decision 6): its ports, its fields and how it behaves. The page
//! and the CLI read a [`KindDescriptor`] to draw a palette entry, a form and the handles; none of
//! them matches on a type id. The strings are `Cow` so the registry's descriptors are `static`
//! and the page can still deserialize one it was sent.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

/// Text a descriptor holds: borrowed in the registry, owned once it crossed the protocol.
pub type Text = Cow<'static, str>;
/// A list a descriptor holds, the same way.
pub type List<T> = Cow<'static, [T]>;

/// `const` shorthand for a borrowed [`Text`].
#[must_use]
pub const fn text(value: &'static str) -> Text {
    Cow::Borrowed(value)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KindDescriptor {
    /// `<namespace>/<name>@<version>`, as the file writes it.
    pub type_id: Text,
    pub title: Text,
    pub group: PaletteGroup,
    pub behaviour: Behaviour,
    /// Ports every node of the kind has.
    pub inputs: List<PortSpec>,
    pub outputs: List<PortSpec>,
    /// Ports a node grows from its own config or from the flow it names.
    pub dynamic_ports: List<DynamicPorts>,
    pub fields: List<FieldSpec>,
    /// The Cargo feature the kind needs, when it is not always built.
    pub feature: Option<Text>,
    /// What an `Await` or a `Source` counts, singular (`callback`, `record`); read by the stop
    /// sentence ("timed out after 3 callbacks").
    pub item_noun: Option<Text>,
    /// The key of the one field a card writes under its title, when the kind has one worth
    /// reading at a glance; without it a card names the request a `RequestRef` field points at.
    #[serde(default)]
    pub summary_field: Option<Text>,
    /// Older type ids the kind also reads, so a file written before a block's id settled still
    /// opens; the file keeps the id it was written with.
    #[serde(default)]
    pub aliases: List<Text>,
    /// One line the palette writes under the title.
    #[serde(default)]
    pub blurb: Text,
    #[serde(default)]
    pub glyph: Glyph,
    #[serde(default)]
    pub fire: FireRule,
    #[serde(default)]
    pub concurrency: Concurrency,
    #[serde(default)]
    pub role: Role,
    /// The config a block of this kind starts with, as a JSON object: what Postman writes into a
    /// new block that the block would read differently without it. The page adds it under a new
    /// block's own config; a block read from a file never gets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starts: Option<Text>,
}

impl KindDescriptor {
    /// The kind reads nodes written with `type_id`: its own id or one of its aliases.
    #[must_use]
    pub fn reads(&self, type_id: &str) -> bool {
        self.type_id == type_id || self.aliases.iter().any(|alias| alias == type_id)
    }
}

/// The mark a block's tile and card draw. A closed set the page maps to its icons, so a new kind
/// that picks one needs no page code; `Group` draws its palette group's mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Glyph {
    #[default]
    Group,
    Split,
    Braces,
    Code,
    Timer,
    Merge,
    Repeat,
    ListNumbers,
    Tray,
    Text,
    Toggle,
    Hash,
    Null,
    Path,
    Clock,
    Calendar,
    CalendarClock,
    Brackets,
    Parens,
    VariableSet,
    VariableGet,
    Template,
    Sliders,
}

/// When a node's inputs are enough to fire it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FireRule {
    /// Every connected input holds a packet of the same pass.
    #[default]
    All,
    /// The first connected input to hold a packet fires it; the rest of the pass is dropped.
    Any,
}

/// Whether a node's firings may overlap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Concurrency {
    /// One firing at a time.
    #[default]
    Serial,
    /// A firing per arrival, running together; what they emit leaves in arrival order.
    Each,
}

/// What a node does to the run's path and passes, which the scheduler reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Role {
    #[default]
    Plain,
    /// Emits on some of its outputs; the ones it leaves end their path with a skip.
    Router,
    /// Opens a pass per item and emits each on its outputs.
    LoopOpen,
    /// Gathers the passes the nearest loop opened back into one packet.
    LoopClose,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PaletteGroup {
    Requests,
    Logic,
    Looping,
    Data,
    Messaging,
    Callbacks,
    Output,
}

/// How the scheduler treats a node (decision 8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Behaviour {
    /// Fires when its inputs hold packets, returns when done.
    Task,
    /// Opened at run start, emits until the run stops; never keeps a run alive past `--idle`.
    Source,
    /// Fires like a task, then waits for a matching item until its own or the run's deadline.
    Await,
    /// Consumes and records; never fires on its own at run start.
    Sink,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortSpec {
    pub id: Text,
    pub label: Text,
    pub role: PortRole,
    pub required: bool,
    /// What its packets hold, for the type mark a card writes after the label.
    #[serde(default)]
    pub shape: ValueShape,
}

/// What a port's packet holds, as far as the descriptor knows before a run. A trigger's is
/// whatever came; its card draws no mark for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ValueShape {
    Object,
    List,
    Text,
    Number,
    #[default]
    Any,
}

impl ValueShape {
    /// A config list entry's own `typeDef.type`, as Postman writes it.
    #[must_use]
    pub fn of_type(name: &str) -> Option<Self> {
        match name {
            "object" => Some(Self::Object),
            "array" => Some(Self::List),
            "string" => Some(Self::Text),
            "number" | "integer" => Some(Self::Number),
            "any" => Some(Self::Any),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PortRole {
    /// Its packet is part of the firing.
    Data,
    /// Its packet only says "go".
    Trigger,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PortSide {
    Input,
    Output,
}

/// Ports named `<prefix>|<id>`, one per entry of something the node points at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicPorts {
    pub side: PortSide,
    pub prefix: Text,
    /// The shape of a port whose entry carries no `typeDef` of its own.
    #[serde(default)]
    pub shape: ValueShape,
    pub source: PortSource,
    /// How an entry says whether it reads a path of its port's packet or holds a value of its
    /// own, for lists whose entries can do either.
    #[serde(default)]
    pub modes: Option<EntryModes>,
}

/// The keys of a config list entry that reads a path of what its port receives, or, unwired,
/// holds a value of its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryModes {
    /// The entry's key naming its mode.
    pub key: Text,
    /// The mode that reads `value` as a path of the port's packet.
    pub reference: Text,
    /// The mode whose `value` is the value itself.
    pub literal: Text,
    /// The entry's key holding the path or the value.
    pub value: Text,
    /// The `type` a new entry is written with.
    pub entry_type: Text,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "from",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum PortSource {
    /// One port per entry of the config list `list`: the entry's `id` names the port, its
    /// `label` key labels it.
    ConfigList { list: Text, label: Text },
    /// The ports of the flow the field `field` names: its Start inputs and its Output outputs.
    ReferencedFlow { field: Text },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldSpec {
    /// The config key the field edits.
    pub key: Text,
    pub label: Text,
    pub kind: FieldKind,
    pub required: bool,
    pub help: Option<Text>,
}

/// The closed set of field editors (decision 7): a new kind picks from these, it never adds one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum FieldKind {
    Text,
    Template,
    Number,
    Duration,
    Bool,
    /// A switch a block may leave unset: then it takes the flow's setting, then the
    /// workspace's, then on, as [`crate::wire::ScriptsWrite`] reads them (record 115). Unset is
    /// no key in the file, never `null`.
    Layered,
    /// One of `options`; `labels`, when given, is how the page names each, in the same order.
    Choice {
        options: List<Text>,
        #[serde(default, skip_serializing_if = "is_empty")]
        labels: List<Text>,
    },
    RequestRef,
    FlowRef,
    EnvironmentRef,
    ConnectionRef,
    Json,
    /// A JSON Schema: JSON the page lists by its top-level properties and can infer from an
    /// example (`FlowSchemaFromExample`).
    Schema,
    /// A script or a query. `lang` is its grammar (`typescript`, `fql`, `json`) unless
    /// `language` names the Choice field that picks it (`ts` or `fql`); with `shown_for`, the
    /// field shows only while that Choice reads it, as Evaluate keeps a script and a query.
    Code {
        lang: Text,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        language: Option<Text>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shown_for: Option<Text>,
    },
    /// A list of entries `{id, <title>, <code>}`, each a titled expression with an output port
    /// of its own: Condition's cases. The grammar is picked as [`FieldKind::Code`]'s.
    CodeList {
        lang: Text,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        language: Option<Text>,
        title: Text,
        code: Text,
    },
    KeyValues,
    PathRef,
    /// A day, `YYYY-MM-DD`, read at midnight UTC.
    Date,
    /// A moment, `YYYY-MM-DDTHH:MM[:SS]`, read as UTC.
    DateTime,
    /// The id of another node of the flow, of type `of`. The engine wires that node's hidden
    /// output `port` to this node's hidden input named after the field, so the named node fires
    /// first and its packet arrives here: how Get Variable reads Create Variable.
    NodeRef {
        of: Text,
        port: Text,
    },
    /// One of the flow's configurations, as `@global/<id>`: the definitions under
    /// `flow.config.definitions`, their values in the file's `lockbox`.
    ConfigRef,
}

fn is_empty(list: &List<Text>) -> bool {
    list.is_empty()
}

#[cfg(feature = "engine")]
pub use engine_traits::*;

#[cfg(feature = "engine")]
mod engine_traits {
    use futures::future::LocalBoxFuture;
    use preman_errors::PremanError;

    use super::KindDescriptor;
    use crate::engine::{Inputs, NodeCtx, NodeError, Ports, WorkspaceView};
    use crate::file::RawNode;

    /// A node type. Adding one is a file under `nodes/` and a line in [`crate::nodes::KINDS`].
    pub trait NodeKind: Sync + 'static {
        fn descriptor(&self) -> &'static KindDescriptor;
        /// Reads the node's config once, before the run. Required fields are checked before this
        /// is called, so a kind only reports what is wrong with a value that is present.
        fn compile(
            &self,
            node: &RawNode,
            ws: &WorkspaceView<'_>,
        ) -> Result<Box<dyn CompiledNode>, PremanError>;
    }

    /// One of a flow's inputs or outputs, as a module node sees it from outside.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct FlowPort {
        /// The entry's id in the nested flow's file.
        pub id: String,
        /// The run input or output key.
        pub key: String,
    }

    /// One node, ready to fire.
    pub trait CompiledNode: Send + Sync {
        /// The node's ports: the descriptor's plus the ones its config grows.
        fn ports(&self) -> Ports;
        /// The name the run log shows when the node has no title of its own.
        fn name(&self) -> Option<String> {
            None
        }
        /// The node is the flow's result: a run that ends before any such node fired is stuck.
        fn is_output(&self) -> bool {
            false
        }
        /// What the node takes from the run's inputs, when it is a flow's start: a module node
        /// grows one input port per entry.
        fn flow_inputs(&self) -> Vec<FlowPort> {
            Vec::new()
        }
        /// What the node returns as the flow's result: a module node grows one output port per
        /// entry.
        fn flow_outputs(&self) -> Vec<FlowPort> {
            Vec::new()
        }
        fn fire<'a>(
            &'a self,
            ctx: &'a NodeCtx,
            inputs: Inputs,
        ) -> LocalBoxFuture<'a, Result<(), NodeError>>;
    }
}
