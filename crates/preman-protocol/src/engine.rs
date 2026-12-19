//! The request half of `protocol.ts`: what the window asks the engine, what it answers, and what
//! it pushes unasked. Documents, field edits, body windows and the method picker's choices are
//! here because the request editor and the response pane read them.

use serde::{Deserialize, Deserializer, Serialize};

use crate::flow::{FlowEnvelope, FlowRunRequest};
use crate::mock::{
    CapturedCall, CodeMockList, CodeMockSettings, CodeMockState, ExampleSource, MockLogRecord, MockSettings, MockState,
    MockStateChange, MockStateValue,
};
use crate::run::{FailureLocation, RunArgs, RunEvent, double_option};
use crate::specs::{CommandFormat, LinkOverrides, ReportFormat, SpecPlan};
use crate::{Catalog, DocumentKind, EngineError, GitStatus, MutateOp};

/// How large one `body-window` is: the stride the windowed viewer walks.
pub const BODY_WINDOW_BYTES: u64 = 64 * 1024;
pub use preman_runner::wire::{BODY_FORMAT_LIMIT_BYTES, BodyHead, BodyMatch, BodyWindow};

/// A connection of `.postman/connections.yaml`, as a SQL request's picker lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SqlConnection {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// `mysql`, `postgres` or `sqlite`; absent while the url's scheme is a `{{variable}}` the
    /// environment does not set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dialect: Option<String>,
    /// The product the url reaches in the environment asked about: a brand slug.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brand: Option<String>,
    /// As written, its password masked.
    pub url: String,
}

/// One `{{token}}` on the way from what a SQL request names to the url it reaches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SqlHop {
    pub token: String,
    pub value: String,
    /// `globals`, `collection` or `environment`.
    pub scope: String,
}

/// Which database a SQL request reaches in an environment, as `sql-target` answers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SqlTarget {
    /// The connection's name once every variable in it resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// `mysql`, `mariadb`, `tidb`, `postgres` or `sqlite`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brand: Option<String>,
    /// The resolved url, its password masked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default)]
    pub hops: Vec<SqlHop>,
    /// Variables no layer sets, so no database is known.
    #[serde(default)]
    pub missing: Vec<String>,
    /// Why no database is known when no unset variable is to blame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// One file of the workspace as the editors read it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeDocument {
    pub node_id: String,
    /// Where the bytes live; a group reads its `.resources/definition.yaml`.
    pub file: String,
    pub kind: DocumentKind,
    /// The file exactly as on disk, for the YAML tab.
    pub text: String,
    /// The parsed document, for the field editors.
    pub data: serde_json::Value,
}

/// One step of a path into a YAML document: a map key or a list index.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PathStep {
    Index(usize),
    Key(String),
}

impl From<&str> for PathStep {
    fn from(key: &str) -> Self {
        Self::Key(key.to_owned())
    }
}

impl From<String> for PathStep {
    fn from(key: String) -> Self {
        Self::Key(key)
    }
}

impl From<usize> for PathStep {
    fn from(index: usize) -> Self {
        Self::Index(index)
    }
}

/// One change to a field. `value` absent deletes the key; `null` is a value like any other.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldEdit {
    pub path: Vec<PathStep>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub value: Option<serde_json::Value>,
}

fn present<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<serde_json::Value>, D::Error> {
    serde_json::Value::deserialize(deserializer).map(Some)
}

/// A request as an open editor has it: the projected document, or the YAML tab's bytes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequestDraft {
    Data { data: serde_json::Value },
    Text { text: String },
}

/// Which layer a variable write lands in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VariableScope {
    Environment,
    Collection,
    Globals,
}

/// A layer the variable editors write to and the value to put there. `environment` and `at` are
/// both sent whichever layer is written: the answer is the re-read view, which needs both.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VariableWrite {
    pub scope: VariableScope,
    pub environment: Option<String>,
    pub at: Option<String>,
    pub key: String,
    pub value: String,
}

