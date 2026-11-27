//! Catalogs to show before there is an engine to build one.

use crate::{Catalog, CatalogNode, CatalogNodeKind, CatalogProtocol, ORDER_STEP, SnapshotEnvironment};

/// What `scripts/fixtures.ts` writes in place of the machine's absolute root.
pub const ROOT: &str = "/workspace";
/// The size `docs/performance.md` measures the sidebar at.
pub const BIG_REQUESTS: usize = 5000;

const WS: &str = include_str!("../fixtures/ws.catalog.json");
const HTTP_WS: &str = include_str!("../fixtures/http-ws.catalog.json");

// The shape of `test/support/big-workspace.ts`, constant for constant.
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

/// A sample by name: `ws` (test/fixtures/ws), `http-ws` (test/fixtures/http-ws), `big` (5000
/// generated requests) or `big:N` (N of them). `None` for anything else.
pub fn named(name: &str) -> Option<Catalog> {
    match name {
        "ws" => serde_json::from_str(WS).ok(),
        "http-ws" => serde_json::from_str(HTTP_WS).ok(),
        "big" => Some(big(BIG_REQUESTS)),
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

#[cfg(test)]
mod tests {
    use super::*;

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
