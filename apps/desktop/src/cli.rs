//! The `preman` CLI the app carries (record 102): Settings → Command line puts it on the reader's
//! PATH, and every launch of a newer app brings the copy it put there up to date.
//!
//! The CLI's bytes are inside the app's own binary (`build.rs`), so the updater carries them on
//! every platform without a new payload. The app writes them to its data folder with the bundled
//! protos beside them, as `cargo xtask dist` lays out an archive, and then makes the command
//! reachable: a link in `~/.local/bin` on macOS and Linux, which needs no administrator, and the
//! folder itself at the front of the user's `Path` on Windows.

use std::borrow::Cow;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use protocol::cli::{CliView, PathHint};
use tauri::State;

use crate::Shell;
use crate::diagnostics::{Diagnostics, Level};

#[cfg(bundled_cli)]
const BUNDLED: Option<&[u8]> = Some(include_bytes!(env!("PREMAN_BUNDLED_CLI")));
#[cfg(not(bundled_cli))]
const BUNDLED: Option<&[u8]> = None;

#[cfg(windows)]
const EXE_NAME: &str = "preman.exe";
#[cfg(not(windows))]
const EXE_NAME: &str = "preman";
/// Under the platform's local data folder, beside nothing else of the app's: removing the CLI
/// removes this folder whole.
const HOME_PARTS: [&str; 2] = ["preman", "cli"];
/// Where `bundled_proto_root` looks beside an executable.
const PROTOS_PARTS: [&str; 2] = ["vendor", "google-protos"];
/// The XDG user executable folder macOS shells share by convention; no administrator owns it.
#[cfg(not(windows))]
const LINK_DIR_PARTS: [&str; 2] = [".local", "bin"];
const STAGING_PREFIX: &str = ".staging-";
/// A running `preman.exe` cannot be replaced, but it can be renamed out of the way.
#[cfg(windows)]
const REPLACED_SUFFIX: &str = ".old";
/// A login shell that reads its profile for longer than this is not waited on.
#[cfg(not(windows))]
const SHELL_PROBE_TIMEOUT: Duration = Duration::from_secs(3);
const PROBE_POLL: Duration = Duration::from_millis(20);
#[cfg(not(windows))]
const PATH_MARKER: &str = "__PREMAN_PATH__";
#[cfg(not(windows))]
const FALLBACK_SHELL: &str = "/bin/sh";
#[cfg(windows)]
const PATH_SEPARATOR: char = ';';
#[cfg(not(windows))]
const PATH_SEPARATOR: char = ':';
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const POWERSHELL: &str = "powershell.exe";
#[cfg(windows)]
const POWERSHELL_TIMEOUT: Duration = Duration::from_secs(10);
/// The folder the PowerShell scripts act on, passed in the environment so no path is quoted into
/// a script.
#[cfg(windows)]
const DIR_ENV: &str = "PREMAN_CLI_DIR";
/// The user's `Path` with the folder first and any earlier copy of it removed. Read and written
/// unexpanded, as an expandable string, so `%USERPROFILE%` entries stay what they were; setting
/// and clearing a variable through .NET is what tells running programs the environment changed.
#[cfg(windows)]
const ADD_TO_PATH: &str = r"$d = $env:PREMAN_CLI_DIR.TrimEnd('\')
$k = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
$p = [string]$k.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
$rest = @($p -split ';' | Where-Object { $_ -and ($_.TrimEnd('\') -ne $d) })
$k.SetValue('Path', ((@($d) + $rest) -join ';'), 'ExpandString')
$k.Close()
[Environment]::SetEnvironmentVariable('PREMAN_PATH_CHANGED', '1', 'User')
[Environment]::SetEnvironmentVariable('PREMAN_PATH_CHANGED', $null, 'User')";
#[cfg(windows)]
const REMOVE_FROM_PATH: &str = r"$d = $env:PREMAN_CLI_DIR.TrimEnd('\')
$k = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
$p = [string]$k.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
$rest = @($p -split ';' | Where-Object { $_ -and ($_.TrimEnd('\') -ne $d) })
$k.SetValue('Path', ($rest -join ';'), 'ExpandString')
$k.Close()
[Environment]::SetEnvironmentVariable('PREMAN_PATH_CHANGED', '1', 'User')
[Environment]::SetEnvironmentVariable('PREMAN_PATH_CHANGED', $null, 'User')";
/// What a new terminal's `Path` is: the machine's entries, then the user's.
#[cfg(windows)]
const READ_PATH: &str = r"$m = [Environment]::GetEnvironmentVariable('Path', 'Machine')
$u = [Environment]::GetEnvironmentVariable('Path', 'User')
[Console]::Out.Write([Environment]::ExpandEnvironmentVariables(($m, $u) -join ';'))";

/// The e2e build's stand-ins (ADR-019): a CLI to carry, and folders that are not the reader's. A
/// release build reads none of them.
#[cfg(feature = "e2e")]
const BUNDLED_ENV: &str = "PREMAN_CLI_BUNDLED";
#[cfg(feature = "e2e")]
const HOME_ENV: &str = "PREMAN_CLI_HOME";
#[cfg(feature = "e2e")]
const LINK_DIR_ENV: &str = "PREMAN_CLI_LINK_DIR";
#[cfg(feature = "e2e")]
const SEARCH_PATH_ENV: &str = "PREMAN_CLI_SEARCH_PATH";

#[cfg(feature = "e2e")]
fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

/// The bytes this app carries, if it carries any.
fn bundled() -> Option<Cow<'static, [u8]>> {
    #[cfg(feature = "e2e")]
    if let Some(file) = env(BUNDLED_ENV) {
        return std::fs::read(file).ok().map(Cow::Owned);
    }
    BUNDLED.map(Cow::Borrowed)
}

/// Where the CLI and the command that reaches it live.
#[derive(Clone, Debug)]
pub struct Layout {
    /// The folder the app writes the CLI and its protos into.
    home: PathBuf,
    /// The link the shell finds on macOS and Linux; Windows puts `home` itself on `Path`.
    link: Option<PathBuf>,
}

impl Layout {
    /// This reader's: under the local data folder, linked from `~/.local/bin`.
    fn current() -> Option<Self> {
        #[cfg(feature = "e2e")]
        if let Some(home) = env(HOME_ENV) {
            return Some(Self {
                home: PathBuf::from(home),
                link: env(LINK_DIR_ENV).map(|dir| Path::new(&dir).join(EXE_NAME)),
            });
        }
        let home = HOME_PARTS
            .iter()
            .fold(dirs::data_local_dir()?, |dir, part| dir.join(part));
        #[cfg(not(windows))]
        let link = Some(
            LINK_DIR_PARTS
                .iter()
                .fold(dirs::home_dir()?, |dir, part| dir.join(part))
                .join(EXE_NAME),
        );
        #[cfg(windows)]
        let link = None;
        Some(Self { home, link })
    }

    fn binary(&self) -> PathBuf {
        self.home.join(EXE_NAME)
    }

    fn protos(&self) -> PathBuf {
        PROTOS_PARTS.iter().fold(self.home.clone(), |dir, part| dir.join(part))
    }

    /// What the reader's PATH must hold for `preman` to reach this copy.
    fn command_dir(&self) -> PathBuf {
        self.link
            .as_deref()
            .and_then(Path::parent)
            .map_or_else(|| self.home.clone(), Path::to_path_buf)
    }

    fn command_path(&self) -> PathBuf {
        self.link.clone().unwrap_or_else(|| self.home.clone())
    }

    /// The copy is in place and the command reaches it. A link someone else has since taken
    /// means it is not: installing takes it back.
    fn installed(&self) -> bool {
        if !self.binary().is_file() {
            return false;
        }
        match &self.link {
            Some(link) => std::fs::read_link(link).is_ok_and(|target| target == self.binary()),
            None => true,
        }
    }
}

/// Writes `bytes` to `target` so that a reader sees the old file or the new one, never a part.
fn write_executable(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = target.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let staged = dir.join(format!("{STAGING_PREFIX}{}-{EXE_NAME}", std::process::id()));
    let written = (|| {
        let mut file = std::fs::File::create(&staged)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
        }
        #[cfg(windows)]
        if target.exists() {
            let replaced = dir.join(format!("{EXE_NAME}{REPLACED_SUFFIX}"));
            let _ = std::fs::remove_file(&replaced);
            std::fs::rename(target, &replaced)?;
        }
        std::fs::rename(&staged, target)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    written
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// The protos the app was installed with, copied whole over the CLI's: staged beside them, then
/// swapped in, so the CLI never reads half a tree.
fn write_protos(from: &Path, to: &Path) -> std::io::Result<()> {
    let parent = to.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    let staged = parent.join(format!("{STAGING_PREFIX}{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staged);
    if let Err(error) = copy_dir(from, &staged) {
        let _ = std::fs::remove_dir_all(&staged);
        return Err(error);
    }
    if to.exists() {
        std::fs::remove_dir_all(to)?;
    }
    std::fs::rename(&staged, to)
}

/// The CLI and its protos written into the layout's folder. The binary goes last: a refresh is
/// decided by its bytes, so one cut short before it is redone whole on the next launch.
fn write_copy(layout: &Layout, bytes: &[u8], protos: Option<&Path>) -> std::io::Result<()> {
    if let Some(protos) = protos {
        write_protos(protos, &layout.protos())?;
    }
    write_executable(&layout.binary(), bytes)
}

/// Install: the copy written, then the command pointed at it. Whatever was at the link before,
/// an npm install's or an older one's, is replaced: the reader asked for this copy.
pub fn install(layout: &Layout, bytes: &[u8], protos: Option<&Path>) -> std::io::Result<()> {
    write_copy(layout, bytes, protos)?;
    match &layout.link {
        Some(link) => point_link(link, &layout.binary()),
        None => change_user_path(&layout.home, true),
    }
}

#[cfg(unix)]
fn point_link(link: &Path, target: &Path) -> std::io::Result<()> {
    let dir = link.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let staged = dir.join(format!("{STAGING_PREFIX}{}-{EXE_NAME}", std::process::id()));
    let _ = std::fs::remove_file(&staged);
    std::os::unix::fs::symlink(target, &staged)?;
    // A rename over the old entry: there is no moment without a `preman`.
    std::fs::rename(&staged, link).inspect_err(|_| {
        let _ = std::fs::remove_file(&staged);
    })
}

#[cfg(not(unix))]
fn point_link(_link: &Path, _target: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Remove: the link if it is still this copy's, then the copy. Another `preman` at the link is the
/// reader's and stays.
pub fn uninstall(layout: &Layout) -> std::io::Result<()> {
    match &layout.link {
        Some(link) => {
            if std::fs::read_link(link).is_ok_and(|target| target == layout.binary()) {
                std::fs::remove_file(link)?;
            }
        }
        None => change_user_path(&layout.home, false)?,
    }
    match std::fs::remove_dir_all(&layout.home) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// The launch's check: a copy the reader installed that is not this app's CLI is rewritten.
/// Answers whether it was.
pub fn refresh(layout: &Layout, bytes: &[u8], protos: Option<&Path>) -> std::io::Result<bool> {
    let binary = layout.binary();
    if !binary.is_file() || same_bytes(&binary, bytes)? {
        return Ok(false);
    }
    write_copy(layout, bytes, protos)?;
    Ok(true)
}

fn same_bytes(file: &Path, bytes: &[u8]) -> std::io::Result<bool> {
    if std::fs::metadata(file)?.len() != bytes.len() as u64 {
        return Ok(false);
    }
    Ok(std::fs::read(file)? == bytes)
}

/// The protos this app reads, which the CLI it carries was built to find beside it.
fn app_protos() -> Option<PathBuf> {
    preman_workspace::atomic::bundled_proto_root().map(PathBuf::from)
}

/// Started once the app is up: an update brought a new CLI, so the copy on PATH follows it.
pub fn refresh_in_background(log: Arc<Diagnostics>) {
    let (Some(bytes), Some(layout)) = (bundled(), Layout::current()) else {
        return;
    };
    std::thread::spawn(move || match refresh(&layout, &bytes, app_protos().as_deref()) {
        Ok(true) => log.write(
            Level::Info,
            &format!("the command-line preman was updated: {}", layout.binary().display()),
        ),
        Ok(false) => {}
        Err(error) => log.write(
            Level::Warn,
            &format!(
                "the command-line preman could not be updated ({}): {error}",
                layout.binary().display()
            ),
        ),
    });
}

/// A child's whole output, or nothing if it ran past `timeout` (then it is killed).
fn output_within(command: &mut Command, timeout: Duration) -> Option<String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    // Read beside the wait: a profile that prints more than a pipe holds would otherwise stall.
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.read_to_string(&mut text);
        text
    });
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(PROBE_POLL),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    reader.join().ok()
}

/// The PATH a new terminal starts with. An app opened from the Finder or a launcher inherits
/// none of the reader's profile, so its own PATH is only the fallback.
fn terminal_path() -> Vec<PathBuf> {
    #[cfg(feature = "e2e")]
    if let Some(path) = env(SEARCH_PATH_ENV) {
        return split_path(&path);
    }
    probe_path()
        .or_else(|| std::env::var("PATH").ok())
        .map(|path| split_path(&path))
        .unwrap_or_default()
}

fn split_path(path: &str) -> Vec<PathBuf> {
    path.split(PATH_SEPARATOR)
        .filter(|entry| !entry.is_empty())
        .map(PathBuf::from)
        .collect()
}

#[cfg(not(windows))]
fn login_shell() -> String {
    std::env::var("SHELL")
        .ok()
        .filter(|shell| !shell.is_empty())
        .unwrap_or_else(|| FALLBACK_SHELL.to_owned())
}

/// An interactive login shell asked to print its PATH, after a marker that tells it apart from
/// anything the profile prints.
#[cfg(not(windows))]
fn probe_path() -> Option<String> {
    let script = format!("printf '{PATH_MARKER}%s\\n' \"$PATH\"");
    let text = output_within(Command::new(login_shell()).args(["-ilc", &script]), SHELL_PROBE_TIMEOUT)?;
    let line = text.lines().rev().find_map(|line| line.split_once(PATH_MARKER))?.1;
    Some(line.trim().to_owned())
}

#[cfg(windows)]
fn powershell(script: &str) -> Command {
    use std::os::windows::process::CommandExt;
    let mut command = Command::new(POWERSHELL);
    command
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .creation_flags(CREATE_NO_WINDOW);
    command
}

#[cfg(windows)]
fn probe_path() -> Option<String> {
    output_within(&mut powershell(READ_PATH), POWERSHELL_TIMEOUT)
}

#[cfg(windows)]
fn change_user_path(dir: &Path, add: bool) -> std::io::Result<()> {
    let script = if add { ADD_TO_PATH } else { REMOVE_FROM_PATH };
    let status = powershell(script)
        .env(DIR_ENV, dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(format!(
            "PowerShell could not change Path ({status})"
        )))
    }
}

#[cfg(not(windows))]
fn change_user_path(_dir: &Path, _add: bool) -> std::io::Result<()> {
    Ok(())
}

/// Two names for one folder or file: the same once links are followed, or the same text.
fn same_place(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => {
            let trim = |path: &Path| path.to_string_lossy().trim_end_matches(['/', '\\']).to_owned();
            #[cfg(windows)]
            return trim(a).eq_ignore_ascii_case(&trim(b));
            #[cfg(not(windows))]
            return trim(a) == trim(b);
        }
    }
}

/// The first `preman` on `path` that is not this copy, when it comes before this copy.
fn shadowing(path: &[PathBuf], layout: &Layout) -> Option<PathBuf> {
    let ours = layout.binary();
    path.iter()
        .map(|dir| dir.join(EXE_NAME))
        .find(|candidate| candidate.is_file())
        .filter(|found| !same_place(found, &ours))
}

/// The line that puts the link's folder on PATH, in the file the reader's shell reads.
#[cfg(not(windows))]
fn path_hint(dir: &Path) -> PathHint {
    let home = dirs::home_dir();
    let relative = home.as_deref().and_then(|home| dir.strip_prefix(home).ok());
    let shell = login_shell();
    let name = Path::new(&shell)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    if name == "fish" {
        let shown = relative.map_or_else(|| dir.display().to_string(), |rest| format!("~/{}", rest.display()));
        return PathHint {
            file: "~/.config/fish/config.fish".to_owned(),
            line: format!("fish_add_path {shown}"),
        };
    }
    let shown = relative.map_or_else(|| dir.display().to_string(), |rest| format!("$HOME/{}", rest.display()));
    let file = match name.as_str() {
        "zsh" => "~/.zshrc",
        "bash" if cfg!(target_os = "macos") => "~/.bash_profile",
        "bash" => "~/.bashrc",
        _ => "~/.profile",
    };
    PathHint {
        file: file.to_owned(),
        line: format!("export PATH=\"{shown}:$PATH\""),
    }
}

/// Windows puts the folder on `Path` itself; a new terminal has it.
#[cfg(windows)]
fn path_hint(_dir: &Path) -> PathHint {
    PathHint {
        file: String::new(),
        line: String::new(),
    }
}

fn view(layout: Option<&Layout>, version: &str) -> CliView {
    let bundled = bundled().is_some();
    let Some(layout) = layout else {
        return CliView {
            bundled,
            version: version.to_owned(),
            ..CliView::default()
        };
    };
    let installed = layout.installed();
    let dir = layout.command_dir();
    let path = terminal_path();
    let on_path = path.iter().any(|entry| same_place(entry, &dir));
    CliView {
        bundled,
        installed,
        version: version.to_owned(),
        command_path: layout.command_path().display().to_string(),
        on_path,
        shadowed_by: installed
            .then(|| shadowing(&path, layout))
            .flatten()
            .map(|found| found.display().to_string()),
        path_hint: (!on_path && cfg!(not(windows))).then(|| path_hint(&dir)),
    }
}

fn app_version(app: &tauri::AppHandle) -> String {
    app.package_info().version.to_string()
}

#[tauri::command(async)]
pub fn cli_view(app: tauri::AppHandle) -> CliView {
    view(Layout::current().as_ref(), &app_version(&app))
}

#[tauri::command(async)]
pub fn install_cli(app: tauri::AppHandle, shell: State<'_, Shell>) -> Result<CliView, String> {
    let bytes = bundled().ok_or_else(|| "This build of preman carries no command-line tool.".to_owned())?;
    let layout = Layout::current().ok_or_else(|| "There is no home folder to install into.".to_owned())?;
    install(&layout, &bytes, app_protos().as_deref()).map_err(|error| {
        let message = format!("the command-line preman could not be installed: {error}");
        shell.note(Level::Error, &message);
        message
    })?;
    shell.note(
        Level::Info,
        &format!(
            "the command-line preman was installed: {}",
            layout.command_path().display()
        ),
    );
    Ok(view(Some(&layout), &app_version(&app)))
}

#[tauri::command(async)]
pub fn uninstall_cli(app: tauri::AppHandle, shell: State<'_, Shell>) -> Result<CliView, String> {
    let layout = Layout::current().ok_or_else(|| "There is no home folder to remove from.".to_owned())?;
    uninstall(&layout).map_err(|error| {
        let message = format!("the command-line preman could not be removed: {error}");
        shell.note(Level::Error, &message);
        message
    })?;
    shell.note(Level::Info, "the command-line preman was removed");
    Ok(view(Some(&layout), &app_version(&app)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &[u8] = b"old preman";
    const NEW: &[u8] = b"new preman, longer";

    fn layout(root: &Path) -> Layout {
        Layout {
            home: root.join("data").join("cli"),
            link: cfg!(unix).then(|| root.join("bin").join(EXE_NAME)),
        }
    }

    fn protos(root: &Path) -> PathBuf {
        let protos = root.join("app-protos");
        let nested = protos.join("google").join("protobuf");
        std::fs::create_dir_all(&nested).ok();
        std::fs::write(nested.join("empty.proto"), "syntax = \"proto3\";").ok();
        protos
    }

    #[test]
    fn given_nothing_installed_when_installed_then_the_command_reaches_the_copy_and_its_protos() {
        let Ok(root) = tempfile::tempdir() else { return };
        let layout = layout(root.path());
        assert!(!layout.installed());
        assert!(install(&layout, NEW, Some(&protos(root.path()))).is_ok());
        assert!(layout.installed());
        assert_eq!(std::fs::read(layout.binary()).ok().as_deref(), Some(NEW));
        assert!(layout.protos().join("google/protobuf/empty.proto").is_file());
        if let Some(link) = &layout.link {
            assert_eq!(std::fs::read(link).ok().as_deref(), Some(NEW));
        }
    }

    #[cfg(unix)]
    #[test]
    fn given_another_preman_at_the_link_when_installed_then_it_is_replaced() {
        let Ok(root) = tempfile::tempdir() else { return };
        let layout = layout(root.path());
        let Some(link) = layout.link.clone() else { return };
        std::fs::create_dir_all(root.path().join("bin")).ok();
        std::fs::write(&link, OLD).ok();
        assert!(!layout.installed());
        assert!(install(&layout, NEW, None).is_ok());
        assert_eq!(std::fs::read_link(&link).ok(), Some(layout.binary()));
    }

    #[test]
    fn given_an_installed_copy_when_the_app_carries_other_bytes_then_a_refresh_rewrites_it() {
        let Ok(root) = tempfile::tempdir() else { return };
        let layout = layout(root.path());
        assert!(install(&layout, OLD, None).is_ok());
        assert!(refresh(&layout, NEW, Some(&protos(root.path()))).is_ok_and(|changed| changed));
        assert_eq!(std::fs::read(layout.binary()).ok().as_deref(), Some(NEW));
        assert!(layout.protos().join("google/protobuf/empty.proto").is_file());
        assert!(refresh(&layout, NEW, None).is_ok_and(|changed| !changed));
    }

    #[test]
    fn given_nothing_installed_when_refreshed_then_nothing_is_written() {
        let Ok(root) = tempfile::tempdir() else { return };
        let layout = layout(root.path());
        assert!(refresh(&layout, NEW, None).is_ok_and(|changed| !changed));
        assert!(!layout.home.exists());
    }

    #[test]
    fn given_an_installed_copy_when_removed_then_the_link_and_the_folder_are_gone() {
        let Ok(root) = tempfile::tempdir() else { return };
        let layout = layout(root.path());
        assert!(install(&layout, NEW, Some(&protos(root.path()))).is_ok());
        assert!(uninstall(&layout).is_ok());
        assert!(!layout.home.exists());
        if let Some(link) = &layout.link {
            assert!(std::fs::symlink_metadata(link).is_err());
        }
        assert!(uninstall(&layout).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn given_the_link_taken_by_another_preman_when_removed_then_that_one_stays() {
        let Ok(root) = tempfile::tempdir() else { return };
        let layout = layout(root.path());
        let Some(link) = layout.link.clone() else { return };
        assert!(install(&layout, NEW, None).is_ok());
        std::fs::remove_file(&link).ok();
        std::fs::write(&link, OLD).ok();
        assert!(uninstall(&layout).is_ok());
        assert_eq!(std::fs::read(&link).ok().as_deref(), Some(OLD));
    }

    #[test]
    fn given_another_preman_earlier_on_path_when_looked_up_then_it_is_named() {
        let Ok(root) = tempfile::tempdir() else { return };
        let layout = layout(root.path());
        assert!(install(&layout, NEW, None).is_ok());
        let other = root.path().join("other");
        std::fs::create_dir_all(&other).ok();
        std::fs::write(other.join(EXE_NAME), OLD).ok();
        let dir = layout.command_dir();
        assert_eq!(
            shadowing(&[other.clone(), dir.clone()], &layout),
            Some(other.join(EXE_NAME))
        );
        assert_eq!(shadowing(&[dir, other], &layout), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn given_a_folder_under_home_when_hinted_then_the_line_names_it_from_home() {
        let Some(home) = dirs::home_dir() else { return };
        let hint = path_hint(&home.join(".local").join("bin"));
        assert!(hint.line.contains(".local/bin"));
        assert!(!hint.line.contains(&*home.to_string_lossy()));
    }
}