/// One scope's variables, lowest precedence first in [`VariableView::layers`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VariableLayer {
    /// `globals`, `collection` or `environment`.
    pub scope: String,
    pub label: String,
    pub file: String,
    pub writable: bool,
    /// Key to value in file order (`serde_json`'s `preserve_order`).
    pub values: serde_json::Map<String, serde_json::Value>,
}

/// What one key resolves to, and the scopes beneath it that it hides.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VariableBinding {
    pub key: String,
    pub value: String,
    pub scope: String,
    pub shadowed: Vec<String>,
}

/// Every persisted variable in play for one environment and one node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VariableView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    pub layers: Vec<VariableLayer>,
    pub bindings: Vec<VariableBinding>,
}

/// A text with its tokens replaced, and the tokens that could not be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextPreview {
    pub text: String,
    pub missing: Vec<String>,
    pub unsupported: Vec<String>,
}

/// Which text an editor holds, so the engine checks it the way the runner reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TextKind {
    GrpcMessage,
    GraphqlVariables,
    HttpJsonBody,
    Script,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProblemSeverity {
    Error,
    Warning,
}

/// One thing wrong with a checked text: `from` and `to` are UTF-16 offsets into it, the units
/// the editor's document counts in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextProblem {
    pub severity: ProblemSeverity,
    pub message: String,
    pub remedy: String,
    pub from: usize,
    pub to: usize,
}

/// A request's input message: every message reachable from `root`, once each by full name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageShape {
    pub root: String,
    pub messages: std::collections::BTreeMap<String, MessageFields>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageFields {
    pub fields: Vec<FieldShape>,
}

/// One field, keyed as Send reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldShape {
    pub key: String,
    pub kind: FieldKind,
    pub repeated: bool,
    pub map: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oneof: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldKind {
    String,
    Bytes,
    Bool,
    Number,
    Int64,
    Message,
    Enum,
}

/// One method the picker offers, with what writing it into a request needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MethodChoice {
    /// `pkg.Service.Method`, as `methodPath` is written.
    pub method_path: String,
    pub service_name: String,
    pub method_name: String,
    pub spec: String,
    pub spec_label: String,
    pub request_type: String,
    pub response_type: String,
    pub streaming: bool,
    /// The client sends a stream: `client stream`, or `bidi stream` with `response_stream`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub request_stream: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub response_stream: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_location: Option<String>,
    /// From a `.proto` that `.postman/resources.yaml` does not declare: the request's own
    /// `schema.location`, or one found in a workspace that declares none. Choosing it offers to
    /// declare the file (record 084).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub undeclared: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MethodChoices {
    pub methods: Vec<MethodChoice>,
    pub warnings: Vec<String>,
    /// Every proto the methods were read from, in the order read, with how each stood: the
    /// picker groups by it and shows a failure in its own row rather than a window banner.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub protos: Vec<MethodSource>,
    /// Set when the methods are a reflected request's server's: who was asked, and why it gave
    /// none when it did not answer (plan 037, D18).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reflection: Option<ReflectionSource>,
}

/// The server a request that uses `schema: {source: reflection}` was asked for its methods.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReflectionSource {
    /// `host:port`, as the request's url resolves with the active environment.
    pub authority: String,
    /// Why the server gave no methods: Send's own failure, with its hint in `details`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<SchemaFailure>,
}

/// Why a proto is in the picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProtoOrigin {
    /// `.postman/resources.yaml` declares it.
    Declared,
    /// The request's own `schema.location`, undeclared.
    Request,
    /// The workspace declares no proto, and a bounded walk of its checkout found this one.
    Found,
}

/// One proto the picker read: how many methods it gave, or why it gave none, in the Protos pane's
/// own words for a spec, so a failure reads the same in both.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MethodSource {
    pub spec_label: String,
    pub origin: ProtoOrigin,
    pub health: crate::SpecHealth,
}

