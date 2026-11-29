//! The updater's words: port of `packages/desktop/src/renderer/model/update.ts`.
//!
//! Electron only updated on macOS, so its sentences name a DMG; on the other two machines the
//! same sentence names what they install from instead.

use protocol::update::{Ineligibility, UpdateStatus};

pub const LOCAL_NETWORK_CAVEAT: &str = "macOS may ask for Local Network access again after the update. It asks because the new build is a different signature to it, not because anything changed about what preman does.";
const MAC: &str = "darwin";
const WINDOWS: &str = "win32";
const BYTES_PER_MB: f64 = 1_048_576.0;
const PERCENT: f64 = 100.0;

/// What a person installs preman from on `platform`.
fn installer(platform: &str) -> &'static str {
    match platform {
        MAC => "the DMG",
        WINDOWS => "the installer",
        _ => "the release page",
    }
}

/// `INELIGIBILITY_REASON`.
pub fn ineligibility_reason(reason: Ineligibility, platform: &str) -> String {
    let installer = installer(platform);
    match reason {
        Ineligibility::Unpackaged => "This is a development build. Updates apply to the installed app only.".to_owned(),
        Ineligibility::Translocated => {
            "macOS is running preman from a temporary copy. Move it to Applications and reopen it.".to_owned()
        }
        Ineligibility::ReadOnlyVolume => {
            "preman is running from a disk image. Drag it to Applications and reopen it.".to_owned()
        }
        Ineligibility::NotWritable => {
            format!("preman cannot write to the folder it is installed in. Install the next version from {installer}.")
        }
        Ineligibility::Architecture => {
            format!("There is no published update for this machine. Install from {installer} when one appears.")
        }
        Ineligibility::PackageManaged => "Updates for this install come from your package manager.".to_owned(),
    }
}

/// `formatSize`: whole megabytes, as `toFixed(0)` rounds them.
pub fn format_size(bytes: u64) -> String {
    format!("{} MB", (bytes as f64 / BYTES_PER_MB).round())
}

/// `downloadPercent`: only while downloading something of a known size.
pub fn download_percent(status: &UpdateStatus) -> Option<u64> {
    match status {
        UpdateStatus::Downloading {
            received_bytes,
            total_bytes,
            ..
        } if *total_bytes > 0 => Some(
            ((*received_bytes as f64 / *total_bytes as f64) * PERCENT)
                .round()
                .min(PERCENT) as u64,
        ),
        _ => None,
    }
}

