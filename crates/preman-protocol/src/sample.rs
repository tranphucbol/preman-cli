//! Catalogs to show before there is an engine to build one.

use crate::mock::{
    AmbiguousCandidate, AnswerKind, BodyEncoding, CapturedCall, CapturedHeader, CapturedResponse, MOCK_PREVIEW_BYTES,
    MockConflict, MockRoute, MockRouteExample, MockRouteTable, MockSettings, MockState, MockStatus, SavedExample,
    mock_summary,
};
use crate::{
    Catalog, CatalogNode, CatalogNodeKind, CatalogProtocol, DocumentKind, EnginePush, FieldKind, FieldShape,
    MessageFields, MessageShape, NodeDocument, ORDER_STEP, SnapshotEnvironment, VariableBinding, VariableLayer,
    VariableView,
};

/// What `scripts/fixtures.ts` writes in place of the machine's absolute root.
pub const ROOT: &str = "/workspace";
/// The size `docs/performance.md` measures the sidebar at.
pub const BIG_REQUESTS: usize = 5000;

const WS: &str = include_str!("../fixtures/ws.catalog.json");
const HTTP_WS: &str = include_str!("../fixtures/http-ws.catalog.json");

// The shape of `tests/support/big-workspace.ts`, constant for constant.
const REQUESTS_PER_FOLDER: usize = 10;
const FOLDERS_PER_COLLECTION: usize = 5;
const HTTP_EVERY: usize = 2;
const WORKSPACE_ID: &str = "99999999-8888-7777-6666-555555555555";
const ENVIRONMENT_NAME: &str = "PERF";
const ENVIRONMENT_KEYS: [&str; 4] = ["grpc_url", "http_url", "greeting", "trans_id"];
const COLLECTIONS_DIR: &str = "postman/collections";
const ENVIRONMENTS_DIR: &str = "postman/environments";
const REQUEST_SUFFIX: &str = ".request.yaml";
const ENVIRONMENT_SUFFIX: &str = ".environment.yaml";
const GRPC_LABEL: &str = "Measure";
const HTTP_LABEL: &str = "POST";

/// A sample by name: `ws` (tests/fixtures/ws), `http-ws` (tests/fixtures/http-ws), `flows`
/// (tests/fixtures/http-ws with its flows), `responses` (see [`responses`]), `big` (5000
/// generated requests) or `big:N` (N of them). `None` for anything else.
pub fn named(name: &str) -> Option<Catalog> {
    match name {
        "ws" => serde_json::from_str(WS).ok(),
        "http-ws" => serde_json::from_str(HTTP_WS).ok(),
        "flows" => serde_json::from_str(FLOWS).ok(),
        "big" => Some(big(BIG_REQUESTS)),
        "responses" => Some(responses()),
        _ => name.strip_prefix("big:")?.parse().ok().map(big),
    }
}

fn pad(index: usize) -> String {
    format!("{index:04}")
}

#[expect(
    clippy::cast_precision_loss,
    reason = "orders stay far below 2^53 for any workspace a window can list"
)]
fn slot(index: usize) -> f64 {
    (index + 1) as f64 * ORDER_STEP
}

fn group(
    id: String,
    kind: CatalogNodeKind,
    name: String,
    parent_id: Option<String>,
    depth: u32,
    index: usize,
) -> CatalogNode {
    CatalogNode {
        file: format!("{ROOT}/{id}"),
        id,
        kind,
        name,
        parent_id,
        depth,
        order: slot(index),
        protocol: None,
        label: None,
        auth: None,
    }
}

