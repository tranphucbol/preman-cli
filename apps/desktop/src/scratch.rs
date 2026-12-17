//! Agents' drafts (record 100): what an agent created or edited, kept in the profile and never in
//! the workspace until the user saves it. One folder per workspace holds an index and one
//! `.request.yaml` per draft, so a draft survives a restart and can be read with any editor.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use preman_api::PremanError;
use preman_workspace::collections::{KAFKA_CONSUME_LABEL, KAFKA_PRODUCE_LABEL};
use preman_workspace::paths::{node_id_for, request_path_for};
use preman_yaml::Value as Yaml;
use preman_yaml::parse::{Mode, parse};
use protocol::mock::{AnswerKind, BodyEncoding, CapturedCall};
use protocol::scratch::{SCRATCH_EVENT, ScratchItem, ScratchList};
use protocol::{
    Catalog, CatalogNode, CatalogNodeKind, CatalogProtocol, DocumentKind, EngineCall, EngineError, EngineRequest,
    EngineResponse, MutateOp, NodeDocument, ORDER_ABSENT, RequestKind,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::engine_host::HostCall;
use crate::hosts::{self, Hosts, Reply};
use crate::live::engine_error;

const SCRATCH_DIR: &str = "scratch";
/// The id of the engine calls a save of a new draft makes; nothing waits on it by id.
const PROMOTE_ID: u64 = 1;
const INDEX_FILE: &str = "index.json";
const TEXT_SUFFIX: &str = ".request.yaml";
const PARTIAL_SUFFIX: &str = ".partial";
const HTTP_KIND: &str = "http-request";
const GRPC_KIND: &str = "grpc-request";
const KAFKA_KIND: &str = "kafka-request";
const KAFKA_CONSUMER: &str = "consumer";
const DEFAULT_HTTP_METHOD: &str = "GET";
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

/// What the folder's index keeps of a draft; its text is the file beside it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    node_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    node: Option<CatalogNode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    client: Option<String>,
    at: u64,
    file: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Index {
    root: String,
    items: Vec<Entry>,
}

/// Every workspace's drafts, read from the profile the first time a workspace is asked about.
pub struct Scratch {
    dir: PathBuf,
    loaded: Mutex<HashMap<String, Vec<ScratchItem>>>,
}

impl Scratch {
    pub fn new(profile: &Path) -> Self {
        Self {
            dir: profile.join(SCRATCH_DIR),
            loaded: Mutex::new(HashMap::new()),
        }
    }

    pub fn list(&self, root: &str) -> Vec<ScratchItem> {
        self.with(root, |items| items.clone())
    }

    pub fn get(&self, root: &str, node_id: &str) -> Option<ScratchItem> {
        self.with(root, |items| items.iter().find(|item| item.node_id == node_id).cloned())
    }

    /// Adds the draft, or replaces the one for the same node.
    pub fn put(&self, root: &str, item: ScratchItem) -> io::Result<()> {
        let items = self.with(root, |items| {
            match items.iter_mut().find(|held| held.node_id == item.node_id) {
                Some(held) => *held = item,
                None => items.push(item),
            }
            items.clone()
        });
        self.persist(root, &items)
    }

    pub fn remove(&self, root: &str, node_id: &str) -> io::Result<Option<ScratchItem>> {
        let (removed, items) = self.with(root, |items| {
            let removed = items
                .iter()
                .position(|item| item.node_id == node_id)
                .map(|at| items.remove(at));
            (removed, items.clone())
        });
        if removed.is_some() {
            self.persist(root, &items)?;
        }
        Ok(removed)
    }

    fn with<T>(&self, root: &str, work: impl FnOnce(&mut Vec<ScratchItem>) -> T) -> T {
        let mut loaded = self.loaded.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let items = loaded.entry(root.to_owned()).or_insert_with(|| self.read(root));
        work(items)
    }

    fn folder(&self, root: &str) -> PathBuf {
        self.dir.join(format!("{:016x}", fnv(root)))
    }

    /// A folder that cannot be read holds no drafts: the app opens without them rather than not
    /// at all, and the next write starts the folder over.
    fn read(&self, root: &str) -> Vec<ScratchItem> {
        let folder = self.folder(root);
        let Some(index) = std::fs::read(folder.join(INDEX_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Index>(&bytes).ok())
        else {
            return Vec::new();
        };
        index
            .items
            .into_iter()
            .filter_map(|entry| {
                let text = std::fs::read_to_string(folder.join(&entry.file)).ok()?;
                Some(ScratchItem {
                    node_id: entry.node_id,
                    node: entry.node,
                    client: entry.client,
                    at: entry.at,
                    text,
                })
            })
            .collect()
    }

    fn persist(&self, root: &str, items: &[ScratchItem]) -> io::Result<()> {
        let folder = self.folder(root);
        std::fs::create_dir_all(&folder)?;
        let mut index = Index {
            root: root.to_owned(),
            items: Vec::new(),
        };
        for item in items {
            let file = format!("{:016x}{TEXT_SUFFIX}", fnv(&item.node_id));
            write(&folder.join(&file), item.text.as_bytes())?;
            index.items.push(Entry {
                node_id: item.node_id.clone(),
                node: item.node.clone(),
                client: item.client.clone(),
                at: item.at,
                file,
            });
        }
        let bytes = serde_json::to_vec_pretty(&index).map_err(io::Error::other)?;
        write(&folder.join(INDEX_FILE), &bytes)?;
        let kept: Vec<&str> = index.items.iter().map(|entry| entry.file.as_str()).collect();
        for found in std::fs::read_dir(&folder)?.flatten() {
            let name = found.file_name().to_string_lossy().into_owned();
            if name.ends_with(TEXT_SUFFIX) && !kept.contains(&name.as_str()) {
                let _ = std::fs::remove_file(found.path());
            }
        }
        Ok(())
    }
}

/// Written beside, then renamed over: a crash leaves the old file or the new one.
fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let partial = path.with_extension(PARTIAL_SUFFIX.trim_start_matches('.'));
    std::fs::write(&partial, bytes)?;
    std::fs::rename(&partial, path)
}

fn fnv(text: &str) -> u64 {
    text.bytes().fold(FNV_OFFSET, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(FNV_PRIME)
    })
}

