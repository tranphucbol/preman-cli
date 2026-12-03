//! The updater's seat in the shell: `main.ts`'s update wiring around `preman-update`.
//!
//! The state machine is the crate's; this module gives it the network (`ureq` over the rustls the
//! engine already links), the facts about where this copy is installed, the app data it remembers
//! a skipped version and the auto-check preference in, and the commands and the `update-state`
//! event the page reads.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use crate::update::updater::{Download, Level as UpdateLevel};
use crate::update::{Facts, Host, Settings, Target, Trigger, Trust, Updater};
use protocol::update::{UpdateStatus, UpdateView};
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::Shell;
use crate::diagnostics::Level;
use crate::store::now_ms;

pub const UPDATE_STATE_EVENT: &str = "update-state";
/// Where every release publishes its manifests: the latest release's assets, so the URL never moves.
const RELEASE_DOWNLOADS: &str = "https://github.com/tranphucbol/preman-cli/releases/latest/download/";
const AUTO_CHECK_KEY: &str = "autoCheckUpdates";
const AUTO_CHECK_DEFAULT: bool = true;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(30);
/// The command answers before the app quits, as `e2e_quit` does: the page is not left waiting.
const QUIT_DELAY: Duration = Duration::from_millis(100);
const WRITE_PROBE_PREFIX: &str = ".preman-write-probe-";
const NOTES_URL_PREFIX: &str = "https://";
/// Where the AppImage runtime says the running AppImage is.
#[cfg(target_os = "linux")]
const APPIMAGE_ENV: &str = "APPIMAGE";
/// What the AppImage runtime sets for the copy that is quitting; the new one sets its own.
#[cfg(target_os = "linux")]
const APPIMAGE_RUNTIME_ENV: [&str; 4] = ["APPIMAGE", "APPDIR", "ARGV0", "OWD"];
/// A `.deb` puts the binary here; a package manager owns what is under it.
#[cfg(target_os = "linux")]
const PACKAGE_MANAGED_PREFIX: &str = "/usr/";
/// What Tauri's NSIS installer leaves beside the executable it installed.
#[cfg(target_os = "windows")]
const WINDOWS_UNINSTALLER: &str = "uninstall.exe";
#[cfg(target_os = "windows")]
const DETACHED_PROCESS: u32 = 0x0000_0008;
#[cfg(target_os = "windows")]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The e2e build's stand-ins (ADR-019): a local manifest server, the key its spec signs with, and a
/// fake install the swap may replace. A release build reads none of them.
#[cfg(feature = "e2e")]
const MANIFEST_URL_ENV: &str = "PREMAN_UPDATE_MANIFEST_URL";
#[cfg(feature = "e2e")]
const PUBLIC_KEY_ENV: &str = "PREMAN_UPDATE_PUBLIC_KEY";
#[cfg(feature = "e2e")]
const INSTALL_PATH_ENV: &str = "PREMAN_UPDATE_INSTALL_PATH";
#[cfg(feature = "e2e")]
const LOOPBACK_ASSET_PREFIX: &str = "http://127.0.0.1:";

pub type AppUpdater = Arc<Updater<AppHost>>;

pub struct AppHost {
    app: AppHandle,
    agent: ureq::Agent,
}

#[cfg(any(feature = "e2e", target_os = "linux"))]
fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

impl AppHost {
    fn shell(&self) -> Option<State<'_, Shell>> {
        self.app.try_state::<Shell>()
    }
}

impl Host for AppHost {
    fn open(&self, url: &str) -> Result<Download, String> {
        let response = self.agent.get(url).call().map_err(|error| match error {
            ureq::Error::StatusCode(status) => format!("{url} answered {status}"),
            other => other.to_string(),
        })?;
        let body = response.into_body();
        Ok(Download {
            length: body.content_length(),
            body: Box::new(body.into_reader()),
        })
    }

    fn facts(&self) -> Facts {
        install_facts(Target::current())
    }

    fn report(&self, status: &UpdateStatus) {
        let _ = self.app.emit(UPDATE_STATE_EVENT, status);
    }

    fn note(&self, level: UpdateLevel, line: &str) {
        let level = match level {
            UpdateLevel::Info => Level::Info,
            UpdateLevel::Warn => Level::Warn,
            UpdateLevel::Error => Level::Error,
        };
        if let Some(shell) = self.shell() {
            shell.note(level, line);
        }
    }