/// Where a request's `.proto` stands, as the method bar's proto chip paints it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SchemaHealth {
    /// `schema.location` loads.
    Ok,
    /// `schema.location` names a file that is not there.
    Missing,
    /// The file is there and does not load: a parse error, a missing import.
    Broken,
    /// No `schema.location`: the embedded `methodDescriptor` is the schema.
    Descriptor,
    /// Neither a `schema.location` nor a `methodDescriptor`.
    None,
}

/// Why a request's `.proto` cannot be used, as Send says it, with the place it points at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaFailure {
    pub message: String,
    pub details: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<FailureLocation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
}

/// A request's schema: the `.proto` it names, how that stands, and what it defines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaDescription {
    pub health: SchemaHealth,
    /// `schema.location` as written, or as it is to be written for a chosen file (record 084).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    /// The absolute path Send resolves it to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// That file relative to the workspace root, or absolute when it is outside it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// `.postman/resources.yaml` declares the file.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub declared: bool,
    /// The file is missing or broken and the embedded descriptor is what Send uses.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fallback: bool,
    /// `pkg.Service.Method` of the schema Send would use.
    pub methods: Vec<String>,
    /// Those of `methods` that take a stream of messages, client or bidi: the message editor
    /// says an array sends each item, and Send keeps such a stream open for more.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub request_streams: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<SchemaFailure>,
}

/// What the window asks the engine, with the id its answer carries back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineRequest {
    pub id: u64,
    #[serde(flatten)]
    pub call: EngineCall,
}