/// The draft as the editor reads a request: where it would be written, its text and its parse.
pub fn document(root: &str, item: &ScratchItem) -> Result<NodeDocument, preman_api::PremanError> {
    Ok(NodeDocument {
        node_id: item.node_id.clone(),
        file: item.node.as_ref().map_or_else(
            || Path::new(root).join(&item.node_id).to_string_lossy().into_owned(),
            |node| node.file.clone(),
        ),
        kind: DocumentKind::Request,
        data: preman_api::host::parsed(&item.text)?,
        text: item.text.clone(),
    })
}

/// Gives a new request's draft its file before the user's save writes it: the request is
/// created in its folder and takes the draft's text, so the save that follows lands on a file as
/// any other does. An edit of a file needs nothing; the save writes over the file.
pub fn promote(hosts: &Hosts, root: &str, item: &ScratchItem) -> Result<(), EngineError> {
    let Some(node) = &item.node else {
        return Ok(());
    };
    let parent_id = node.parent_id.clone().ok_or_else(|| {
        engine_error(PremanError::new(format!(
            "the draft \"{}\" has no folder",
            item.node_id
        )))
    })?;
    let kind = match node.protocol {
        Some(CatalogProtocol::Grpc) => RequestKind::GrpcRequest,
        _ => RequestKind::HttpRequest,
    };
    let created = engine(
        hosts,
        root,
        EngineCall::Mutate {
            op: MutateOp::CreateRequest {
                parent_id,
                name: node.name.clone(),
                kind,
                order: None,
            },
        },
    )?;
    let node_id = created["nodeId"].as_str().unwrap_or(&item.node_id).to_owned();
    engine(
        hosts,
        root,
        EngineCall::WriteText {
            node_id,
            text: item.text.clone(),
        },
    )?;
    Ok(())
}

fn engine(hosts: &Hosts, root: &str, call: EngineCall) -> Result<serde_json::Value, EngineError> {
    let request = EngineRequest { id: PROMOTE_ID, call };
    match hosts.call(root, HostCall::Engine { request }) {
        Some(Reply::Json(json)) => match serde_json::from_str::<EngineResponse>(&json) {
            Ok(EngineResponse::Ok { data, .. }) => Ok(data),
            Ok(EngineResponse::Err { error, .. }) => Err(error),
            Err(error) => Err(engine_error(PremanError::new(format!(
                "the engine's answer could not be read: {error}"
            )))),
        },
        _ => Err(hosts::stopped()),
    }
}