    fn skipped_version(&self) -> Option<String> {
        self.shell()?.store.read().skipped_update_version
    }

    fn skip_version(&self, version: &str) {
        if let Some(shell) = self.shell()
            && let Err(error) = shell
                .store
                .update(|state| state.skipped_update_version = Some(version.to_owned()))
        {
            shell.note(Level::Error, &format!("the skipped update could not be saved: {error}"));
        }
    }

    /// `markChecked`: written for Electron's sake, which writes it too; nothing reads it.
    fn mark_checked(&self) {
        if let Some(shell) = self.shell() {
            let _ = shell.store.update(|state| state.last_update_check_at = Some(now_ms()));
        }
    }

    fn launch(&self, program: &str, args: &[String]) -> Result<(), String> {
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // Its own process group: nothing sent to this app's group on the way out reaches it.
            command.process_group(0);
        }
        #[cfg(target_os = "linux")]
        for name in APPIMAGE_RUNTIME_ENV {
            command.env_remove(name);
        }
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
        }
        command.spawn().map(drop).map_err(|error| error.to_string())
    }
}

/// Whether a file could be made in `dir` now: `fs.access(W_OK)` answers for the user, this for
/// the volume and its permissions together, which is what the swap needs.
fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!("{WRITE_PROBE_PREFIX}{}", std::process::id()));
    let made = std::fs::File::create(&probe).is_ok();
    if made {
        let _ = std::fs::remove_file(&probe);
    }
    made
}

/// The running executable with its symlinks resolved, as `realpath(process.execPath)`.
fn executable() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    std::fs::canonicalize(&exe).unwrap_or(exe)
}