/// What `buildCatalog` returns for `writeBigWorkspace(requests)`, with its root at `ROOT`.
pub fn big(requests: usize) -> Catalog {
    let folders = requests.div_ceil(REQUESTS_PER_FOLDER);
    let collections = folders.div_ceil(FOLDERS_PER_COLLECTION);
    let mut nodes = Vec::with_capacity(requests + folders + collections);
    for collection in 0..collections {
        let collection_name = format!("Collection {}", pad(collection));
        let collection_id = format!("{COLLECTIONS_DIR}/{collection_name}");
        nodes.push(group(
            collection_id.clone(),
            CatalogNodeKind::Collection,
            collection_name,
            None,
            0,
            collection,
        ));
        let first_folder = collection * FOLDERS_PER_COLLECTION;
        for folder in first_folder..folders.min(first_folder + FOLDERS_PER_COLLECTION) {
            let folder_name = format!("Folder {}", pad(folder));
            let folder_id = format!("{collection_id}/{folder_name}");
            nodes.push(group(
                folder_id.clone(),
                CatalogNodeKind::Folder,
                folder_name,
                Some(collection_id.clone()),
                1,
                folder,
            ));
            let first_request = folder * REQUESTS_PER_FOLDER;
            for request in first_request..requests.min(first_request + REQUESTS_PER_FOLDER) {
                let name = format!("Request {}", pad(request));
                let id = format!("{folder_id}/{name}{REQUEST_SUFFIX}");
                let http = request % HTTP_EVERY != 0;
                nodes.push(CatalogNode {
                    file: format!("{ROOT}/{id}"),
                    id,
                    kind: CatalogNodeKind::Request,
                    name,
                    parent_id: Some(folder_id.clone()),
                    depth: 2,
                    order: slot(request),
                    protocol: Some(if http {
                        CatalogProtocol::Http
                    } else {
                        CatalogProtocol::Grpc
                    }),
                    label: Some(if http { HTTP_LABEL } else { GRPC_LABEL }.to_owned()),
                    auth: None,
                });
            }
        }
    }
    let environment = format!("{ENVIRONMENTS_DIR}/{ENVIRONMENT_NAME}{ENVIRONMENT_SUFFIX}");
    Catalog {
        root: ROOT.to_owned(),
        revision: 1,
        workspace_id: Some(WORKSPACE_ID.to_owned()),
        environments: vec![SnapshotEnvironment {
            file: format!("{ROOT}/{environment}"),
            id: environment,
            name: ENVIRONMENT_NAME.to_owned(),
            keys: ENVIRONMENT_KEYS.map(str::to_owned).to_vec(),
            personal: false,
        }],
        specs: Vec::new(),
        nodes,
    }
}

/// The `responses` sample: one collection whose requests answer with what the fixture workspaces
/// cannot, a body of `LARGE_BODY_BYTES` and an event stream. The shell's stub engine knows them by
/// these ids.
pub fn responses() -> Catalog {
    let collection = RESPONSES_COLLECTION.to_owned();
    let mut nodes = vec![group(
        collection.clone(),
        CatalogNodeKind::Collection,
        RESPONSES_NAME.to_owned(),
        None,
        0,
        0,
    )];
    for (index, (name, method)) in RESPONSES_REQUESTS.iter().enumerate() {
        let id = format!("{collection}/{name}{REQUEST_SUFFIX}");
        nodes.push(CatalogNode {
            file: format!("{ROOT}/{id}"),
            id,
            kind: CatalogNodeKind::Request,
            name: (*name).to_owned(),
            parent_id: Some(collection.clone()),
            depth: 1,
            order: slot(index),
            protocol: Some(CatalogProtocol::Http),
            label: Some((*method).to_owned()),
            auth: None,
        });
    }
    Catalog {
        root: ROOT.to_owned(),
        revision: 1,
        workspace_id: None,
        environments: Vec::new(),
        specs: Vec::new(),
        nodes,
    }
}

/// The `responses` request whose body is `LARGE_BODY_BYTES` of JSON.
pub const LARGE_BODY_ID: &str = "postman/collections/responses/Large Body.request.yaml";
/// The `responses` request that answers with `text/event-stream`.
pub const EVENT_STREAM_ID: &str = "postman/collections/responses/Event Stream.request.yaml";
/// The `responses` request whose stream is longer than the frame list paints at once.
pub const LONG_STREAM_ID: &str = "postman/collections/responses/Long Stream.request.yaml";
/// What `docs/performance.md` opens a large response at.
pub const LARGE_BODY_BYTES: usize = 5 * 1024 * 1024;
const RESPONSES_COLLECTION: &str = "postman/collections/responses";
const RESPONSES_NAME: &str = "responses";
const RESPONSES_REQUESTS: [(&str, &str); 4] = [
    ("Large Body", "GET"),
    ("Event Stream", "GET"),
    ("Long Stream", "GET"),
    ("Created", "POST"),
];