/// The request kinds the panes use. `phases` is left out: it is a performance instrument, not
/// something a pane reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum EngineCall {
    Catalog,
    ReadNode {
        node_id: String,
    },
    WriteNode {
        node_id: String,
        edits: Vec<FieldEdit>,
    },
    WriteText {
        node_id: String,
        text: String,
    },
    Mutate {
        op: MutateOp,
    },
    Run {
        args: RunArgs,
    },
    Cancel {
        run_id: String,
    },
    /// Sends `message`, the message editor's text, into the open stream of an interactive run:
    /// one message, or each item of an array. A bad message fails this call, not the stream.
    StreamSend {
        run_id: String,
        message: String,
    },
    /// Half-closes the open stream of an interactive run: End streaming.
    StreamClose {
        run_id: String,
    },
    /// The declared methods; with a node, also those of its own `schema.location` when it is
    /// undeclared, read from `draft` when the tab has unsaved edits.
    ListMethods {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        draft: Option<RequestDraft>,
    },
    /// The request's `.proto` as the method bar shows it: read from `draft` when the tab has
    /// unsaved edits, or `proto` instead, a file just chosen for it, with the location to write.
    DescribeSchema {
        node_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        draft: Option<RequestDraft>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        proto: Option<String>,
    },
    /// With `node_id`, a message for that request's method from the schema Send would use: the
    /// saved request, or `draft` when the tab has unsaved edits (record 084). Without it, a
    /// message for `method_path` from the declared specs, looked at from `at`: the form Electron
    /// answered, kept for its recording.
    MessageSkeleton {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        method_path: Option<String>,
        environment: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        draft: Option<RequestDraft>,
    },
    /// The request's input message as the message editor's list walks it: fields and enum values,
    /// from the schema `MessageSkeleton` would build from, read from `draft` when the tab has one.
    MessageShape {
        node_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        draft: Option<RequestDraft>,
        /// Resolves the server's address of a request that uses reflection.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        environment: Option<String>,
    },
    /// The methods the server of a request that uses reflection serves, as `MethodChoices` with
    /// `reflection` set: asked through `args` as Send would resolve them, draft included, no
    /// script run. The answer is the engine process's cache (D19) unless `fresh` asks again.
    ReflectMethods {
        args: RunArgs,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        fresh: bool,
    },
    /// What Send or `preman lint` would find wrong in `text`, read as `check` says: the editor
    /// underlines it while the text is still being typed. `check`, not `kind`: `kind` is the tag.
    CheckText {
        check: TextKind,
        text: String,
    },
    GitStatus,
    /// `at` is the node looked from: its collection's variables are a layer.
    Variables {
        environment: Option<String>,
        at: Option<String>,
    },
    /// Every `{{$name}}` generator the engine runs, `$` included: what a template's list offers
    /// after `{{$`. Names only; a generator has no value until it runs.
    DynamicVariables,
    WriteVariable {
        write: VariableWrite,
    },
    /// `write`, then the same key removed from `from`, which reads `environment` and `at` off
    /// the write: moving a value out of the layer that wins.
    MoveVariable {
        write: VariableWrite,
        from: VariableScope,
    },
    /// What `text` would become on the next run.
    Preview {
        text: String,
        environment: Option<String>,
        at: Option<String>,
    },
    /// `Preview` for each of `texts`, answered in order: a request's params in one round trip.
    PreviewMany {
        texts: Vec<String>,
        environment: Option<String>,
        at: Option<String>,
    },
    Grep {
        query: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u64>,
    },
    PlanCommand {
        node_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none", with = "double_option")]
        environment: Option<Option<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        draft: Option<RequestDraft>,
    },
    RunReport {
        run_id: String,
        format: ReportFormat,
    },
    /// Which protos this workspace declares, and the shared links they need.
    Specs,
    /// Whether each declared proto compiles, its method count, the requests that read it and its
    /// import roots, in `Specs`' order. `fresh` compiles every spec again instead of trusting the
    /// cache, for an import edited since.
    ProtoHealth {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        fresh: bool,
    },
    CollectProtos {
        dir: String,
    },
    /// What declaring `files` would write, without writing it.
    PlanSpecs {
        files: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        overrides: Option<LinkOverrides>,
        /// Link protos in the workspace's own checkout too; off, they are declared relative
        /// (record 087).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        links: bool,
    },
    PlanConversion {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        overrides: Option<LinkOverrides>,
        /// Move the specs in the workspace's own checkout onto links too.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        links: bool,
    },
    ApplySpecs {
        plan: SpecPlan,
    },
    RemoveSpec {
        declared: String,
    },
    /// Declare a spec on a link into the workspace's own checkout relative again, and point the
    /// requests that name it through the link at it from their own folder. Answers the view.
    UnlinkSpec {
        declared: String,
    },
    /// Declare `dir` as an include dir in `.postman/preman.yaml` (record 090). Answers the view.
    AddIncludeDir {
        dir: String,
    },
    /// Undeclare the include dir written as `declared`. Answers the view.
    RemoveIncludeDir {
        declared: String,
    },
    /// What importing a pasted cURL or grpcurl command would write, without writing it.
    PlanImport {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<CommandFormat>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_id: Option<String>,
    },
    LinkCheckout {
        name: String,
        target: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repoint: Option<bool>,
    },
    BodyHead {
        handle: String,
    },
    BodyWindow {
        handle: String,
        offset: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        length: Option<u64>,
    },
    BodySearch {
        handle: String,
        query: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u64>,
    },
    BodyFormat {
        handle: String,
    },
    BodyRelease {
        handle: String,
    },
    /// The topics of the brokers a Kafka request names, with their partition counts: a
    /// `Vec<KafkaTopic>`. Read through `args` as Send would resolve them, draft included; no
    /// script runs.
    KafkaTopics {
        args: RunArgs,
    },
    /// Up to `limit` records of the read `handle` that came before `before`, newest first: a
    /// `KafkaRows`. `BodyRelease` lets the read go.
    KafkaRows {
        handle: String,
        before: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u64>,
    },
    /// One record of the read `handle` whole, read back from its spill when the preview was cut.
    KafkaRecord {
        handle: String,
        seq: u64,
    },
    /// The connections `.postman/connections.yaml` names, for a SQL request's picker: a
    /// `Vec<SqlConnection>` (record 131), each url read in `environment` to name its product.
    SqlConnections {
        environment: Option<String>,
        at: Option<String>,
    },
    /// Which database the request at `at`, naming `connection`, reaches in `environment`: a
    /// `SqlTarget`. The engine resolves the variables; the page never does.
    SqlTarget {
        connection: String,
        environment: Option<String>,
        at: Option<String>,
    },
    /// The brand every SQL request of the workspace reaches in `environment`, for the sidebar
    /// and the tabs while they draw logos: node id to brand slug, `null` where none is known.
    SqlBrands {
        environment: Option<String>,
    },
    /// `text`, a SQL request's query or the part of it selected, laid out for the database the
    /// request at `at`, naming `connection`, reaches in `environment` (record 133). The answer is
    /// the formatted text; an error says why the text was left as it is.
    SqlFormat {
        text: String,
        connection: String,
        environment: Option<String>,
        at: Option<String>,
    },
    /// Ends the transaction a SQL run from the editor left open: commits it when `commit`, rolls
    /// it back otherwise. The answer is the transaction as it ended, `"committed"` or
    /// `"rolled-back"`.
    SqlFinish {
        hold_id: u64,
        commit: bool,
    },
    /// Every connection read in `environment`, for the sidebar and the picker: a
    /// `Vec<ConnectionPlace>` (record 134).
    SqlConnectionPlaces {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        environment: Option<String>,
    },
    /// One connection as its tab edits it: a `ConnectionDetail`.
    SqlConnectionRead {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        environment: Option<String>,
    },
    /// Creates the connection, or writes it over `previous`, renaming it when the names differ.
    /// Only the edited values change in the file (record 069).
    SqlConnectionSave {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        previous: Option<String>,
        name: String,
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    /// A copy of the connection under a free name, which is the answer.
    SqlConnectionDuplicate {
        name: String,
    },
    SqlConnectionDelete {
        name: String,
    },
    /// Connects once to `url` read in `environment`, reads the version and closes: a
    /// `ConnectionTest`.
    SqlConnectionTest {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        environment: Option<String>,
    },
    /// The SQL requests that reach the connection in `environment`: a `Vec<ConnectionUse>`.
    SqlConnectionUsedBy {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        environment: Option<String>,
    },
    /// Moves the literal password of `url`, the url the tab of `name` holds, into the personal
    /// `environment`: a [`crate::connection::MovedPassword`], whose url the tab writes back.
    SqlConnectionMovePassword {
        name: String,
        url: String,
        environment: String,
    },
    /// Where each `{{variable}}` of `url` takes its value in `environment`: a
    /// `Vec<`[`crate::connection::VariableSource`]`>`.
    SqlConnectionSources {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        environment: Option<String>,
    },
    /// Every node kind preman runs, as the palette and the inspector draw them: a
    /// `Vec<KindDescriptor>`.
    FlowKinds,
    /// A draft 2020-12 JSON Schema that the pasted example satisfies, for Validate's
    /// `Generate from example`; an example that is not JSON is this call's error.
    FlowSchemaFromExample {
        json: String,
    },
    /// Sets whether request blocks' scripts may update the environment for the flow at `flow`
    /// (its file's path from the workspace root), in `.postman/preman.yaml` (record 115). `None`
    /// takes the setting away. The answer is the flow's `ScriptsWrite` as it now reads.
    FlowScriptsWrite {
        flow: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<bool>,
    },
    /// What `.postman/preman.yaml` says for every flow of the workspace: a `FlowDefaults`.
    FlowDefaults,
    /// Sets the workspace's flow defaults, as Settings > Flows edits them; `None` takes a setting
    /// away. The answer is the `FlowDefaults` as they now read.
    SetFlowDefaults {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scripts_write: Option<bool>,
    },
    /// Compiles the flow and starts it; a flow that does not compile is this call's error. The
    /// answer is a `RunAcknowledgement`; the run's events arrive as `flow-event` pushes and end
    /// with one `flow-done`.
    FlowRun {
        args: FlowRunRequest,
    },
    /// Stops a flow run; its `run-end` says the user cancelled it.
    FlowCancel {
        run_id: String,
    },
    /// Starts the workspace's mock server (record 122). `remembered` says the port came from the
    /// shell's memory rather than the user's typing: busy, it gives way to one the OS picks once.
    /// The answer is the `MockState` it ends in; a start that fails is a `failed` state, not an
    /// error.
    MockStart {
        settings: MockSettings,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        remembered: bool,
    },
    /// Stops it, letting calls in flight finish; the answer is the `MockState`, `stopped`.
    MockStop,
    /// The state and the latest session's calls: a `MockStatus`.
    MockStatus,
    /// The routes a listener answers with, the running one's when it listens, else read now with
    /// variables from `environment`: a `MockRouteTable`.
    MockRoutes {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        environment: Option<String>,
    },
    /// One call of the latest session, whole but for bodies past `MOCK_PREVIEW_BYTES`: a
    /// `CapturedCall`.
    MockCall {
        // Not `id`: the request around the call already has one.
        call_id: u64,
    },
    /// Forgets the latest session's calls; history keeps its rows.
    MockClear,
    /// Writes a new example of the HTTP request `node_id`, named `name`, from `from`: the one
    /// workspace write the mock server makes. A taken name is this call's error. The answer is a
    /// `SavedExample`.
    SaveExample {
        node_id: String,
        name: String,
        from: ExampleSource,
    },
    /// The workspace's code mocks under `postman/mocks` (record 126), each with its state: a
    /// `CodeMockList`.
    CodeMocks,
    /// Starts the code mock `mock` (its key). `kept` is the `pm.state` history kept for it, which
    /// the shell fills in; the host tells each change back with a `code-mock-state-changed` push.
    /// The answer is the `CodeMockState` it ends in.
    CodeMockStart {
        mock: String,
        settings: CodeMockSettings,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        remembered: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        kept: Vec<MockStateValue>,
    },
    /// Stops it; the answer is its `CodeMockState`, `stopped`.
    CodeMockStop {
        mock: String,
    },
    /// Its state, the latest session's calls and its log lines: a `CodeMockStatus`.
    CodeMockStatus {
        mock: String,
    },
    /// One call of its latest session, bodies cut at `MOCK_PREVIEW_BYTES`: a `CapturedCall`.
    CodeMockCall {
        mock: String,
        call_id: u64,
    },
    /// Forgets its latest session's calls and log lines; history keeps its rows.
    CodeMockClear {
        mock: String,
    },
    /// Its `pm.state` values, of `session` or of every session, as `MockStateValue`s; `null`
    /// when it does not run, and the shell answers from history.
    CodeMockStateRead {
        mock: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
    },
    /// Deletes one value; answers whether it was there, `null` when the mock does not run.
    CodeMockStateDelete {
        mock: String,
        session: String,
        key: String,
    },
    /// Empties `session`, or every session; `null` when the mock does not run.
    CodeMockStateClear {
        mock: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
    },
    /// A scenario's script, the default's without `scenario`: a `CodeMockSource`.
    CodeMockSource {
        mock: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scenario: Option<String>,
    },
    /// Writes a scenario's script whole; a running mock reloads it. The answer is the
    /// `CodeMockSource` written.
    CodeMockSave {
        mock: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scenario: Option<String>,
        text: String,
    },
    /// Makes `postman/mocks/<slug>/` with a `config.yaml` and a `default.js` Postman reads: the
    /// answer is the new `CodeMock`.
    CodeMockCreate {
        name: String,
    },
    /// Adds a scenario to the mock's `config.yaml`, its script a copy of the default's, as
    /// Postman does: the answer is the `CodeMock` as it now reads.
    CodeMockAddScenario {
        mock: String,
        name: String,
    },
}