/// What this copy replaces when it updates, and whether an installer put it there.
fn installed() -> (String, bool, bool) {
    let exe = executable();
    let exe_text = exe.to_string_lossy().into_owned();
    let release = !cfg!(debug_assertions);
    #[cfg(target_os = "macos")]
    {
        match crate::update::bundle_path_from(&exe_text) {
            Some(bundle) => (bundle, release, false),
            None => (exe_text, false, false),
        }
    }
    #[cfg(target_os = "windows")]
    {
        let installer = exe.parent().is_some_and(|dir| dir.join(WINDOWS_UNINSTALLER).is_file());
        (exe_text, release && installer, false)
    }
    #[cfg(target_os = "linux")]
    {
        match env(APPIMAGE_ENV) {
            Some(appimage) => (appimage, release, false),
            None => {
                let managed = exe_text.starts_with(PACKAGE_MANAGED_PREFIX);
                (exe_text, release, managed)
            }
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        (exe_text, false, false)
    }
}

fn install_facts(target: Target) -> Facts {
    #[cfg(feature = "e2e")]
    let (install_path, packaged, package_managed) = match env(INSTALL_PATH_ENV) {
        Some(path) => (path, true, false),
        None => installed(),
    };
    #[cfg(not(feature = "e2e"))]
    let (install_path, packaged, package_managed) = installed();
    let parent_writable = Path::new(&install_path).parent().is_some_and(writable);
    Facts {
        packaged,
        install_path,
        parent_writable,
        package_managed,
        target,
    }
}

fn manifest_url(target: Target) -> String {
    #[cfg(feature = "e2e")]
    if let Some(url) = env(MANIFEST_URL_ENV) {
        return url;
    }
    format!("{RELEASE_DOWNLOADS}{}", target.manifest_name())
}

fn trust(diagnostics: &crate::diagnostics::Diagnostics) -> Trust {
    let trust = Trust::release();
    #[cfg(feature = "e2e")]
    if let Some(pem) = env(PUBLIC_KEY_ENV) {
        return match crate::update::manifest::PublicKey::from_pem(&pem) {
            Ok(key) => Trust {
                keys: vec![key],
                asset_url_prefixes: trust
                    .asset_url_prefixes
                    .into_iter()
                    .chain([LOOPBACK_ASSET_PREFIX.to_owned()])
                    .collect(),
            },
            Err(error) => {
                diagnostics.write(Level::Error, &error);
                trust
            }
        };
    }
    let _ = diagnostics;
    trust
}

/// Whether the schedule may run: always in a release, and in the e2e build only against the
/// spec's own server, so no other spec reaches the network.
fn schedules() -> bool {
    #[cfg(feature = "e2e")]
    return env(MANIFEST_URL_ENV).is_some();
    #[cfg(not(feature = "e2e"))]
    true
}

pub fn create(app: &AppHandle, diagnostics: &crate::diagnostics::Diagnostics) -> AppUpdater {
    let target = Target::current();
    let version = app.package_info().version.to_string();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_recv_response(Some(RESPONSE_TIMEOUT))
        .user_agent(format!("preman/{version}"))
        .build()
        .into();
    Updater::new(
        AppHost {
            app: app.clone(),
            agent,
        },
        Settings {
            manifest_url: manifest_url(target),
            current_version: version,
            target,
            trust: trust(diagnostics),
            temp_dir: std::env::temp_dir(),
        },
    )
}

pub fn auto_check(shell: &Shell) -> bool {
    shell
        .store
        .read()
        .preferences
        .get(AUTO_CHECK_KEY)
        .and_then(Value::as_bool)
        .unwrap_or(AUTO_CHECK_DEFAULT)
}

/// The window has loaded: `did-finish-load`'s `schedule(prefs.autoCheckUpdates)`.
pub fn start(updater: &AppUpdater, shell: &Shell) {
    updater.schedule(schedules() && auto_check(shell));
}

/// A check the reader asked for, off the thread that asked.
pub fn check_manually(updater: &AppUpdater) {
    let updater = Arc::clone(updater);
    std::thread::spawn(move || updater.check(Trigger::Manual));
}

#[tauri::command]
pub fn update_view(updater: State<'_, AppUpdater>, shell: State<'_, Shell>) -> UpdateView {
    UpdateView {
        running_version: updater.current_version().to_owned(),
        platform: Target::current().platform.to_owned(),
        auto_check: auto_check(&shell),
        status: updater.status(),
    }
}

#[tauri::command]
pub fn check_for_update(updater: State<'_, AppUpdater>) {
    check_manually(&updater);
}

#[tauri::command]
pub fn download_update(updater: State<'_, AppUpdater>) {
    let updater = Arc::clone(&updater);
    std::thread::spawn(move || updater.download());
}

/// `installUpdate`: the swap script started, then the app quits so it can run.
#[tauri::command]
pub fn install_update(app: AppHandle, updater: State<'_, AppUpdater>) -> bool {
    if !updater.install() {
        return false;
    }
    std::thread::spawn(move || {
        std::thread::sleep(QUIT_DELAY);
        app.exit(0);
    });
    true
}

#[tauri::command]
pub fn skip_update(updater: State<'_, AppUpdater>, version: String) {
    updater.skip(&version);
}

/// The Updates section's checkbox: Electron's `savePreferences` rescheduling when it changed.
#[tauri::command]
pub fn set_auto_check(updater: State<'_, AppUpdater>, shell: State<'_, Shell>, enabled: bool) -> Result<(), String> {
    shell
        .store
        .update(|state| {
            state
                .preferences
                .insert(AUTO_CHECK_KEY.to_owned(), Value::Bool(enabled))
        })
        .map_err(|error| error.to_string())?;
    updater.schedule(schedules() && enabled);
    Ok(())
}

/// The release page of the version the status names, in the browser: what a `.deb` install is
/// offered instead of a download. The page names no URL, so it can open nothing else.
#[tauri::command]
pub fn open_update_notes(updater: State<'_, AppUpdater>) -> Result<(), String> {
    let notes = match updater.status() {
        UpdateStatus::Available { notes_url, .. } | UpdateStatus::Released { notes_url, .. } => notes_url,
        _ => return Ok(()),
    };
    if !notes.starts_with(NOTES_URL_PREFIX) {
        return Ok(());
    }
    open_in_browser(&notes).map_err(|error| error.to_string())
}

fn open_in_browser(url: &str) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = Command::new("explorer");
        command.arg(url);
        command
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut command = Command::new("xdg-open");
    #[cfg(not(target_os = "windows"))]
    command.arg(url);
    command.spawn().map(drop)
}
