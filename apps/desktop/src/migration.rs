//! Postman migration from the window: `main.ts`'s `listPostmanWorkspaces` and
//! `migratePostmanWorkspace`, on `preman_api::migrate`.
//!
//! Each call runs on a thread of its own with a current-thread runtime, as the CLI runs it: the
//! migration reads Postman Desktop's debug port and the cloud proxy for up to a minute, and none
//! of that belongs on the runtime Tauri answers the page from.
//!
//! Under `e2e`, `PREMAN_E2E_POSTMAN_APP_DATA` stands in for Postman's own directory, and
//! `PREMAN_E2E_POSTMAN_PROXY` skips the token harvest and talks to a fake proxy at that URL: the
//! suite cannot sign a Postman Desktop in.

use std::future::Future;
use std::path::PathBuf;

use preman_api::PremanError;
use preman_api::migrate::{MigrateArgs, MigrationOutcome, list_cloud_workspaces, migrate_cloud_workspace};
use preman_postman::progress::{MigrationProgress, MigrationReporter};
use protocol::{CloudWorkspace, CloudWorkspaceList, MigrateOutcome, MigrateResult, SkippedItem};

/// `migrateProgress`: one push per step, unthrottled as Electron sends it.
pub const PROGRESS_EVENT: &str = "migrate-progress";
/// `app.getPath('appData')` + `Postman`: where Postman Desktop keeps its `DevToolsActivePort`.
const POSTMAN_DIR: &str = "Postman";
/// What `main.ts` says when the failure carries no message of its own.
const NOT_FINISHED: &str = "The migration did not finish.";
const NO_RUNTIME: &str = "the migration could not start a runtime";
#[cfg(feature = "e2e")]
const APP_DATA_ENV: &str = "PREMAN_E2E_POSTMAN_APP_DATA";
#[cfg(feature = "e2e")]
const PROXY_ENV: &str = "PREMAN_E2E_POSTMAN_PROXY";
#[cfg(feature = "e2e")]
const E2E_TOKEN: &str = "e2e-token";

fn postman_app_data() -> String {
    #[cfg(feature = "e2e")]
    if let Ok(dir) = std::env::var(APP_DATA_ENV) {
        return dir;
    }
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(POSTMAN_DIR)
        .to_string_lossy()
        .into_owned()
}

#[cfg(feature = "e2e")]
fn fake_proxy() -> Option<preman_postman::proxy::PostmanProxy> {
    let url = std::env::var(PROXY_ENV).ok()?;
    let session = preman_postman::session::PostmanSession {
        access_token: E2E_TOKEN.to_owned(),
        team_id: None,
    };
    Some(preman_postman::proxy::PostmanProxy::new(&session, Some(&url)))
}

/// Runs `work` to completion on a thread and runtime of its own, and waits for it without holding
/// a worker of the caller's.
async fn detached<T, F>(work: impl FnOnce() -> F + Send + 'static) -> Result<T, PremanError>
where
    T: Send + 'static,
    F: Future<Output = Result<T, PremanError>>,
{
    let (send, receive) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| PremanError::new(format!("{NO_RUNTIME}: {error}")))
            .and_then(|runtime| runtime.block_on(work()));
        let _ = send.send(result);
    });
    receive.await.unwrap_or_else(|_| Err(PremanError::new(NOT_FINISHED)))
}

fn details(error: &PremanError) -> (String, Vec<String>) {
    let message = if error.message.is_empty() {
        NOT_FINISHED.to_owned()
    } else {
        error.message.clone()
    };
    (message, error.details.clone())
}

