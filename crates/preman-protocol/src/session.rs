//! What the window and the shell say about workspaces rather than inside one: the session a
//! workspace remembers, the recent list, a new workspace's outcome and an engine that gave up.
//! `bridge.ts`'s `SessionSnapshot`, `WorkspaceHandle`, `CreateWorkspaceResult` and `HostFailure`.

use serde::{Deserialize, Deserializer, Serialize};

use crate::SessionTab;

/// An unsaved draft as app data keeps it. `edits` stays JSON: a hand-edited file must not be able
/// to put a malformed edit into a tab, so the page reads it field by field (`persist.ts`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionDraft {
    pub node_id: String,
    #[serde(default)]
    pub edits: serde_json::Value,
    #[serde(default)]
    pub text: Option<String>,
}

/// What a workspace restores: the environment, the open tabs, what was collapsed, what was not
/// saved. `active_environment` is `None` when nobody chose (the key is absent, so the sole
/// environment is still adopted) and `Some(None)` for an explicit "No environment".
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSnapshot {
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub active_environment: Option<Option<String>>,
    #[serde(default)]
    pub active_node_id: Option<String>,
    #[serde(default)]
    pub collapsed_ids: Vec<String>,
    #[serde(default)]
    pub tabs: Vec<SessionTab>,
    #[serde(default)]
    pub drafts: Vec<SessionDraft>,
}

fn present<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(deserializer).map(Some)
}

/// A registered workspace as the picker lists it, newest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceHandle {
    pub root: String,
    pub name: String,
    pub last_opened_at: f64,
}

/// `createWorkspace`'s answer: the new root, or the sentence the naming dialog shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CreateWorkspaceResult {
    Created { ok: bool, root: String },
    Refused { ok: bool, message: String },
}

impl CreateWorkspaceResult {
    pub fn created(root: String) -> Self {
        Self::Created { ok: true, root }
    }

    pub fn refused(message: String) -> Self {
        Self::Refused { ok: false, message }
    }
}

/// An engine that stopped: the window shows it as an error state, not a spinner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostFailure {
    pub root: String,
    pub message: String,
    pub details: Vec<String>,
}

/// Where the log is and which build wrote it: the Settings pane's Diagnostics section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticsInfo {
    pub log_file: String,
    pub directory: String,
    pub app_version: String,
    /// Electron's `electronVersion`, `chromeVersion` and `nodeVersion` have no counterpart here;
    /// the shell's framework and its webview are what a bug report needs instead.
    #[serde(default)]
    pub tauri_version: String,
    #[serde(default)]
    pub webview_version: String,
}

/// The Protos tab's one setting: the root this machine chose, if any, and the default it
/// otherwise uses (and that workspaces always record).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedProtoRoot {
    pub configured: Option<String>,
    pub default_root: String,
}

/// A log line's level, as `diagnostics.ts` writes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Info,
    Warn,
    Error,
    Fatal,
}

/// `LogLine`: one record of the log, numbered by the stream; `at` in epoch milliseconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogLine {
    pub seq: u64,
    pub at: f64,
    pub level: LogLevel,
    pub text: String,
}

/// `LogBatch`: `replace` is the tail read when streaming started; otherwise lines to append.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogBatch {
    pub replace: bool,
    pub lines: Vec<LogLine>,
}

/// `ProcessReading`: one process of the app, CPU in percent of one core, memory in kilobytes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessReading {
    pub pid: u32,
    pub label: String,
    pub cpu_percent: f64,
    pub memory_kb: f64,
    pub peak_memory_kb: f64,
}

/// `ResourceSample`: every process of the app at one instant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceSample {
    pub taken_at: f64,
    pub processes: Vec<ProcessReading>,
}

/// Where the window's dividers were left: `react-resizable-panels`' `useDefaultLayout`, which
/// Electron keeps in `localStorage` under `preman:panes`, `preman:shell`, `preman:exchange` and
/// `preman:runner`. Here app data keeps it, under the profile, so a throwaway profile starts from
/// the defaults. Shares are of the group the divider splits; a missing one is the default.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Layout {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidebar: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidebar_open: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub console: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub console_open: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sections: Option<SidebarSections>,
}

/// Which of the sidebar's sections are open. A layout written before the sections existed opens
/// all of them, so nobody upgrades into a sidebar with something hidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SidebarSections {
    pub collections: bool,
    pub flows: bool,
    pub environments: bool,
    pub connections: bool,
    pub agents: bool,
    pub mock: bool,
}

impl Default for SidebarSections {
    fn default() -> Self {
        Self {
            collections: true,
            flows: true,
            environments: true,
            connections: true,
            agents: true,
            mock: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_no_environment_key_when_read_then_nobody_chose() {
        let snapshot: SessionSnapshot =
            serde_json::from_str(r#"{"activeNodeId":null,"collapsedIds":[],"tabs":[],"drafts":[]}"#)
                .unwrap_or_default();
        assert_eq!(snapshot.active_environment, None);
        let json = serde_json::to_string(&snapshot).unwrap_or_default();
        assert_eq!(json, r#"{"activeNodeId":null,"collapsedIds":[],"tabs":[],"drafts":[]}"#);
    }

    #[test]
    fn given_an_explicit_none_when_read_then_it_round_trips_as_null() {
        let snapshot: SessionSnapshot =
            serde_json::from_str(r#"{"activeEnvironment":null,"activeNodeId":"a"}"#).unwrap_or_default();
        assert_eq!(snapshot.active_environment, Some(None));
        let json = serde_json::to_string(&snapshot).unwrap_or_default();
        assert!(
            json.starts_with(r#"{"activeEnvironment":null,"activeNodeId":"a""#),
            "{json}"
        );
    }

    #[test]
    fn given_a_result_when_serialized_then_it_is_the_bridge_shape() {
        let created = serde_json::to_string(&CreateWorkspaceResult::created("/w".into())).unwrap_or_default();
        assert_eq!(created, r#"{"ok":true,"root":"/w"}"#);
        let refused = serde_json::to_string(&CreateWorkspaceResult::refused("no".into())).unwrap_or_default();
        assert_eq!(refused, r#"{"ok":false,"message":"no"}"#);
    }
}