/// The answer to one request: `{id, ok: true, data}` or `{id, ok: false, error}`. `data`'s shape
/// is the request kind's (`EngineResults` in the TypeScript), read by whoever asked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum EngineResponse {
    Ok { id: u64, ok: True, data: serde_json::Value },
    Err { id: u64, ok: False, error: EngineError },
}

impl EngineResponse {
    pub fn ok<T: Serialize>(id: u64, data: &T) -> Self {
        match serde_json::to_value(data) {
            Ok(data) => Self::Ok { id, ok: True, data },
            Err(error) => Self::Err {
                id,
                ok: False,
                error: EngineError {
                    message: error.to_string(),
                    details: Vec::new(),
                    exit_code: 1,
                },
            },
        }
    }

    pub fn err(id: u64, error: EngineError) -> Self {
        Self::Err { id, ok: False, error }
    }

    /// The answer read as the type its request kind resolves to.
    pub fn into_result<T: serde::de::DeserializeOwned>(self) -> Result<T, EngineError> {
        match self {
            Self::Ok { data, .. } => serde_json::from_value(data).map_err(|error| EngineError {
                message: format!("unreadable answer: {error}"),
                details: Vec::new(),
                exit_code: 1,
            }),
            Self::Err { error, .. } => Err(error),
        }
    }
}