/// `listPostmanWorkspaces`.
pub async fn list() -> CloudWorkspaceList {
    let listed = detached(|| async {
        #[cfg(feature = "e2e")]
        if let Some(proxy) = fake_proxy() {
            let all = preman_postman::fetch::fetch_workspace_list(&proxy).await?;
            return Ok(all
                .into_iter()
                .map(preman_api::migrate::CloudWorkspaceView::from)
                .collect());
        }
        list_cloud_workspaces(&postman_app_data()).await
    })
    .await;
    match listed {
        Ok(workspaces) => CloudWorkspaceList::Listed {
            workspaces: workspaces
                .into_iter()
                .map(|view| CloudWorkspace {
                    id: view.id,
                    name: view.name,
                    kind: view.kind,
                })
                .collect(),
        },
        Err(error) => {
            let (message, details) = details(&error);
            CloudWorkspaceList::Failed { message, details }
        }
    }
}

/// The phases as the page reads them: `MigrationProgress` with `phase` as its wire name.
pub fn progress_push(progress: MigrationProgress) -> protocol::MigrationProgress {
    protocol::MigrationProgress {
        phase: progress.phase.as_str().to_owned(),
        done: progress.done as u64,
        total: progress.total.map(|total| total as u64),
        calls: progress.calls as u64,
        rate_limited_ms: progress
            .rate_limited
            .map(|wait| u64::try_from(wait.as_millis()).unwrap_or(u64::MAX)),
    }
}

fn outcome(done: MigrationOutcome) -> MigrateOutcome {
    MigrateOutcome {
        root: done.root,
        workspace_name: done.workspace_name,
        counts: done
            .counts
            .into_iter()
            .map(|(kind, count)| (kind, serde_json::Value::from(count)))
            .collect(),
        skipped: done
            .skipped
            .into_iter()
            .map(|item| SkippedItem {
                path: item.path,
                kind: item.kind,
            })
            .collect(),
    }
}

/// `migrateCloudWorkspace` into `target`, which the destination dialog answered.
pub async fn migrate(workspace: String, target: String, on_progress: MigrationReporter) -> MigrateResult {
    let migrated = detached(move || async move {
        let args = MigrateArgs {
            workspace,
            target,
            dry_run: false,
            on_progress: Some(on_progress),
        };
        #[cfg(feature = "e2e")]
        if let Some(proxy) = fake_proxy() {
            return preman_api::migrate::migrate_through_proxy(&proxy, args).await;
        }
        migrate_cloud_workspace(&postman_app_data(), args).await
    })
    .await;
    match migrated {
        Ok(done) => MigrateResult::Migrated { outcome: outcome(done) },
        Err(error) => {
            let (message, details) = details(&error);
            MigrateResult::Failed { message, details }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_postman_is_not_running_when_listed_then_the_failure_reaches_the_page() {
        let dir = tempfile::tempdir().unwrap();
        let listed = tauri::async_runtime::block_on(async {
            detached({
                let dir = dir.path().to_string_lossy().into_owned();
                move || async move { list_cloud_workspaces(&dir).await }
            })
            .await
        });
        let error = listed.unwrap_err();
        assert!(!error.message.is_empty());
        assert_eq!(details(&PremanError::new("")).0, NOT_FINISHED);
    }

    #[test]
    fn given_a_progress_step_when_pushed_then_the_phase_is_its_wire_name() {
        let push = progress_push(MigrationProgress {
            phase: preman_postman::progress::MigrationPhase::ReadingCollections,
            done: 2,
            total: Some(5),
            calls: 9,
            rate_limited: None,
        });
        assert_eq!(
            serde_json::to_string(&push).unwrap(),
            r#"{"phase":"reading-collections","done":2,"total":5,"calls":9}"#
        );
    }

    #[test]
    fn given_a_rate_limited_step_when_pushed_then_the_wait_goes_in_milliseconds() {
        let push = progress_push(MigrationProgress {
            phase: preman_postman::progress::MigrationPhase::ReadingCollections,
            done: 2,
            total: Some(5),
            calls: 9,
            rate_limited: Some(std::time::Duration::from_millis(4_250)),
        });
        assert_eq!(push.rate_limited_ms, Some(4_250));
    }
}
