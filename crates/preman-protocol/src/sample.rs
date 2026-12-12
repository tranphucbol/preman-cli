//! Catalogs to show before there is an engine to build one.

use crate::{
    Catalog, CatalogNode, CatalogNodeKind, CatalogProtocol, DocumentKind, EnginePush, FieldKind, FieldShape,
    MessageFields, MessageShape, NodeDocument, ORDER_STEP, SnapshotEnvironment,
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

#[cfg(test)]
mod tests {
    use super::*;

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
