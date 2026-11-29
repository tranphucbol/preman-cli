//! `packages/cli/src/desktop.ts`: `preman open`, which hands the workspace to preman.app.

use core_errors_rs::PremanError;
use core_protobuf_rs::jsval::js_trim;
use core_workspace_rs::port::discover::require_workspace;

const MACOS: &str = "darwin";
const OPEN_COMMAND: &str = "open";
const BUNDLE_FLAG: &str = "-b";
pub const APP_BUNDLE_ID: &str = "dev.preman.desktop";
const RELEASES_URL: &str = "https://github.com/tranphucbol/preman-cli/releases/latest";

/// What `spawnSync` reports: `status` is `None` when the process never ran or was signalled.
pub struct Launch {
    pub status: Option<i32>,
    pub stderr: String,
    pub error: Option<String>,
}

/// `process.platform`.
pub fn node_platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => MACOS,
        "windows" => "win32",
        other => other,
    }
}

fn spawn_launcher(command: &str, args: &[&str]) -> Launch {
    match std::process::Command::new(command).args(args).output() {
        Ok(output) => Launch {
            status: output.status.code(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            error: None,
        },
        Err(error) => Launch {
            status: None,
            stderr: String::new(),
            error: Some(format!(
                "spawnSync {command} {}",
                crate::nodefs::code(&error)
            )),
        },
    }
}

/// `openInApp`, with the platform and launcher as arguments so a test never starts the app.
pub fn open_in_app_with(
    dir: &str,
    platform: &str,
    launch: &dyn Fn(&str, &[&str]) -> Launch,
) -> Result<String, PremanError> {
    if platform != MACOS {
        return Err(PremanError::new(
            "preman open needs the desktop app, which is only packaged for macOS",
        )
        .with_details([format!(
            "this is {platform}; every other command works here without it"
        )]));
    }
    let root = require_workspace(dir)?.root;
    let result = launch(OPEN_COMMAND, &[BUNDLE_FLAG, APP_BUNDLE_ID, &root]);
    if result.error.is_none() && result.status == Some(0) {
        return Ok(root);
    }
    let said = result
        .error
        .unwrap_or_else(|| js_trim(&result.stderr).to_string());
    let mut details = Vec::new();
    if !said.is_empty() {
        details.push(said);
    }
    details.push(format!(
        "is preman.app installed? The DMG is on {RELEASES_URL}"
    ));
    Err(PremanError::new(format!("could not open {root} in the preman app")).with_details(details))
}

pub fn open_in_app(dir: &str) -> Result<String, PremanError> {
    open_in_app_with(dir, node_platform(), &spawn_launcher)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_linux_when_opened_then_it_says_the_app_is_macos_only() {
        let error = open_in_app_with(".", "linux", &|_, _| Launch {
            status: Some(0),
            stderr: String::new(),
            error: None,
        })
        .err()
        .unwrap_or_default();
        assert_eq!(
            error.message,
            "preman open needs the desktop app, which is only packaged for macOS"
        );
        assert_eq!(
            error.details,
            ["this is linux; every other command works here without it"]
        );
    }

    #[test]
    fn given_a_failed_launch_when_opened_then_stderr_is_the_first_detail() {
        let dir = tempfile::tempdir().ok();
        let Some(dir) = dir else { return };
        let collections = dir.path().join("postman/collections/acme");
        let _ = std::fs::create_dir_all(&collections);
        let _ = std::fs::write(dir.path().join(".postman"), "");
        let root = dir.path().to_string_lossy().into_owned();
        let launched = |_: &str, _: &[&str]| Launch {
            status: Some(1),
            stderr: "Unable to find application\n".into(),
            error: None,
        };
        if let Err(error) = open_in_app_with(&root, MACOS, &launched) {
            assert!(error.message.starts_with("could not open "));
            assert_eq!(error.details[0], "Unable to find application");
        }
    }
}
