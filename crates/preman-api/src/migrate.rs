//! Port of `api/migrate.ts`: acquire a Postman cloud workspace — harvest a token, fetch, write —
//! in the one order both front ends share (ADR 033).
//!
//! One tracker per migration: `migrate_cloud_workspace` reports `connecting` before a proxy
//! exists, and the same tracker then counts every read, so the count never restarts. The proxy it
//! builds keeps its sockets alive between calls (`PostmanProxy`'s pool), as Node's `fetch` does.

use core_errors_rs::{Exit, PremanError};
use core_postman_rs::port::convert::{SkippedItem, plan_workspace};
use core_postman_rs::port::fetch::{fetch_cloud_workspace, fetch_workspace_list};
use core_postman_rs::port::model::CloudWorkspace;
use core_postman_rs::port::progress::{
    MigrationPhase, MigrationReporter, ProgressTracker, migration_progress,
};
use core_postman_rs::port::proxy::{PostmanProxy, ProxyClient};
use core_postman_rs::port::session::harvest_token;
use core_postman_rs::port::write::apply_plan;
use indexmap::IndexMap;
use serde::Serialize;
use serde::ser::{SerializeStruct, Serializer};

type Result<T> = std::result::Result<T, PremanError>;

const UUID_GROUPS: [usize; 5] = [8, 4, 4, 4, 12];

/// `MigrationOutcome`: where the workspace went and what the plan held.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationOutcome {
    /// Where the workspace was written, or would have been under `dry_run`.
    pub root: String,
    pub workspace_id: String,
    pub workspace_name: String,
    pub dry_run: bool,
    /// Keyed by kind, in the order each kind was first counted.
    pub counts: IndexMap<String, usize>,
    #[serde(serialize_with = "skipped_items")]
    pub skipped: Vec<SkippedItem>,
    /// Every path the plan holds, relative and posix.
    pub files: Vec<String>,
}

/// `MigrateArgs` less `postmanAppData`, which only `migrate_cloud_workspace` takes.
#[derive(Default)]
pub struct MigrateArgs {
    /// A cloud workspace UUID, or its name. A name matching two workspaces is an error.
    pub workspace: String,
    pub target: String,
    pub dry_run: bool,
    pub on_progress: Option<MigrationReporter>,
}

/// A `CloudWorkspace` as `JSON.stringify` writes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CloudWorkspaceView {
    pub id: String,
    pub name: String,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

impl From<CloudWorkspace> for CloudWorkspaceView {
    fn from(workspace: CloudWorkspace) -> Self {
        Self {
            id: workspace.id,
            name: workspace.name,
            kind: workspace.r#type,
        }
    }
}

fn skipped_items<S: Serializer>(
    items: &[SkippedItem],
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    struct Item<'a>(&'a SkippedItem);
    impl Serialize for Item<'_> {
        fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
            let mut item = s.serialize_struct("SkippedItem", 2)?;
            item.serialize_field("path", &self.0.path)?;
            item.serialize_field("kind", &self.0.kind)?;
            item.end()
        }
    }
    serializer.collect_seq(items.iter().map(Item))
}

/// `UUID`: `/^[0-9a-f]{8}-…-[0-9a-f]{12}$/i`.
fn is_uuid(text: &str) -> bool {
    let groups: Vec<&str> = text.split('-').collect();
    groups.len() == UUID_GROUPS.len()
        && groups
            .iter()
            .zip(UUID_GROUPS)
            .all(|(group, len)| group.len() == len && group.bytes().all(|b| b.is_ascii_hexdigit()))
}

async fn connect(postman_app_data: &str) -> Result<PostmanProxy> {
    Ok(PostmanProxy::new(
        &harvest_token(postman_app_data).await?,
        None,
    ))
}

