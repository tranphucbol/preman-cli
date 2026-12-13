//! Port of `fetch.ts`: a whole cloud workspace read through the proxy, at most eight calls in
//! flight. Everything runs as futures of one task, so progress counters move in order.

use futures::future::{BoxFuture, try_join_all};
use preman_errors::PremanError;
use preman_yaml::value::Value;
use tokio::sync::Semaphore;

use crate::model::{
    CLOUD_COLLECTION, CLOUD_ENVIRONMENT, CloudWorkspace, ITEM_DETAIL, PostmanSourceCollection,
    PostmanSourceItem, PostmanWorkspaceSource, WORKSPACE_LIST, items_of, parse_response,
    parse_workspace, text_of, unwrap_envelope,
};
use crate::progress::{MigrationPhase, ProgressTracker};
use crate::proxy::{COLLECTION_SERVICE, ProxyCall, ProxyClient, SYNC_SERVICE, WORKSPACES_SERVICE};

const WORKSPACES_PATH: &str = "/workspaces";
const PERSONAL_TYPE: &str = "personal";
const TEAM_TYPE: &str = "team";
const COLLECTION_ENTITY: &str = "collection";
const FOLDER_KIND: &str = "folder";
const MAX_IN_FLIGHT: usize = 8;

const DATA_KEY: &str = "data";
const WORKSPACE_KEY: &str = "workspace";
const WORKSPACES_KEY: &str = "workspaces";
const COLLECTION_KEY: &str = "collection";
const ENVIRONMENT_KEY: &str = "environment";

fn workspace_path(workspace_id: &str) -> String {
    format!("/workspace/{workspace_id}?populate=true")
}

fn environment_path(environment_id: &str) -> String {
    format!("/environment/{environment_id}")
}

fn collection_path(collection_id: &str) -> String {
    format!("/v3/collections/{collection_id}")
}

fn item_path(collection_id: &str, item_id: &str) -> String {
    format!("/v3/collections/{collection_id}/items/{item_id}")
}

fn unwrap_twice(payload: &Value, key: &str) -> Value {
    unwrap_envelope(&unwrap_envelope(payload, DATA_KEY), key)
}

/// `gated`: the proxy behind a FIFO semaphore, counting each answered call.
struct Gated<'a> {
    proxy: &'a dyn ProxyClient,
    progress: &'a dyn ProgressTracker,
    slots: Semaphore,
}

impl Gated<'_> {
    async fn call(&self, call: ProxyCall) -> Result<Value, PremanError> {
        // INFALLIBLE: the semaphore is never closed.
        let _slot = self.slots.acquire().await.ok();
        let payload = self.proxy.call_reporting(call, self.progress).await?;
        self.progress.read();
        Ok(payload)
    }
}

fn fetch_item<'a>(
    proxy: &'a Gated<'a>,
    collection_id: &'a str,
    stub: &'a Value,
) -> BoxFuture<'a, Result<PostmanSourceItem, PremanError>> {
    Box::pin(async move {
        let (id, kind) = (text_of(stub, "id"), text_of(stub, "$kind"));
        let path = item_path(collection_id, &id);
        let payload = proxy
            .call(ProxyCall::new(COLLECTION_SERVICE, path.clone()).entity(&kind))
            .await?;
        let detail = parse_response(&ITEM_DETAIL, &unwrap_envelope(&payload, DATA_KEY), &path)?;
        let nested = kind == COLLECTION_ENTITY;
        let children = if nested {
            let walks = items_of(&detail, "items")
                .iter()
                .map(|child| fetch_item(proxy, collection_id, child));
            try_join_all(walks).await?
        } else {
            Vec::new()
        };
        Ok(PostmanSourceItem {
            kind: if nested { FOLDER_KIND.to_owned() } else { kind },
            name: text_of(&detail, "name"),
            detail: Some(detail),
            children,
        })
    })
}

async fn fetch_collection(
    proxy: &Gated<'_>,
    collection_id: &str,
) -> Result<PostmanSourceCollection, PremanError> {
    let path = collection_path(collection_id);
    let call = ProxyCall::new(COLLECTION_SERVICE, path.clone()).entity(COLLECTION_ENTITY);
    let payload = proxy.call(call).await?;
    let detail = parse_response(
        &CLOUD_COLLECTION,
        &unwrap_twice(&payload, COLLECTION_KEY),
        &path,
    )?;
    let walks = items_of(&detail, "items")
        .iter()
        .map(|stub| fetch_item(proxy, collection_id, stub));
    let items = try_join_all(walks).await?;
    Ok(PostmanSourceCollection {
        id: collection_id.to_owned(),
        detail,
        items,
    })
}