/// The tree's row for a draft no file holds yet, named and labelled from its text as a file's
/// row is from the file.
pub fn row(parent: &CatalogNode, node_id: &str, file: &str, text: &str) -> CatalogNode {
    let raw = parse(text, Mode::Strict).unwrap_or(Yaml::Null);
    let kind = raw.get("$kind").and_then(Yaml::as_str).unwrap_or_default();
    let fallback = Path::new(file)
        .file_name()
        .map(|name| name.to_string_lossy().trim_end_matches(TEXT_SUFFIX).to_owned())
        .unwrap_or_default();
    let label = match kind {
        HTTP_KIND => Some(
            raw.get("method")
                .and_then(Yaml::as_str)
                .filter(|method| !method.is_empty())
                .unwrap_or(DEFAULT_HTTP_METHOD)
                .to_uppercase(),
        ),
        GRPC_KIND => raw
            .get("methodPath")
            .and_then(Yaml::as_str)
            .and_then(|path| path.rsplit('.').next())
            .map(str::to_owned),
        KAFKA_KIND => Some(
            if raw.get("mode").and_then(Yaml::as_str) == Some(KAFKA_CONSUMER) {
                KAFKA_CONSUME_LABEL
            } else {
                KAFKA_PRODUCE_LABEL
            }
            .to_owned(),
        ),
        _ => None,
    };
    CatalogNode {
        id: node_id.to_owned(),
        kind: CatalogNodeKind::Request,
        name: raw
            .get("name")
            .and_then(Yaml::as_str)
            .filter(|name| !name.is_empty())
            .map_or(fallback, str::to_owned),
        file: file.to_owned(),
        parent_id: Some(parent.id.clone()),
        depth: parent.depth + 1,
        order: ORDER_ABSENT,
        protocol: Some(match kind {
            HTTP_KIND => CatalogProtocol::Http,
            GRPC_KIND => CatalogProtocol::Grpc,
            KAFKA_KIND => CatalogProtocol::Kafka,
            _ => CatalogProtocol::Unsupported,
        }),
        label,
        auth: None,
    }
}

/// Headers of a received call the draft leaves out: the sender writes its own.
const SENDER_WRITES: [&str; 4] = ["host", "content-length", "connection", "transfer-encoding"];
/// Where a call with no `Host` header was sent.
const MOCK_HOST: &str = "127.0.0.1";
const RECEIVED_CLIENT: &str = "mock server";
const RECEIVED_AUTH: &str = "noauth";

/// A call the mock server received, as a new request's text (decision 23): its method, its URL
/// as the caller sent it, its headers but the ones a sender writes itself, and its body when it
/// is text.
pub fn received_text(name: &str, call: &CapturedCall) -> String {
    use preman_yaml::{Map, emit::stringify};
    let text = |value: &str| Yaml::Str(value.into());
    let host = call
        .headers
        .iter()
        .find(|header| header.key.eq_ignore_ascii_case("host"))
        .map_or(MOCK_HOST, |header| header.value.as_str());
    let query = if call.query.is_empty() {
        String::new()
    } else {
        format!("?{}", call.query)
    };
    let mut map = Map::new();
    map.insert("$kind", text(HTTP_KIND));
    map.insert("name", text(name));
    map.insert("url", text(&format!("http://{host}{}{query}", call.path)));
    map.insert("method", text(&call.method.to_uppercase()));
    let mut headers = Map::new();
    let mut content_type = String::new();
    for header in &call.headers {
        let key = header.key.to_ascii_lowercase();
        if SENDER_WRITES.contains(&key.as_str()) {
            continue;
        }
        if key == "content-type" {
            content_type = header.value.to_ascii_lowercase();
        }
        headers.insert(header.key.clone(), text(&header.value));
    }
    if !headers.is_empty() {
        map.insert("headers", Yaml::Map(headers));
    }
    if !call.body.is_empty() && call.body_encoding == BodyEncoding::Text {
        let kind = if content_type.contains("json") {
            "json"
        } else if content_type.contains("xml") {
            "xml"
        } else {
            "text"
        };
        let mut body = Map::new();
        body.insert("type", text(kind));
        body.insert("content", text(&call.body));
        map.insert("body", Yaml::Map(body));
    }
    // The call's own authorization header is among its headers; inheriting the folder's auth on
    // top would send something the call never carried.
    let mut auth = Map::new();
    auth.insert("type", text(RECEIVED_AUTH));
    map.insert("auth", Yaml::Map(auth));
    stringify(&Yaml::Map(map))
}