/// `resolveWorkspaceId`: a UUID is taken at its word and costs no call.
async fn resolve_workspace_id(proxy: &dyn ProxyClient, wanted: &str) -> Result<String> {
    if is_uuid(wanted) {
        return Ok(wanted.to_owned());
    }
    let all = fetch_workspace_list(proxy).await?;
    let target = wanted.to_lowercase();
    let matches: Vec<&CloudWorkspace> = all
        .iter()
        .filter(|workspace| workspace.name.to_lowercase() == target)
        .collect();
    match matches.as_slice() {
        [one] => Ok(one.id.clone()),
        [] => {
            let details = if all.is_empty() {
                vec!["this account has no cloud workspaces".to_owned()]
            } else {
                std::iter::once("available:".to_owned())
                    .chain(all.iter().map(|workspace| format!("  {}", workspace.name)))
                    .collect()
            };
            Err(
                PremanError::new(format!("no cloud workspace named \"{wanted}\""))
                    .with_exit_code(Exit::Cli)
                    .with_details(details),
            )
        }
        many => Err(PremanError::new(format!(
            "\"{wanted}\" matches {} cloud workspaces",
            many.len()
        ))
        .with_exit_code(Exit::Cli)
        .with_details(
            std::iter::once("pass one of these ids instead:".to_owned())
                .chain(many.iter().map(|workspace| format!("  {}", workspace.id))),
        )),
    }
}

/// `listCloudWorkspaces`: every cloud workspace the signed-in Postman Desktop can see.
pub async fn list_cloud_workspaces(postman_app_data: &str) -> Result<Vec<CloudWorkspaceView>> {
    let proxy = connect(postman_app_data).await?;
    let all = fetch_workspace_list(&proxy).await?;
    Ok(all.into_iter().map(CloudWorkspaceView::from).collect())
}

/// `migrateThroughProxy`: everything after the token harvest, against a proxy the caller built.
pub async fn migrate_through_proxy(
    proxy: &dyn ProxyClient,
    args: MigrateArgs,
) -> Result<MigrationOutcome> {
    let progress = migration_progress(args.on_progress);
    let request = Request {
        workspace: &args.workspace,
        target: &args.target,
        dry_run: args.dry_run,
    };
    migrate_with(proxy, &request, progress.as_ref()).await
}

/// `migrateCloudWorkspace`: harvest a token from Postman Desktop, then migrate.
pub async fn migrate_cloud_workspace(
    postman_app_data: &str,
    args: MigrateArgs,
) -> Result<MigrationOutcome> {
    let progress = migration_progress(args.on_progress);
    progress.at(MigrationPhase::Connecting, 0, None);
    let proxy = connect(postman_app_data).await?;
    let request = Request {
        workspace: &args.workspace,
        target: &args.target,
        dry_run: args.dry_run,
    };
    migrate_with(&proxy, &request, progress.as_ref()).await
}

struct Request<'a> {
    workspace: &'a str,
    target: &'a str,
    dry_run: bool,
}

/// `migrateWith`: the three steps, against the tracker the caller already owns.
async fn migrate_with(
    proxy: &dyn ProxyClient,
    args: &Request<'_>,
    progress: &dyn ProgressTracker,
) -> Result<MigrationOutcome> {
    // Named before the id is resolved: resolving a name costs a listing call.
    progress.at(MigrationPhase::ReadingWorkspace, 0, None);
    let id = resolve_workspace_id(proxy, args.workspace).await?;
    let source = fetch_cloud_workspace(proxy, &id, progress).await?;
    progress.at(MigrationPhase::Converting, 0, None);
    let plan = plan_workspace(&source)?;
    if !args.dry_run {
        apply_plan(args.target, &plan, progress)?;
    }
    Ok(MigrationOutcome {
        root: args.target.to_owned(),
        workspace_id: source.workspace_id,
        workspace_name: source.name,
        dry_run: args.dry_run,
        counts: plan.counts.into_iter().collect(),
        skipped: plan.skipped,
        files: plan
            .files
            .into_iter()
            .map(|file| file.relative_path)
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuids_are_five_hex_groups_in_either_case() {
        assert!(is_uuid("11111111-1111-4111-8111-111111111111"));
        assert!(is_uuid("ABCDEF01-2345-6789-abcd-ef0123456789"));
        assert!(!is_uuid("11111111-1111-4111-8111-11111111111"));
        assert!(!is_uuid("11111111-1111-4111-8111-1111111111111"));
        assert!(!is_uuid("1111111g-1111-4111-8111-111111111111"));
        assert!(!is_uuid("11111111_1111-4111-8111-111111111111"));
        assert!(!is_uuid("Work"));
        assert!(!is_uuid(""));
    }
}
