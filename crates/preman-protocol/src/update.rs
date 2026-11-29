//! What the updater tells the window: `UpdateStatus` and `Ineligibility` from
//! `packages/desktop/src/shared/bridge.ts`, with the JSON Electron's `update-state` channel
//! carries, plus the two things ADR-025 adds for a `.deb` install, which updates through its
//! package manager and can only be told that a newer version exists.

use serde::{Deserialize, Serialize};

/// Why this copy of preman cannot replace itself. Each one has a sentence the window shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Ineligibility {
    /// A development build, or one not running from where an installer puts it.
    Unpackaged,
    /// macOS Gatekeeper is running a randomised read-only copy of the bundle.
    Translocated,
    /// Running from the mounted disk image.
    ReadOnlyVolume,
    /// The folder the app lives in cannot be written, so the swap could not finish.
    NotWritable,
    /// No build is published for this operating system and processor.
    Architecture,
    /// Installed by a package manager (the `.deb`), which owns the files and their updates.
    PackageManaged,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum UpdateStatus {
    Idle,
    Checking,
    Current,
    Unsupported {
        reason: Ineligibility,
    },
    Available {
        version: String,
        notes_url: String,
        size_bytes: u64,
    },
    /// A newer version exists but this install cannot take it itself: the window links its
    /// release page. Only a `PackageManaged` install reports it.
    Released {
        version: String,
        notes_url: String,
    },
    Downloading {
        version: String,
        received_bytes: u64,
        total_bytes: u64,
    },
    Ready {
        version: String,
    },
    Failed {
        message: String,
        details: Vec<String>,
    },
}

/// What the Updates section reads once when it opens; `update-state` keeps `status` current.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateView {
    pub running_version: String,
    /// The machine as Node names it (`darwin`, `win32`, `linux`): a reason says what to install
    /// from, and that is a DMG on one of them only.
    pub platform: String,
    pub auto_check: bool,
    pub status: UpdateStatus,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_each_phase_when_serialized_then_it_is_what_bridge_ts_names() {
        let downloading = UpdateStatus::Downloading {
            version: "1.3.0".to_owned(),
            received_bytes: 5,
            total_bytes: 10,
        };
        assert_eq!(
            serde_json::to_string(&downloading).ok().as_deref(),
            Some(r#"{"phase":"downloading","version":"1.3.0","receivedBytes":5,"totalBytes":10}"#)
        );
        let unsupported = UpdateStatus::Unsupported {
            reason: Ineligibility::ReadOnlyVolume,
        };
        assert_eq!(
            serde_json::to_string(&unsupported).ok().as_deref(),
            Some(r#"{"phase":"unsupported","reason":"readOnlyVolume"}"#)
        );
        assert_eq!(
            serde_json::to_string(&UpdateStatus::Idle).ok().as_deref(),
            Some(r#"{"phase":"idle"}"#)
        );
        assert_eq!(
            serde_json::from_str::<UpdateStatus>(
                r#"{"phase":"available","version":"2.0.0","notesUrl":"https://x","sizeBytes":3}"#
            )
            .ok(),
            Some(UpdateStatus::Available {
                version: "2.0.0".to_owned(),
                notes_url: "https://x".to_owned(),
                size_bytes: 3
            })
        );
    }
}