/// Keeps call `id` of `root`'s mock server as a new request's draft, in the folder of the request
/// that answered it or else the first collection, and answers the draft's id for the window to
/// open. Nothing reaches the collection until the user saves it.
pub fn open_received(
    hosts: &Hosts,
    scratch: &Scratch,
    root: &str,
    mock: Option<String>,
    id: u64,
) -> Result<String, EngineError> {
    let read = match mock {
        Some(mock) => EngineCall::CodeMockCall { mock, call_id: id },
        None => EngineCall::MockCall { call_id: id },
    };
    let call: CapturedCall = serde_json::from_value(engine(hosts, root, read)?)
        .map_err(|error| engine_error(PremanError::new(format!("the call could not be read: {error}"))))?;
    let catalog: Catalog = match hosts.call(root, HostCall::Catalog) {
        Some(Reply::Catalog(bytes)) => serde_json::from_slice(&bytes)
            .map_err(|error| engine_error(PremanError::new(format!("the catalog could not be read: {error}"))))?,
        Some(Reply::CatalogError(error)) => return Err(error),
        _ => return Err(hosts::stopped()),
    };
    let answered = match &call.answer {
        AnswerKind::Example { request_file, .. } => {
            let file = Path::new(root).join(request_file).to_string_lossy().into_owned();
            catalog
                .nodes
                .iter()
                .find(|node| node.file == file)
                .and_then(|node| node.parent_id.as_deref())
                .and_then(|parent| catalog.nodes.iter().find(|node| node.id == parent))
        }
        _ => None,
    };
    let parent = answered
        .or_else(|| {
            catalog
                .nodes
                .iter()
                .find(|node| node.kind == CatalogNodeKind::Collection)
        })
        .ok_or_else(|| {
            engine_error(
                PremanError::new("the workspace has no collection to keep the request in")
                    .with_details(["create a collection, then open the call again"]),
            )
        })?;
    let base = format!(
        "{} {}",
        call.method.to_uppercase(),
        call.path.trim_matches('/').replace('/', " ")
    );
    let base = base.trim().to_owned();
    let mut name = base.clone();
    let mut n = 1;
    let (file, node_id) = loop {
        let file = request_path_for(&parent.file, &name).map_err(engine_error)?;
        let node_id = node_id_for(root, &file);
        if scratch.get(root, &node_id).is_none() {
            break (file, node_id);
        }
        name = format!("{base} ({n})");
        n += 1;
    };
    let text = received_text(&name, &call);
    let node = row(parent, &node_id, &file, &text);
    scratch
        .put(
            root,
            ScratchItem {
                node_id: node_id.clone(),
                node: Some(node),
                client: Some(RECEIVED_CLIENT.to_owned()),
                at: crate::store::now_ms() as u64,
                text,
            },
        )
        .map_err(|error| engine_error(PremanError::new(format!("the draft could not be kept: {error}"))))?;
    Ok(node_id)
}