/// The literal `true` of a successful answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct True;
/// The literal `false` of a failed answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct False;

macro_rules! literal {
    ($name:ident, $value:literal) => {
        impl Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_bool($value)
            }
        }
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                if bool::deserialize(deserializer)? == $value {
                    Ok(Self)
                } else {
                    Err(serde::de::Error::custom(concat!("expected ", stringify!($value))))
                }
            }
        }
    };
}
literal!(True, true);
literal!(False, false);

/// What the engine sends unasked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "push", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum EnginePush {
    RunEvent {
        event: RunEvent,
    },
    /// The terminal signal for a run, and the only one that always arrives.
    RunDone {
        run_id: String,
        warnings: Vec<String>,
        cancelled: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<EngineError>,
    },
    /// A flow run's events in order, gathered for up to 50 ms so a busy run paints once a frame.
    FlowEvent {
        events: Vec<FlowEnvelope>,
    },
    /// The terminal signal for a flow run, after its last `flow-event`; `error` only when the run
    /// failed before it could say why in a `run-end`.
    FlowDone {
        run_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<EngineError>,
    },
    Catalog {
        catalog: Catalog,
    },
    ExternalChange {
        node_ids: Vec<String>,
    },
    GitStatus {
        status: GitStatus,
    },
    Degraded {
        message: String,
    },
    /// The mock server's state after it changed: started, stopped, failed or reloaded.
    MockState {
        state: MockState,
    },
    /// Calls the mock server received, gathered for up to 32 ms (record 052). From the host they
    /// carry their bodies, which the shell keeps in history; the window gets them without.
    MockCalls {
        session: String,
        calls: Vec<CapturedCall>,
    },
    /// The workspace's code mocks after a change to `postman/mocks` or to one's state.
    CodeMocks {
        list: CodeMockList,
    },
    /// One code mock's state after it changed.
    CodeMockState {
        mock: String,
        state: CodeMockState,
    },
    /// Calls one code mock received, gathered as `mock-calls` are.
    CodeMockCalls {
        mock: String,
        session: String,
        calls: Vec<CapturedCall>,
    },
    /// Lines one code mock wrote outside a call, gathered as its calls are.
    CodeMockLogs {
        mock: String,
        records: Vec<MockLogRecord>,
    },
    /// A change to one code mock's `pm.state`, which the shell keeps in history.
    CodeMockStateChanged {
        mock: String,
        change: MockStateChange,
    },
}