/// `updateHeadline`: the Status row's sentence.
pub fn update_headline(status: &UpdateStatus, platform: &str) -> String {
    match status {
        UpdateStatus::Idle => "Not checked yet".to_owned(),
        UpdateStatus::Checking => "Checking…".to_owned(),
        UpdateStatus::Current => "Up to date".to_owned(),
        UpdateStatus::Unsupported { reason } => ineligibility_reason(*reason, platform),
        UpdateStatus::Available {
            version, size_bytes, ..
        } => format!("Version {version} is available ({})", format_size(*size_bytes)),
        UpdateStatus::Released { version, .. } => {
            format!("Version {version} is available from your package manager")
        }
        UpdateStatus::Downloading { version, .. } => match download_percent(status) {
            Some(percent) => format!("Downloading {version}… {percent}%"),
            None => format!("Downloading {version}…"),
        },
        UpdateStatus::Ready { version } => format!("Version {version} is ready to install"),
        UpdateStatus::Failed { message, .. } => message.clone(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipAction {
    Download,
    Install,
    /// The release page, for an install that cannot take the update itself.
    OpenNotes,
}

/// `UpdateChip`: the title bar's word on an update, for the phases worth interrupting for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateChip {
    pub label: &'static str,
    pub detail: String,
    pub title: String,
    pub action: Option<ChipAction>,
}

/// `updateChip`.
pub fn update_chip(status: &UpdateStatus, platform: &str) -> Option<UpdateChip> {
    let title = update_headline(status, platform);
    match status {
        UpdateStatus::Available { version, .. } => Some(UpdateChip {
            label: "Update",
            detail: version.clone(),
            title,
            action: Some(ChipAction::Download),
        }),
        UpdateStatus::Released { version, .. } => Some(UpdateChip {
            label: "Update",
            detail: version.clone(),
            title,
            action: Some(ChipAction::OpenNotes),
        }),
        UpdateStatus::Downloading { version, .. } => Some(UpdateChip {
            label: "Downloading",
            detail: download_percent(status).map_or_else(|| version.clone(), |percent| format!("{percent}%")),
            title,
            action: None,
        }),
        UpdateStatus::Ready { version } => Some(UpdateChip {
            label: "Restart to update",
            detail: version.clone(),
            title,
            action: Some(ChipAction::Install),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn downloading(received: u64, total: u64) -> UpdateStatus {
        UpdateStatus::Downloading {
            version: "1.3.0".to_owned(),
            received_bytes: received,
            total_bytes: total,
        }
    }

    #[test]
    fn given_each_phase_when_headlined_then_it_reads_as_electrons() {
        let available = UpdateStatus::Available {
            version: "1.3.0".to_owned(),
            notes_url: "https://x".to_owned(),
            size_bytes: 94 * 1_048_576 + 600_000,
        };
        assert_eq!(update_headline(&available, MAC), "Version 1.3.0 is available (95 MB)");
        assert_eq!(update_headline(&UpdateStatus::Idle, MAC), "Not checked yet");
        assert_eq!(update_headline(&downloading(1, 4), MAC), "Downloading 1.3.0… 25%");
        assert_eq!(update_headline(&downloading(1, 0), MAC), "Downloading 1.3.0…");
        assert_eq!(
            update_headline(
                &UpdateStatus::Ready {
                    version: "1.3.0".to_owned()
                },
                MAC
            ),
            "Version 1.3.0 is ready to install"
        );
        let failed = UpdateStatus::Failed {
            message: "This update could not be verified.".to_owned(),
            details: vec![],
        };
        assert_eq!(update_headline(&failed, MAC), "This update could not be verified.");
    }

    #[test]
    fn given_a_reason_when_worded_then_it_names_what_this_machine_installs_from() {
        assert_eq!(
            ineligibility_reason(Ineligibility::NotWritable, MAC),
            "preman cannot write to the folder it is installed in. Install the next version from the DMG."
        );
        assert_eq!(
            ineligibility_reason(Ineligibility::Architecture, WINDOWS),
            "There is no published update for this machine. Install from the installer when one appears."
        );
        assert!(ineligibility_reason(Ineligibility::NotWritable, "linux").ends_with("from the release page."));
    }

    #[test]
    fn given_each_phase_when_a_chip_is_asked_then_only_the_ones_worth_interrupting_for_have_one() {
        let quiet = [
            UpdateStatus::Idle,
            UpdateStatus::Checking,
            UpdateStatus::Current,
            UpdateStatus::Unsupported {
                reason: Ineligibility::Unpackaged,
            },
            UpdateStatus::Failed {
                message: "m".to_owned(),
                details: vec![],
            },
        ];
        for status in quiet {
            assert_eq!(update_chip(&status, MAC), None, "{status:?}");
        }
        let available = UpdateStatus::Available {
            version: "1.3.0".to_owned(),
            notes_url: "https://x".to_owned(),
            size_bytes: 1,
        };
        assert_eq!(
            update_chip(&available, MAC).and_then(|chip| chip.action),
            Some(ChipAction::Download)
        );
        let ready = UpdateStatus::Ready {
            version: "1.3.0".to_owned(),
        };
        let chip = update_chip(&ready, MAC).expect("chip");
        assert_eq!(
            (chip.label, chip.action),
            ("Restart to update", Some(ChipAction::Install))
        );
        let released = UpdateStatus::Released {
            version: "1.3.0".to_owned(),
            notes_url: "https://x".to_owned(),
        };
        assert_eq!(
            update_chip(&released, "linux").and_then(|chip| chip.action),
            Some(ChipAction::OpenNotes)
        );
        let half = update_chip(&downloading(5, 10), MAC).expect("chip");
        assert_eq!((half.detail.as_str(), half.action), ("50%", None));
        assert_eq!(update_chip(&downloading(5, 0), MAC).expect("chip").detail, "1.3.0");
        assert_eq!(download_percent(&downloading(11, 10)), Some(100));
    }
}