/// Every recorded engine push, in order: `scripts/run-events.ts` ran real requests through
/// `runSelection` and wrote what the engine would have sent the window.
pub fn recorded_pushes() -> Vec<EnginePush> {
    RUN_EVENTS
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

const RUN_EVENTS: &str = include_str!("../fixtures/run-events.jsonl");

/// The `flows` sample's catalog, its flow documents and the kinds an engine answers with: what
/// the engine builds for tests/fixtures/http-ws with its root at `ROOT`. The desktop's
/// `flows::tests` compares them to the engine and rewrites them when `PREMAN_WRITE_SAMPLES` is set.
pub const FLOWS_CATALOG_FILE: &str = "fixtures/flows.catalog.json";
pub const FLOW_DOCUMENTS_FILE: &str = "fixtures/flow-documents.jsonl";
pub const FLOW_KINDS_FILE: &str = "fixtures/flow-kinds.json";
const FLOWS: &str = include_str!("../fixtures/flows.catalog.json");
const FLOW_DOCUMENTS: &str = include_str!("../fixtures/flow-documents.jsonl");
const FLOW_KINDS: &str = include_str!("../fixtures/flow-kinds.json");
/// One run of `login-profile.flow` as `preman flow run --log` wrote it against a local server:
/// every node fires once and the run completes. Its run id is `SAMPLE_FLOW_RUN_ID`.
const FLOW_EVENTS: &str = include_str!("../fixtures/flow-events.jsonl");
/// The flow `FLOW_EVENTS` is a run of.
pub const SAMPLE_FLOW_ID: &str = "postman/flows/login-profile.flow";
pub const SAMPLE_FLOW_RUN_ID: &str = "flow-sample";

/// The connections the sample workspace would name, as `sql-connections` answers.
pub fn sql_connections() -> Vec<crate::SqlConnection> {
    vec![
        crate::SqlConnection {
            name: "orders_db".to_owned(),
            label: Some("Orders on QC".to_owned()),
            dialect: Some("mysql".to_owned()),
            brand: Some("mysql".to_owned()),
            url: "mysql://app:•••••@orders-qc.db.internal:3306/orders".to_owned(),
        },
        crate::SqlConnection {
            name: "ledger".to_owned(),
            label: None,
            dialect: Some("postgres".to_owned()),
            brand: Some("postgres".to_owned()),
            url: "postgres://reader:•••••@ledger-qc.db.internal:5432/ledger".to_owned(),
        },
    ]
}

/// What `sql-target` answers for `connection` in the sample workspace, which sets no variables:
/// a listed name reaches its url, anything else reaches nothing.
pub fn sql_target(connection: &str) -> crate::SqlTarget {
    let Some(listed) = sql_connections().into_iter().find(|listed| listed.name == connection) else {
        return crate::SqlTarget::default();
    };
    crate::SqlTarget {
        connection: Some(listed.name),
        label: listed.label,
        brand: listed.brand,
        url: Some(listed.url),
        ..crate::SqlTarget::default()
    }
}

/// The sample's connections read in an environment, as `sql-connection-places` answers.
pub fn sql_connection_places() -> Vec<crate::connection::ConnectionPlace> {
    sql_connections()
        .into_iter()
        .map(|connection| crate::connection::ConnectionPlace {
            place: crate::connection::url::parse(&connection.url).map(|parts| format!("{}:{}", parts.host, parts.port)),
            database: connection.dialect,
            name: connection.name,
            label: connection.label,
            url: connection.url,
            missing: Vec::new(),
        })
        .collect()
}

/// One sample connection as its tab reads it; the sample keeps no password.
pub fn sql_connection(name: &str) -> Option<crate::connection::ConnectionDetail> {
    sql_connections()
        .into_iter()
        .find(|connection| connection.name == name)
        .map(|connection| crate::connection::ConnectionDetail {
            name: connection.name,
            label: connection.label,
            url: connection
                .url
                .replace(crate::connection::url::MASKED_PASSWORD, "{{ordersPw}}"),
            variables: Vec::new(),
        })
}

/// What a test of any url finds in the sample: a server that answered.
pub fn sql_connection_test(url: &str) -> crate::connection::ConnectionTest {
    crate::connection::ConnectionTest {
        ok: true,
        duration_ms: 38,
        server: Some("MySQL 8.4.13".to_owned()),
        reached: Some(crate::connection::url::masked(url)),
        tls: Some("Off".to_owned()),
        message: None,
        detail: None,
        field: None,
        variable: None,
    }
}

/// The sample moves no file: the url with the variable in the password's place.
pub fn sql_moved_password(name: &str, url: &str) -> crate::connection::MovedPassword {
    let variable = crate::connection::url::password_variable(name);
    let url = match crate::connection::url::parse(url) {
        Some(mut parts) => {
            parts.password = format!("{{{{{variable}}}}}");
            parts.compose()
        }
        None => url.to_owned(),
    };
    crate::connection::MovedPassword { variable, url }
}

/// In the sample every variable of a url is set in the environment, which is personal.
pub fn sql_connection_sources(url: &str, environment: Option<&str>) -> Vec<crate::connection::VariableSource> {
    crate::connection::url::token_names(url)
        .into_iter()
        .map(|token| crate::connection::VariableSource {
            token,
            scope: environment.map(|_| "environment".to_owned()),
            environment: environment.map(str::to_owned),
            personal: environment.is_some(),
        })
        .collect()
}

/// Every kind the engine runs, as `flow-kinds` answers.
pub fn flow_kinds() -> Vec<crate::flow::KindDescriptor> {
    serde_json::from_str(FLOW_KINDS).unwrap_or_default()
}

/// The recorded run of `SAMPLE_FLOW_ID`, its run id replaced by `run_id`.
pub fn recorded_flow_run(run_id: &str) -> Vec<crate::flow::FlowEnvelope> {
    let quoted = format!("\"{SAMPLE_FLOW_RUN_ID}\"");
    let replaced = format!("\"{run_id}\"");
    FLOW_EVENTS
        .lines()
        .filter_map(|line| serde_json::from_str(&line.replace(&quoted, &replaced)).ok())
        .collect()
}

/// The whole of each packet of the recorded run that is longer than its preview: the events
/// name these by a body handle, which a player has to publish before the page reads it.
const FLOW_PACKETS: &str = include_str!("../fixtures/flow-packets.jsonl");

#[derive(serde::Deserialize)]
struct RecordedPacket {
    id: u64,
    data: String,
}

/// The whole JSON of the recorded run's packet `id`, when the run kept it out of its events.
pub fn recorded_flow_packet(id: u64) -> Option<String> {
    FLOW_PACKETS
        .lines()
        .filter_map(|line| serde_json::from_str::<RecordedPacket>(line).ok())
        .find(|packet| packet.id == id)
        .map(|packet| packet.data)
}
const WS_DOCUMENTS: &str = include_str!("../fixtures/ws.documents.jsonl");
const HTTP_WS_DOCUMENTS: &str = include_str!("../fixtures/http-ws.documents.jsonl");
const HTTP_URL: &str = "{{http_url}}";
const GRPC_URL: &str = "{{grpc_url}}";
const SAMPLE_METHOD_PATH: &str = "test.echo.EchoService.Echo";

/// The document `read-node` answers with for `node` of `catalog`: the fixture file as
/// `scripts/fixtures.ts` read it for the two fixture workspaces, and a minimal request of the
/// node's protocol for the generated ones. `None` for a group, or a node of another sample.
pub fn document(catalog: &Catalog, node_id: &str) -> Option<NodeDocument> {
    let node = catalog.nodes.iter().find(|node| node.id == node_id)?;
    if node.kind == CatalogNodeKind::Flow {
        return FLOW_DOCUMENTS
            .lines()
            .filter_map(|line| serde_json::from_str::<NodeDocument>(line).ok())
            .find(|document| document.node_id == node_id && document.file == node.file);
    }
    if node.kind != CatalogNodeKind::Request {
        return None;
    }
    let recorded = [WS_DOCUMENTS, HTTP_WS_DOCUMENTS]
        .into_iter()
        .flat_map(str::lines)
        .filter_map(|line| serde_json::from_str::<NodeDocument>(line).ok())
        .find(|document| document.node_id == node_id && document.file == node.file);
    if recorded.is_some() {
        return recorded;
    }
    let order = node.order;
    let (text, data) = if node.protocol == Some(CatalogProtocol::Grpc) {
        (
            format!(
                "$kind: grpc-request\nurl: \"{GRPC_URL}\"\nmethodPath: {SAMPLE_METHOD_PATH}\nmessage:\n  content: \"{{}}\"\norder: {order}\n"
            ),
            serde_json::json!({
                "$kind": "grpc-request",
                "url": GRPC_URL,
                "methodPath": SAMPLE_METHOD_PATH,
                "message": { "content": "{}" },
                "order": order,
            }),
        )
    } else {
        let method = node.label.clone().unwrap_or_else(|| "GET".to_owned());
        let path = node.name.to_lowercase().replace(' ', "-");
        (
            format!("$kind: http-request\nurl: \"{HTTP_URL}/{path}\"\nmethod: {method}\norder: {order}\n"),
            serde_json::json!({
                "$kind": "http-request",
                "url": format!("{HTTP_URL}/{path}"),
                "method": method,
                "order": order,
            }),
        )
    };
    Some(NodeDocument {
        node_id: node.id.clone(),
        file: node.file.clone(),
        kind: DocumentKind::Request,
        text,
        data,
    })
}

const SHAPE_ROOT: &str = "test.echo.EchoRequest";
const SHAPE_META: &str = "test.echo.Meta";
const SHAPE_ITEM: &str = "test.echo.Item";
/// The root fields a sample message editor offers: a full list, so a keystroke with it open is
/// measured against the most the list draws.
pub const SHAPE_FIELDS: usize = 50;
const SHAPE_MODES: [&str; 4] = ["MODE_UNSPECIFIED", "SUCCEED", "BUSINESS_FAIL", "TRANSPORT_FAIL"];

fn shape_field(key: &str, kind: FieldKind) -> FieldShape {
    FieldShape {
        key: key.to_owned(),
        kind,
        repeated: false,
        map: false,
        message: None,
        values: Vec::new(),
        oneof: None,
    }
}

/// The input `message-shape` answers for every sample gRPC request: Echo's four fields first, so
/// a spec reads the same names as against the real engine, then two nested messages and filler
/// up to [`SHAPE_FIELDS`].
pub fn message_shape() -> MessageShape {
    let mut root = vec![
        shape_field("text", FieldKind::String),
        shape_field("amount", FieldKind::Int64),
        shape_field("trans_id", FieldKind::String),
        FieldShape {
            values: SHAPE_MODES.iter().map(|mode| (*mode).to_owned()).collect(),
            ..shape_field("mode", FieldKind::Enum)
        },
        FieldShape {
            message: Some(SHAPE_META.to_owned()),
            ..shape_field("meta", FieldKind::Message)
        },
        FieldShape {
            repeated: true,
            message: Some(SHAPE_ITEM.to_owned()),
            ..shape_field("items", FieldKind::Message)
        },
    ];
    let filler = SHAPE_FIELDS - root.len();
    root.extend((1..=filler).map(|n| shape_field(&format!("extra_{n:02}"), FieldKind::String)));
    let messages = [
        (SHAPE_ROOT, root),
        (
            SHAPE_META,
            vec![
                shape_field("source", FieldKind::String),
                FieldShape {
                    repeated: true,
                    ..shape_field("tags", FieldKind::String)
                },
            ],
        ),
        (
            SHAPE_ITEM,
            vec![
                shape_field("sku", FieldKind::String),
                shape_field("quantity", FieldKind::Number),
            ],
        ),
    ]
    .into_iter()
    .map(|(name, fields)| (name.to_owned(), MessageFields { fields }))
    .collect();
    MessageShape {
        root: SHAPE_ROOT.to_owned(),
        messages,
        warnings: Vec::new(),
    }
}

/// How many keys the sample's three layers hold together when an environment is chosen: enough
/// that a keystroke with the variable list open is measured against a full list.
pub const SAMPLE_VARIABLES: usize = 200;
/// The stem every filler name starts with, so one typed prefix keeps the list long.
pub const SAMPLE_VARIABLE_STEM: &str = "sample_";
const GLOBALS_SCOPE: &str = "globals";
const COLLECTION_SCOPE: &str = "collection";
const ENVIRONMENT_SCOPE: &str = "environment";
const GLOBALS_FILE: &str = "postman/globals/workspace.globals.yaml";
const COLLECTION_LABEL: &str = "payment";
const COLLECTION_FILE: &str = "postman/collections/payment/.resources/definition.yaml";
/// `greeting` is a global too, so the environment's hides it, as it does in the fixtures.
const GLOBAL_NAMES: [&str; 2] = ["greeting", "global_only"];
const GLOBAL_KEYS: usize = 50;
const COLLECTION_KEYS: usize = 50;

/// One layer's names: the named ones, then filler up to `keys`, each valued `"<label> <name>"`.
fn sample_names(named: &[&str], keys: usize, tag: char) -> Vec<String> {
    let filler = (named.len() + 1..=keys).map(|n| format!("{SAMPLE_VARIABLE_STEM}{tag}{n:03}"));
    named.iter().map(|name| (*name).to_owned()).chain(filler).collect()
}

fn sample_layer(scope: &str, label: &str, file: String, names: &[String]) -> VariableLayer {
    let values = names
        .iter()
        .map(|name| (name.clone(), serde_json::Value::String(format!("{label} {name}"))))
        .collect();
    VariableLayer {
        scope: scope.to_owned(),
        label: label.to_owned(),
        file,
        writable: scope != GLOBALS_SCOPE,
        values,
    }
}

/// What `variables` answers in the sample: globals and a collection always, and the chosen
/// environment's layer when there is one, lowest precedence first. A later layer hides an earlier
/// one and the hidden scopes are listed lowest first, as the engine does; the keys are sorted by
/// byte, which for these names is the order the engine's locale sort gives.
pub fn variables(environment: Option<&str>) -> VariableView {
    let environment_keys = SAMPLE_VARIABLES - GLOBAL_KEYS - COLLECTION_KEYS;
    let mut named = vec![
        (
            GLOBALS_SCOPE,
            GLOBALS_SCOPE.to_owned(),
            format!("{ROOT}/{GLOBALS_FILE}"),
            sample_names(&GLOBAL_NAMES, GLOBAL_KEYS, 'g'),
        ),
        (
            COLLECTION_SCOPE,
            COLLECTION_LABEL.to_owned(),
            format!("{ROOT}/{COLLECTION_FILE}"),
            sample_names(&[], COLLECTION_KEYS, 'c'),
        ),
    ];
    if let Some(name) = environment {
        named.push((
            ENVIRONMENT_SCOPE,
            name.to_owned(),
            format!("{ROOT}/{ENVIRONMENTS_DIR}/{name}{ENVIRONMENT_SUFFIX}"),
            sample_names(&ENVIRONMENT_KEYS, environment_keys, 'e'),
        ));
    }
    let mut bindings: Vec<VariableBinding> = Vec::new();
    for (scope, label, _, names) in &named {
        for key in names {
            let value = format!("{label} {key}");
            match bindings.iter_mut().find(|binding| &binding.key == key) {
                Some(binding) => {
                    let hidden = std::mem::replace(&mut binding.scope, (*scope).to_owned());
                    binding.shadowed.push(hidden);
                    binding.value = value;
                }
                None => bindings.push(VariableBinding {
                    key: key.clone(),
                    value,
                    scope: (*scope).to_owned(),
                    shadowed: Vec::new(),
                }),
            }
        }
    }
    bindings.sort_by(|a, b| a.key.cmp(&b.key));
    let layers = named
        .into_iter()
        .map(|(scope, label, file, names)| sample_layer(scope, &label, file, &names))
        .collect();
    VariableView {
        environment: environment.map(str::to_owned),
        layers,
        bindings,
    }
}

/// The port the mock sample says is busy, so the window's banner can be shown without a socket.
pub const MOCK_BUSY_PORT: u16 = 4010;
const MOCK_ADDRESS: &str = "127.0.0.1:53412";
const MOCK_SESSION: &str = "mock-sample";
const MOCK_AT: u64 = 1_765_634_551_204;
const ADMIN: &str = "postman/collections/admin";

/// The mock server of the `http-ws` sample, listening with a few calls in: what `MockStatus`
/// answers before there is an engine.
pub fn mock_status() -> MockStatus {
    MockStatus {
        state: mock_listening(None),
        calls: mock_calls().into_iter().map(mock_summary).collect(),
    }
}

/// What starting the sample's mock ends in: [`MOCK_BUSY_PORT`] is taken, any other port listens.
pub fn mock_start(settings: &MockSettings) -> MockState {
    match settings.port {
        Some(MOCK_BUSY_PORT) => MockState::Failed {
            message: format!("port {MOCK_BUSY_PORT} is in use"),
            details: vec!["pick another with --port, or --port auto".to_owned()],
            busy_port: Some(MOCK_BUSY_PORT),
        },
        Some(port) => mock_listening(Some(port)),
        None => mock_listening(None),
    }
}

fn mock_listening(port: Option<u16>) -> MockState {
    MockState::Listening {
        address: port.map_or_else(|| MOCK_ADDRESS.to_owned(), |port| format!("127.0.0.1:{port}")),
        session: MOCK_SESSION.to_owned(),
        routes: 4,
        conflicts: 1,
        moved_from: None,
    }
}

/// One of the sample's calls, whole.
pub fn mock_call(id: u64) -> Option<CapturedCall> {
    mock_calls().into_iter().find(|call| call.id == id)
}

/// What Save as example would have written for the sample, which keeps no files.
pub fn saved_example(node_id: &str, name: &str) -> SavedExample {
    let stem = node_id
        .rsplit('/')
        .next()
        .unwrap_or(node_id)
        .trim_end_matches(".request.yaml");
    let dir = node_id.rsplit_once('/').map_or("", |(dir, _)| dir);
    SavedExample {
        file: format!("{dir}/.resources/{stem}.resources/examples/{name}.example.yaml"),
        name: name.to_owned(),
        request: format!("admin/{stem}"),
    }
}

/// The sample's routes: Login's two examples, Profile's, and Side Login and Callback Login both on
/// `GET /profile`, which conflict.
pub fn mock_routes() -> MockRouteTable {
    let route = |method: &str, path: &str, request: &str, examples: &[(&str, u16)]| MockRoute {
        method: method.to_owned(),
        path: path.to_owned(),
        request: format!("admin/{request} (http-request)"),
        request_file: format!("{ADMIN}/{request}.request.yaml"),
        examples: examples
            .iter()
            .map(|(name, status)| MockRouteExample {
                name: (*name).to_owned(),
                status: *status,
                file: format!("{ADMIN}/.resources/{request}.resources/examples/{name}.example.yaml"),
            })
            .collect(),
    };
    let candidate = |request: &str, example: &str| AmbiguousCandidate {
        request: format!("admin/{request} (http-request)"),
        example: example.to_owned(),
    };
    MockRouteTable {
        routes: vec![
            route(
                "POST",
                "/login",
                "Login",
                &[("Signed in", 200), ("Wrong password", 401)],
            ),
            route("GET", "/profile?tab=main", "Profile", &[("Main tab", 200)]),
            route("GET", "/profile", "Side Login", &[("Side", 200)]),
            route("GET", "/profile", "Callback Login", &[("Callback", 200)]),
        ],
        conflicts: vec![MockConflict {
            method: "GET".to_owned(),
            path: "/profile".to_owned(),
            candidates: vec![candidate("Side Login", "Side"), candidate("Callback Login", "Callback")],
        }],
        warnings: Vec::new(),
        without_examples: 5,
    }
}

fn mock_calls() -> Vec<CapturedCall> {
    let example = |request: &str, name: &str| AnswerKind::Example {
        request_file: format!("{ADMIN}/{request}.request.yaml"),
        example_file: format!("{ADMIN}/.resources/{request}.resources/examples/{name}.example.yaml"),
        name: name.to_owned(),
    };
    let json = |text: &str| {
        CapturedResponse::new(
            vec![header("content-type", "application/json")],
            text.as_bytes(),
            MOCK_PREVIEW_BYTES,
        )
    };
    let call = |id: u64,
                offset: u64,
                method: &str,
                target: &str,
                body: &str,
                answer: AnswerKind,
                status: u16,
                response: &str| {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let mut headers = vec![header("host", MOCK_ADDRESS), header("user-agent", "curl/8.7.1")];
        if !body.is_empty() {
            headers.push(header("content-type", "application/json"));
            headers.push(header("content-length", &body.len().to_string()));
        }
        CapturedCall {
            id,
            at: MOCK_AT + offset,
            method: method.to_owned(),
            path: path.to_owned(),
            query: query.to_owned(),
            headers,
            body: body.to_owned(),
            body_encoding: BodyEncoding::Text,
            body_size: body.len() as u64,
            clipped: false,
            remote: format!("127.0.0.1:{}", 61_000 + id),
            answer,
            status,
            duration_ms: 0,
            response: Some(json(response)),
        }
    };
    let ambiguous = AnswerKind::Ambiguous {
        candidates: vec![
            AmbiguousCandidate {
                request: "admin/Side Login (http-request)".to_owned(),
                example: "Side".to_owned(),
            },
            AmbiguousCandidate {
                request: "admin/Callback Login (http-request)".to_owned(),
                example: "Callback".to_owned(),
            },
        ],
    };
    vec![
        call(
            1,
            0,
            "POST",
            "/login",
            r#"{"user":"ada","password":"secret"}"#,
            example("Login", "Signed in"),
            200,
            r#"{"token":"t-1"}"#,
        ),
        call(
            2,
            184,
            "GET",
            "/profile?tab=main",
            "",
            example("Profile", "Main tab"),
            200,
            r#"{"name":"Ada"}"#,
        ),
        call(
            3,
            1_813,
            "GET",
            "/profile",
            "",
            ambiguous,
            500,
            r#"{"error":"2 examples answer GET /profile"}"#,
        ),
        call(
            4,
            9_348,
            "POST",
            "/hooks/payment",
            r#"{"event":"payment.succeeded","transId":"240613000123","amount":150000}"#,
            AnswerKind::NoMatch,
            404,
            r#"{"error":"no example matches POST /hooks/payment"}"#,
        ),
        call(
            5,
            9_886,
            "POST",
            "/login",
            r#"{"user":"ada","password":"wrong"}"#,
            example("Login", "Wrong password"),
            401,
            r#"{"error":"wrong password"}"#,
        ),
    ]
}

fn header(key: &str, value: &str) -> CapturedHeader {
    CapturedHeader {
        key: key.to_owned(),
        value: value.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_an_environment_when_the_sample_variables_are_read_then_three_layers_hold_the_measured_count() {
        let view = variables(Some("LOCAL"));
        let keys: usize = view.layers.iter().map(|layer| layer.values.len()).sum();
        assert_eq!(keys, SAMPLE_VARIABLES);
        assert_eq!(view.bindings.len(), SAMPLE_VARIABLES - 1);
        let greeting = view.bindings.iter().find(|binding| binding.key == "greeting").unwrap();
        assert_eq!(greeting.scope, ENVIRONMENT_SCOPE);
        assert_eq!(greeting.shadowed, vec![GLOBALS_SCOPE.to_owned()]);
    }

    #[test]
    fn given_no_environment_when_the_sample_variables_are_read_then_only_globals_and_the_collection_answer() {
        let view = variables(None);
        let scopes: Vec<&str> = view.layers.iter().map(|layer| layer.scope.as_str()).collect();
        assert_eq!(scopes, [GLOBALS_SCOPE, COLLECTION_SCOPE]);
        let greeting = view.bindings.iter().find(|binding| binding.key == "greeting").unwrap();
        assert_eq!(greeting.scope, GLOBALS_SCOPE);
        assert!(greeting.shadowed.is_empty());
    }

    #[test]
    fn given_the_sample_shape_when_read_then_its_root_has_the_measured_field_count() {
        let shape = message_shape();
        assert_eq!(shape.messages[&shape.root].fields.len(), SHAPE_FIELDS);
        for field in shape.messages.values().flat_map(|message| &message.fields) {
            if let Some(nested) = &field.message {
                assert!(shape.messages.contains_key(nested), "{nested}");
            }
        }
    }

    #[test]
    fn given_the_samples_when_a_request_is_read_then_each_has_a_document() {
        for name in ["ws", "http-ws", "responses", "big:20"] {
            let catalog = named(name).unwrap();
            for node in catalog
                .nodes
                .iter()
                .filter(|node| node.kind == CatalogNodeKind::Request)
            {
                let document = document(&catalog, &node.id).unwrap();
                assert_eq!(document.file, node.file, "{name}");
            }
        }
        let ws = named("ws").unwrap();
        let echo = document(&ws, "postman/collections/payment/Echo.request.yaml").unwrap();
        assert_eq!(echo.data["methodPath"], SAMPLE_METHOD_PATH);
        assert_eq!(document(&ws, "postman/collections/payment"), None);
    }

    #[test]
    fn given_the_recording_when_read_then_every_line_parses() {
        assert_eq!(recorded_pushes().len(), RUN_EVENTS.lines().count());
    }

    #[test]
    fn given_the_flows_sample_when_its_flows_are_read_then_each_has_a_flow_document() {
        let catalog = named("flows").unwrap();
        let flows: Vec<_> = catalog
            .nodes
            .iter()
            .filter(|node| node.kind == CatalogNodeKind::Flow)
            .collect();
        assert!(flows.iter().any(|node| node.id == SAMPLE_FLOW_ID));
        for node in flows {
            let document = document(&catalog, &node.id).unwrap();
            assert_eq!(document.kind, DocumentKind::Flow, "{}", node.id);
            let data: crate::flow::FlowDocument = serde_json::from_value(document.data).unwrap();
            assert!(data.view.is_some(), "{}", node.id);
        }
        assert!(!flow_kinds().is_empty());
    }

    #[test]
    fn given_the_recorded_flow_run_when_read_then_every_line_parses_and_it_ends_with_run_end() {
        let events = recorded_flow_run("flow-7");
        assert_eq!(events.len(), FLOW_EVENTS.lines().count());
        assert!(events.iter().all(|envelope| envelope.run_id == "flow-7"));
        assert!(matches!(
            events.last().map(|envelope| &envelope.event),
            Some(crate::flow::FlowEvent::RunEnd { exit_code: 0, .. })
        ));
    }

    #[test]
    fn given_a_recorded_packet_longer_than_its_preview_when_read_then_its_whole_json_is_kept() {
        let long = recorded_flow_run("flow-7")
            .into_iter()
            .find_map(|envelope| match envelope.event {
                crate::flow::FlowEvent::Emit { packet, .. } if packet.body_handle.is_some() => Some(packet),
                _ => None,
            })
            .unwrap();
        let whole = recorded_flow_packet(long.id).unwrap();
        assert_eq!(whole.len() as u64, long.bytes);
        assert!(whole.starts_with(&long.preview) && whole.len() > long.preview.len());
        assert!(serde_json::from_str::<serde_json::Value>(&whole).is_ok());
    }

    #[test]
    fn given_the_generator_when_compared_to_build_catalog_then_it_is_the_same_catalog() {
        let expected = include_str!("../fixtures/big.catalog.json");
        assert_eq!(serde_json::to_string(&big(120)).unwrap(), expected.trim_end());
    }

    #[test]
    fn given_sample_names_when_resolved_then_each_parses() {
        assert_eq!(named("ws").unwrap().nodes.len(), 7);
        assert!(named("http-ws").is_some());
        assert_eq!(named("big").unwrap().nodes.len(), 5600);
        assert_eq!(named("big:10").unwrap().nodes.len(), 12);
        assert_eq!(named("nope"), None);
        assert_eq!(named("big:x"), None);
    }
}