/// `fetchWorkspaceList`: every workspace the token can see. One call, not gated.
pub async fn fetch_workspace_list(
    proxy: &dyn ProxyClient,
) -> Result<Vec<CloudWorkspace>, PremanError> {
    let payload = proxy
        .call(ProxyCall::new(WORKSPACES_SERVICE, WORKSPACES_PATH))
        .await?;
    let list = parse_response(
        &WORKSPACE_LIST,
        &unwrap_twice(&payload, WORKSPACES_KEY),
        WORKSPACES_PATH,
    )?;
    let Value::Seq(list) = list else {
        return Ok(Vec::new());
    };
    Ok(list
        .iter()
        .map(|workspace| {
            let r#type = match (workspace.get("type"), workspace.get("team")) {
                (Some(Value::Str(t)), _) => t.clone(),
                (_, None | Some(Value::Null)) => PERSONAL_TYPE.to_owned(),
                _ => TEAM_TYPE.to_owned(),
            };
            CloudWorkspace {
                id: text_of(workspace, "id"),
                name: text_of(workspace, "name"),
                r#type: Some(r#type),
            }
        })
        .collect())
}

fn ids(dependencies: Option<&Value>, key: &str) -> Vec<String> {
    dependencies
        .map(|d| items_of(d, key))
        .unwrap_or_default()
        .iter()
        .filter_map(|id| id.as_str().map(str::to_owned))
        .collect()
}

/// `fetchCloudWorkspace`: the workspace, its collections (regular and extensible, as one list)
/// with every item, and its environments.
pub async fn fetch_cloud_workspace(
    unlimited: &dyn ProxyClient,
    workspace_id: &str,
    progress: &dyn ProgressTracker,
) -> Result<PostmanWorkspaceSource, PremanError> {
    let proxy = Gated {
        proxy: unlimited,
        progress,
        slots: Semaphore::new(MAX_IN_FLIGHT),
    };
    progress.at(MigrationPhase::ReadingWorkspace, 0, None);
    let payload = proxy
        .call(ProxyCall::new(SYNC_SERVICE, workspace_path(workspace_id)))
        .await?;
    let workspace = parse_workspace(&unwrap_twice(&payload, WORKSPACE_KEY), "workspace")?;
    let dependencies = workspace.get("dependencies");
    let mut collection_ids = ids(dependencies, "collections");
    collection_ids.extend(ids(dependencies, "extensibleCollections"));

    let total = collection_ids.len();
    progress.at(MigrationPhase::ReadingCollections, 0, Some(total));
    let read = std::sync::atomic::AtomicUsize::new(0);
    let reads = collection_ids.iter().map(|id| async {
        let collection = fetch_collection(&proxy, id).await?;
        let done = read.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        progress.at(MigrationPhase::ReadingCollections, done, Some(total));
        Ok::<_, PremanError>(collection)
    });
    let collections = try_join_all(reads).await?;

    let environment_ids = ids(dependencies, "environments");
    let total = environment_ids.len();
    progress.at(MigrationPhase::ReadingEnvironments, 0, Some(total));
    let read = std::sync::atomic::AtomicUsize::new(0);
    let reads = environment_ids.iter().map(|id| async {
        let path = environment_path(id);
        let payload = proxy
            .call(ProxyCall::new(SYNC_SERVICE, path.clone()))
            .await?;
        let environment = parse_response(
            &CLOUD_ENVIRONMENT,
            &unwrap_twice(&payload, ENVIRONMENT_KEY),
            &path,
        )?;
        let done = read.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        progress.at(MigrationPhase::ReadingEnvironments, done, Some(total));
        Ok::<_, PremanError>(environment)
    });
    let environments = try_join_all(reads).await?;
    Ok(PostmanWorkspaceSource {
        workspace_id: text_of(&workspace, "id"),
        name: text_of(&workspace, "name"),
        collections,
        environments,
    })
}
