//! What the import dialog and the migration dialog send and receive: `protocol.ts`'s
//! `ImportPlan` (core's `import/plan.ts`) and `bridge.ts`'s Postman migration shapes.

use serde::{Deserialize, Serialize};

use crate::RequestKind;
use crate::specs::{CommandFormat, SpecPlan};

/// A flag the command carried that a request file has no field for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DroppedFlag {
    pub flag: String,
    pub reason: String,
}

/// Everything importing a paste would do, without doing any of it. Sent back whole with
/// `import-request`, so it round-trips untouched.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportPlan {
    pub format: CommandFormat,
    pub kind: RequestKind,
    pub name: String,
    pub request: serde_json::Value,
    pub contents: String,
    pub dropped: Vec<DroppedFlag>,
    pub warnings: Vec<String>,
    pub specs: Option<SpecPlan>,
}

impl ImportPlan {
    /// `previewLabel`: what the footer's chip says.
    pub fn label(&self) -> String {
        match self.kind {
            RequestKind::GrpcRequest => "gRPC".to_owned(),
            RequestKind::HttpRequest => self
                .request
                .get("method")
                .and_then(serde_json::Value::as_str)
                .map_or_else(|| "GET".to_owned(), str::to_uppercase),
            RequestKind::KafkaProducer => "PRODUCE".to_owned(),
            RequestKind::KafkaConsumer => "CONSUME".to_owned(),
            RequestKind::SqlRequest => "SQL".to_owned(),
        }
    }

    /// `previewTarget`: the method path of a gRPC call, the URL of anything else.
    pub fn target(&self) -> String {
        let key = match self.kind {
            RequestKind::GrpcRequest => "methodPath",
            RequestKind::HttpRequest | RequestKind::KafkaProducer | RequestKind::KafkaConsumer => "url",
            RequestKind::SqlRequest => "connection",
        };
        self.request
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned()
    }
}

/// One workspace in the signed-in Postman account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudWorkspace {
    pub id: String,
    pub name: String,
    /// Postman's own word: `team`, `personal`, `private`; absent when Postman did not say.
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedItem {
    pub path: String,
    pub kind: String,
}

/// What a migration wrote, narrowed to what the dialog reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrateOutcome {
    pub root: String,
    pub workspace_name: String,
    /// Kind to count, in the order the migration counted them.
    pub counts: serde_json::Map<String, serde_json::Value>,
    pub skipped: Vec<SkippedItem>,
}

/// How far a running migration has got. `total` is absent for a phase whose size is unknown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationProgress {
    pub phase: String,
    pub done: u64,
    #[serde(default)]
    pub total: Option<u64>,
    pub calls: u64,
    /// While Postman's rate limit holds the reads back: how long until they are sent again.
    #[serde(default, rename = "rateLimitedMs", skip_serializing_if = "Option::is_none")]
    pub rate_limited_ms: Option<u64>,
}

/// `MigrateResult`: `cancelled` is the destination dialog dismissed, which is not a failure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum MigrateResult {
    Migrated { outcome: MigrateOutcome },
    Cancelled,
    Failed { message: String, details: Vec<String> },
}

/// `CloudWorkspaceListResult`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum CloudWorkspaceList {
    Listed { workspaces: Vec<CloudWorkspace> },
    Failed { message: String, details: Vec<String> },
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: &str = r#"{"format":"curl","kind":"http-request","name":"orders","request":{"$kind":"http-request","url":"https://x/orders","method":"post"},"contents":"$kind: http-request\n","dropped":[{"flag":"-k","reason":"why"}],"warnings":[],"specs":null}"#;

    #[test]
    fn given_a_core_plan_when_round_tripped_then_bytes_are_identical() -> serde_json::Result<()> {
        let plan: ImportPlan = serde_json::from_str(PLAN)?;
        assert_eq!(serde_json::to_string(&plan)?, PLAN);
        assert_eq!(plan.label(), "POST");
        assert_eq!(plan.target(), "https://x/orders");
        Ok(())
    }

    #[test]
    fn given_migration_answers_when_read_then_the_bridge_shapes_parse() -> serde_json::Result<()> {
        let listed: CloudWorkspaceList = serde_json::from_str(
            r#"{"status":"listed","workspaces":[{"id":"a","name":"A","type":"team"},{"id":"b","name":"B"}]}"#,
        )?;
        let kinds = match listed {
            CloudWorkspaceList::Listed { workspaces } => workspaces.into_iter().map(|w| w.kind).collect(),
            CloudWorkspaceList::Failed { .. } => Vec::new(),
        };
        assert_eq!(kinds, [Some("team".to_owned()), None]);
        assert_eq!(
            serde_json::to_string(&MigrateResult::Cancelled)?,
            r#"{"status":"cancelled"}"#
        );
        let progress: MigrationProgress =
            serde_json::from_str(r#"{"phase":"writing","done":1,"total":null,"calls":3}"#)?;
        assert_eq!(progress.total, None);
        assert_eq!(progress.rate_limited_ms, None);
        let limited: MigrationProgress = serde_json::from_str(
            r#"{"phase":"reading-collections","done":1,"total":4,"calls":3,"rateLimitedMs":2000}"#,
        )?;
        assert_eq!(limited.rate_limited_ms, Some(2000));
        Ok(())
    }
}