/// Tells the page what one workspace's drafts are now.
pub fn changed(app: &AppHandle, root: &str) {
    if let Some(scratch) = app.try_state::<std::sync::Arc<Scratch>>() {
        let list = ScratchList {
            root: root.to_owned(),
            items: scratch.list(root),
        };
        let _ = app.emit(SCRATCH_EVENT, list);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = "/ws";
    const NODE: &str = "postman/collections/c/New.request.yaml";

    fn item(text: &str) -> ScratchItem {
        ScratchItem {
            node_id: NODE.to_owned(),
            node: None,
            client: Some("Claude Code".to_owned()),
            at: 1,
            text: text.to_owned(),
        }
    }

    #[test]
    fn given_a_draft_when_put_then_a_fresh_store_reads_it_back() {
        let profile = tempfile::tempdir().unwrap();
        let scratch = Scratch::new(profile.path());
        scratch.put(ROOT, item("$kind: http-request\n")).unwrap();
        scratch.put(ROOT, item("$kind: http-request\nurl: x\n")).unwrap();

        let again = Scratch::new(profile.path());

        assert_eq!(again.list(ROOT), [item("$kind: http-request\nurl: x\n")]);
        assert!(again.list("/other").is_empty());
    }

    #[test]
    fn given_a_draft_when_removed_then_its_file_goes_too() {
        let profile = tempfile::tempdir().unwrap();
        let scratch = Scratch::new(profile.path());
        scratch.put(ROOT, item("a: 1\n")).unwrap();

        let removed = scratch.remove(ROOT, NODE).unwrap();

        assert_eq!(removed.map(|item| item.text), Some("a: 1\n".to_owned()));
        let folder = scratch.folder(ROOT);
        let files: Vec<String> = std::fs::read_dir(folder)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(files, [INDEX_FILE]);
        assert!(Scratch::new(profile.path()).list(ROOT).is_empty());
    }

    #[test]
    fn given_a_draft_text_when_placed_then_its_row_is_named_and_labelled_from_it() {
        let parent = CatalogNode {
            id: "postman/collections/c".to_owned(),
            kind: CatalogNodeKind::Collection,
            name: "c".to_owned(),
            file: "/ws/postman/collections/c".to_owned(),
            parent_id: None,
            depth: 0,
            order: ORDER_ABSENT,
            protocol: None,
            label: None,
            auth: None,
        };
        let file = "/ws/postman/collections/c/New.request.yaml";

        let http = row(&parent, NODE, file, "$kind: http-request\nname: Login\nmethod: post\n");
        let grpc = row(&parent, NODE, file, "$kind: grpc-request\nmethodPath: a.B.Echo\n");

        assert_eq!(
            (http.name.as_str(), http.label.as_deref(), http.depth),
            ("Login", Some("POST"), 1)
        );
        assert_eq!((grpc.name.as_str(), grpc.label.as_deref()), ("New", Some("Echo")));
        assert_eq!(grpc.protocol, Some(CatalogProtocol::Grpc));
    }

    #[test]
    fn given_a_received_call_when_kept_as_a_request_then_its_url_headers_body_and_no_inherited_auth_are_the_calls() {
        use protocol::mock::CapturedHeader;
        let header = |key: &str, value: &str| CapturedHeader {
            key: key.to_owned(),
            value: value.to_owned(),
        };
        let call = CapturedCall {
            id: 4,
            at: 0,
            method: "post".into(),
            path: "/hooks/payment".into(),
            query: "retry=1".into(),
            headers: vec![
                header("host", "127.0.0.1:4010"),
                header("content-type", "application/json"),
                header("content-length", "17"),
                header("x-signature", "t=1"),
            ],
            body: r#"{"event":"paid"}"#.into(),
            body_encoding: BodyEncoding::Text,
            body_size: 17,
            clipped: false,
            remote: "127.0.0.1:1".into(),
            answer: AnswerKind::NoMatch,
            status: 404,
            duration_ms: 0,
            response: None,
        };
        let text = received_text("POST hooks payment", &call);
        let parsed = parse(&text, Mode::Strict).expect("the draft parses");
        assert_eq!(
            parsed.get("url").and_then(Yaml::as_str),
            Some("http://127.0.0.1:4010/hooks/payment?retry=1")
        );
        assert_eq!(parsed.get("method").and_then(Yaml::as_str), Some("POST"));
        let headers = parsed.get("headers").and_then(Yaml::as_map).expect("headers");
        assert_eq!(
            headers.iter().map(|(key, _)| key.as_str()).collect::<Vec<_>>(),
            ["content-type", "x-signature"]
        );
        let body = parsed.get("body").expect("a body");
        assert_eq!(body.get("type").and_then(Yaml::as_str), Some("json"));
        assert_eq!(body.get("content").and_then(Yaml::as_str), Some(r#"{"event":"paid"}"#));
        let auth = parsed.get("auth").expect("an auth block");
        assert_eq!(auth.get("type").and_then(Yaml::as_str), Some("noauth"));
    }
}
