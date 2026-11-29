//! Whether this copy of preman can replace itself: port of `eligibility.ts`, widened from one
//! machine (macOS arm64) to the four ADR-023 ships, and to the `.deb`, which ADR-025 leaves to
//! its package manager.
//!
//! Pure: the caller gathers the facts, so a test can name a translocated path without making one.

use protocol::update::Ineligibility;

use crate::update::{Platform, Target};

const TRANSLOCATION_MARKER: &str = "/AppTranslocation/";
const READ_ONLY_PREFIX: &str = "/Volumes/";
#[cfg(any(target_os = "macos", test))]
const BUNDLE_SUFFIX: &str = ".app";
/// `<bundle>.app/Contents/MacOS/<executable>`: the bundle is three components above.
#[cfg(any(target_os = "macos", test))]
const EXECUTABLE_DEPTH: usize = 3;
/// What ADR-023 publishes a build for.
const SUPPORTED: [(&str, &str); 4] = [
    ("darwin", "arm64"),
    ("darwin", "x64"),
    ("win32", "x64"),
    ("linux", "x64"),
];

/// What eligibility is decided from, gathered at the moment it is asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    /// A release build running from where an installer put it.
    pub packaged: bool,
    /// What the swap replaces: the `.app` bundle, the `.exe`, or the `.AppImage`.
    pub install_path: String,
    pub parent_writable: bool,
    /// Installed by a package manager (the `.deb`).
    pub package_managed: bool,
    pub target: Target,
}

/// `bundlePathFrom`: the `.app` around a macOS executable, if it is in one.
#[cfg(any(target_os = "macos", test))]
pub fn bundle_path_from(executable: &str) -> Option<String> {
    let parts: Vec<&str> = executable.split('/').collect();
    if parts.len() <= EXECUTABLE_DEPTH {
        return None;
    }
    let bundle = parts[..parts.len() - EXECUTABLE_DEPTH].join("/");
    bundle.ends_with(BUNDLE_SUFFIX).then_some(bundle)
}

/// `updateEligibility`: why this install cannot replace itself, or `None` when it can.
pub fn update_eligibility(facts: &Facts) -> Option<Ineligibility> {
    if !facts.packaged {
        return Some(Ineligibility::Unpackaged);
    }
    if facts.package_managed {
        return Some(Ineligibility::PackageManaged);
    }
    let platform = facts.target.kind();
    if !platform.is_some_and(|platform| facts.install_path.ends_with(platform.install_suffix())) {
        return Some(Ineligibility::Unpackaged);
    }
    if !SUPPORTED.contains(&(facts.target.platform, facts.target.arch)) {
        return Some(Ineligibility::Architecture);
    }
    if platform == Some(Platform::Mac) {
        if facts.install_path.contains(TRANSLOCATION_MARKER) {
            return Some(Ineligibility::Translocated);
        }
        if facts.install_path.starts_with(READ_ONLY_PREFIX) {
            return Some(Ineligibility::ReadOnlyVolume);
        }
    }
    if !facts.parent_writable {
        return Some(Ineligibility::NotWritable);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eligible() -> Facts {
        Facts {
            packaged: true,
            install_path: "/Applications/preman.app".to_owned(),
            parent_writable: true,
            package_managed: false,
            target: Target {
                platform: "darwin",
                arch: "arm64",
            },
        }
    }

    #[test]
    fn given_each_fact_when_decided_then_its_reason_is_named() {
        assert_eq!(update_eligibility(&eligible()), None);
        let cases = [
            (
                Facts {
                    packaged: false,
                    ..eligible()
                },
                Ineligibility::Unpackaged,
            ),
            (
                Facts {
                    install_path: "/private/var/folders/ab/T/AppTranslocation/1E2D-4C/d/preman.app".to_owned(),
                    ..eligible()
                },
                Ineligibility::Translocated,
            ),
            (
                Facts {
                    install_path: "/Volumes/preman 1.2.3/preman.app".to_owned(),
                    ..eligible()
                },
                Ineligibility::ReadOnlyVolume,
            ),
            (
                Facts {
                    parent_writable: false,
                    ..eligible()
                },
                Ineligibility::NotWritable,
            ),
            (
                Facts {
                    target: Target {
                        platform: "linux",
                        arch: "arm64",
                    },
                    install_path: "/home/a/preman.AppImage".to_owned(),
                    ..eligible()
                },
                Ineligibility::Architecture,
            ),
            (
                Facts {
                    target: Target {
                        platform: "linux",
                        arch: "x64",
                    },
                    install_path: "/usr/bin/preman".to_owned(),
                    package_managed: true,
                    ..eligible()
                },
                Ineligibility::PackageManaged,
            ),
            (
                Facts {
                    install_path: "/Users/a/target/release/preman".to_owned(),
                    ..eligible()
                },
                Ineligibility::Unpackaged,
            ),
        ];
        for (facts, reason) in cases {
            assert_eq!(update_eligibility(&facts), Some(reason), "{facts:?}");
        }
    }

    #[test]
    fn given_the_other_shipped_machines_when_decided_then_they_are_eligible() {
        let windows = Facts {
            install_path: r"C:\Users\a\AppData\Local\preman\preman.exe".to_owned(),
            target: Target {
                platform: "win32",
                arch: "x64",
            },
            ..eligible()
        };
        let appimage = Facts {
            install_path: "/home/a/Applications/preman_1.2.3_amd64.AppImage".to_owned(),
            target: Target {
                platform: "linux",
                arch: "x64",
            },
            ..eligible()
        };
        let intel = Facts {
            target: Target {
                platform: "darwin",
                arch: "x64",
            },
            ..eligible()
        };
        for facts in [windows, appimage, intel] {
            assert_eq!(update_eligibility(&facts), None, "{facts:?}");
        }
    }

    #[test]
    fn given_an_executable_when_its_bundle_is_asked_then_only_one_inside_an_app_has_one() {
        assert_eq!(
            bundle_path_from("/Applications/preman.app/Contents/MacOS/preman").as_deref(),
            Some("/Applications/preman.app")
        );
        assert_eq!(bundle_path_from("/usr/local/bin/preman"), None);
        assert_eq!(bundle_path_from("/a/b/c"), None);
    }
}
