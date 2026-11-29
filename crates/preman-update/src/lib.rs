//! The desktop app replacing itself: port of `packages/desktop/src/main/update/` (ADR-017 keeps
//! repo ADR 054's design and its manifest, so this is not Tauri's updater plugin).
//!
//! A signed manifest names one payload per machine; `manifest` verifies it, `eligibility` says
//! whether this install can take it, `swap` writes the script that replaces the app once it has
//! quit, and `updater` is the state machine the window watches. Network, clock and app data are
//! the caller's (`Host`), so all of it is tested without a server.

pub mod eligibility;
pub mod manifest;
pub mod swap;
pub mod updater;

pub use eligibility::{Facts, bundle_path_from, update_eligibility};
pub use manifest::{Manifest, PublicKey, Rejection, Trust, verify_manifest};
pub use updater::{Host, Settings, Trigger, Updater};

/// Electron's release manifest, which the macOS arm64 build keeps reading so one URL updates both
/// the last Electron build and every Tauri one.
const LEGACY_MANIFEST: &str = "update-manifest.json";

/// A machine as Node names it (`process.platform`, `process.arch`): the names the manifest and its
/// file name use, so the release job writes what Electron already wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub platform: &'static str,
    pub arch: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Mac,
    Windows,
    Linux,
}

impl Platform {
    /// The end of what a swap replaces on this platform.
    pub fn install_suffix(self) -> &'static str {
        match self {
            Platform::Mac => ".app",
            Platform::Windows => ".exe",
            Platform::Linux => ".AppImage",
        }
    }
}

impl Target {
    /// The machine this binary was built for.
    pub fn current() -> Target {
        let platform = match std::env::consts::OS {
            "macos" => "darwin",
            "windows" => "win32",
            other => other,
        };
        let arch = match std::env::consts::ARCH {
            "aarch64" => "arm64",
            "x86_64" => "x64",
            other => other,
        };
        Target { platform, arch }
    }

    pub fn kind(self) -> Option<Platform> {
        match self.platform {
            "darwin" => Some(Platform::Mac),
            "win32" => Some(Platform::Windows),
            "linux" => Some(Platform::Linux),
            _ => None,
        }
    }

    /// The release asset this machine reads its manifest from.
    pub fn manifest_name(self) -> String {
        if self.platform == "darwin" && self.arch == "arm64" {
            LEGACY_MANIFEST.to_owned()
        } else {
            format!("update-manifest-{}-{}.json", self.platform, self.arch)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_each_shipped_machine_when_named_then_only_mac_arm64_reads_electrons_manifest() {
        let named = |platform, arch| Target { platform, arch }.manifest_name();
        assert_eq!(named("darwin", "arm64"), "update-manifest.json");
        assert_eq!(named("darwin", "x64"), "update-manifest-darwin-x64.json");
        assert_eq!(named("win32", "x64"), "update-manifest-win32-x64.json");
        assert_eq!(named("linux", "x64"), "update-manifest-linux-x64.json");
    }
}
