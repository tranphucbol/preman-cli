//! The script that replaces the installed app once it has quit: port of `swap.ts`, plus the two
//! platforms Electron never updated on.
//!
//! An app cannot rename itself out from under its own running process on every platform, and it
//! cannot start its successor after it has exited, so the last step belongs to a detached script.
//! Every failure leaves the installed app exactly as it was: the backup is only removed after the
//! new copy is in place and looks runnable.

use std::path::Path;

use crate::update::Platform;

/// How long the script waits for preman to exit before it gives up without touching anything.
pub const SWAP_WAIT_SECONDS: u32 = 30;
const SWAP_POLL_SECONDS: u32 = 1;
const BACKUP_SUFFIX: &str = ".old";
const EXECUTABLE_RELATIVE_PATH: &str = "Contents/MacOS/preman";
/// Windows PowerShell 5.1 reads a script without a byte order mark in the ANSI code page, which
/// would mangle a user name outside it.
const UTF8_BOM: char = '\u{feff}';
/// PowerShell ends a single-quoted string at any of these, not only at `'`.
const POWERSHELL_QUOTES: [char; 5] = ['\'', '\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}'];
const POSIX_SHELL: &str = "/bin/sh";
const POWERSHELL: &str = "powershell.exe";
const POWERSHELL_ARGS: [&str; 6] = [
    "-NoProfile",
    "-NonInteractive",
    "-ExecutionPolicy",
    "Bypass",
    "-WindowStyle",
    "Hidden",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwapPlan {
    /// The process to outlive: the app that is about to quit.
    pub pid: u32,
    /// What is replaced: the `.app`, the `.exe` or the `.AppImage`.
    pub install_path: String,
    /// The new copy, inside `staging_path`, on the same volume as `install_path`.
    pub staged_path: String,
    pub staging_path: String,
}

/// The file the script is written to, under the temporary directory.
pub fn script_file(platform: Platform) -> &'static str {
    match platform {
        Platform::Windows => "preman-swap.ps1",
        Platform::Mac | Platform::Linux => "preman-swap.sh",
    }
}

/// The program and arguments that run the script at `script`.
pub fn launcher(platform: Platform, script: &Path) -> (String, Vec<String>) {
    let script = script.to_string_lossy().into_owned();
    match platform {
        Platform::Windows => {
            let mut args: Vec<String> = POWERSHELL_ARGS.iter().map(|arg| (*arg).to_owned()).collect();
            args.push("-File".to_owned());
            args.push(script);
            (POWERSHELL.to_owned(), args)
        }
        Platform::Mac | Platform::Linux => (POSIX_SHELL.to_owned(), vec![script]),
    }
}

/// The script for `platform`.
pub fn swap_script(platform: Platform, plan: &SwapPlan) -> String {
    match platform {
        Platform::Mac => mac_script(plan),
        Platform::Linux => appimage_script(plan),
        Platform::Windows => windows_script(plan),
    }
}

/// `quote` in `swap.ts`: single quotes, with each embedded one closed, escaped and reopened.
pub fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

fn powershell_quote(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('\'');
    for character in value.chars() {
        if POWERSHELL_QUOTES.contains(&character) {
            quoted.push(character);
        }
        quoted.push(character);
    }
    quoted.push('\'');
    quoted
}

/// Everything up to and including the check that the new copy is executable; shared by the two
/// POSIX scripts, and on macOS the text `swap.ts` writes.
fn posix_swap(plan: &SwapPlan, executable: &str) -> String {
    let pid = plan.pid;
    let limit = SWAP_WAIT_SECONDS;
    let interval = SWAP_POLL_SECONDS;
    let target = shell_quote(&plan.install_path);
    let staged = shell_quote(&plan.staged_path);
    let backup = shell_quote(&format!("{}{BACKUP_SUFFIX}", plan.install_path));
    let executable = shell_quote(executable);
    let staging = shell_quote(&plan.staging_path);
    format!(
        r#"#!/bin/sh
# Written by preman to replace itself. Safe to delete: it exits without touching anything
# if preman is still running, and removes nothing it has not already put back.
set -u

waited=0
while kill -0 {pid} 2>/dev/null; do
  if [ "$waited" -ge {limit} ]; then
    # Still running after {limit}s. Something is wrong that this script cannot see, so the
    # installed app is left exactly as it was.
    exit 1
  fi
  sleep {interval}
  waited=$((waited + {interval}))
done

# A stale backup from a run that died between the two renames below. Removing it here rather
# than leaving it is what keeps the second attempt identical to the first.
rm -rf {backup}

mv {target} {backup} || exit 1
if ! mv {staged} {target}; then
  mv {backup} {target}
  rm -rf {staging}
  exit 1
fi

# Did we just install something that runs? Shallow on purpose: proving a bundle is correct is
# not a decision /bin/sh should be making.
if [ ! -x {executable} ]; then
  rm -rf {target}
  mv {backup} {target}
  rm -rf {staging}
  exit 1
fi
"#
    )
}

fn mac_script(plan: &SwapPlan) -> String {
    let target = shell_quote(&plan.install_path);
    let backup = shell_quote(&format!("{}{BACKUP_SUFFIX}", plan.install_path));
    let staging = shell_quote(&plan.staging_path);
    let executable = format!("{}/{EXECUTABLE_RELATIVE_PATH}", plan.install_path);
    format!(
        r#"{}
# Belt and braces. The zip was fetched and written by preman itself, neither of which sets the
# attribute LaunchServices puts on a browser download - but a quarantined ad-hoc-signed app
# reports as damaged, and this is the one line that costs nothing and removes the whole class.
xattr -dr com.apple.quarantine {target} 2>/dev/null

open {target}
rm -rf {backup}
# The rename above took the bundle *out* of the staging directory and left it there. Nothing
# else can remove it: the process that made it has quit, and it sits beside the installed app.
rm -rf {staging}
"#,
        posix_swap(plan, &executable)
    )
}

fn appimage_script(plan: &SwapPlan) -> String {
    let target = shell_quote(&plan.install_path);
    let backup = shell_quote(&format!("{}{BACKUP_SUFFIX}", plan.install_path));
    let staging = shell_quote(&plan.staging_path);
    format!(
        r#"{}
# Detached from this script, which exits next: the new AppImage mounts itself and outlives it.
nohup {target} >/dev/null 2>&1 &
rm -rf {backup}
rm -rf {staging}
"#,
        posix_swap(plan, &plan.install_path)
    )
}

fn windows_script(plan: &SwapPlan) -> String {
    let pid = plan.pid;
    let limit = SWAP_WAIT_SECONDS;
    let interval = SWAP_POLL_SECONDS;
    let target = powershell_quote(&plan.install_path);
    let staged = powershell_quote(&plan.staged_path);
    let backup = powershell_quote(&format!("{}{BACKUP_SUFFIX}", plan.install_path));
    let staging = powershell_quote(&plan.staging_path);
    format!(
        r#"{UTF8_BOM}# Written by preman to replace itself. Safe to delete: it exits without touching anything
# if preman is still running, and removes nothing it has not already put back.
$ErrorActionPreference = 'Stop'

$waited = 0
while (Get-Process -Id {pid} -ErrorAction SilentlyContinue) {{
  if ($waited -ge {limit}) {{
    # Still running after {limit}s: the installed app is left exactly as it was.
    exit 1
  }}
  Start-Sleep -Seconds {interval}
  $waited += {interval}
}}

# A stale backup from a run that died between the two renames below.
Remove-Item -LiteralPath {backup} -Force -ErrorAction SilentlyContinue

try {{ Move-Item -LiteralPath {target} -Destination {backup} }} catch {{ exit 1 }}
try {{
  Move-Item -LiteralPath {staged} -Destination {target}
}} catch {{
  Move-Item -LiteralPath {backup} -Destination {target}
  Remove-Item -LiteralPath {staging} -Recurse -Force -ErrorAction SilentlyContinue
  exit 1
}}

Start-Process -FilePath {target}
# An engine process of the old app may still hold the backup open; the next update removes it.
Remove-Item -LiteralPath {backup} -Force -ErrorAction SilentlyContinue
Remove-Item -LiteralPath {staging} -Recurse -Force -ErrorAction SilentlyContinue
"#
    )
}

// The scripts are run for real, so the tests need a POSIX shell.
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::process::Command;
    use std::time::Duration;

    /// A process id no process has: the script must not wait on it.
    const DEAD_PID: u32 = 999_999;

    fn plan(root: &Path, pid: u32) -> SwapPlan {
        let staging = root.join(".preman-update-test");
        SwapPlan {
            pid,
            install_path: root.join("preman.app").to_string_lossy().into_owned(),
            staged_path: staging.join("preman.app").to_string_lossy().into_owned(),
            staging_path: staging.to_string_lossy().into_owned(),
        }
    }

    fn bundle(at: &Path, marker: &str, executable: bool) {
        let macos = at.join("Contents/MacOS");
        fs::create_dir_all(&macos).expect("bundle");
        fs::write(at.join("which"), marker).expect("marker");
        if executable {
            let binary = macos.join("preman");
            fs::write(&binary, "#!/bin/sh\n").expect("binary");
            set_mode(&binary, 0o755);
        }
    }

    fn set_mode(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod");
    }

    /// The macOS script with `open` taken out: a test must not launch the fake bundle.
    fn run(plan: &SwapPlan) -> (i32, PathBuf) {
        let text = mac_script(plan).replace(&format!("open {}", shell_quote(&plan.install_path)), ":");
        let script = Path::new(&plan.staging_path).parent().expect("root").join("swap.sh");
        fs::write(&script, text).expect("script");
        let status = Command::new(POSIX_SHELL).arg(&script).status().expect("sh");
        (status.code().unwrap_or(-1), script)
    }

    fn installed(plan: &SwapPlan) -> String {
        fs::read_to_string(Path::new(&plan.install_path).join("which")).unwrap_or_default()
    }

    fn root() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("My Apps");
        fs::create_dir_all(&root).expect("root");
        (dir, root)
    }

    #[test]
    fn given_paths_with_spaces_and_quotes_when_written_then_every_one_is_quoted() {
        let plan = SwapPlan {
            pid: 42,
            install_path: "/My Apps/it's preman.app".to_owned(),
            staged_path: "/My Apps/.preman-update-x/preman.app".to_owned(),
            staging_path: "/My Apps/.preman-update-x".to_owned(),
        };
        for platform in [Platform::Mac, Platform::Linux] {
            let script = swap_script(platform, &plan);
            assert!(script.contains(r"'/My Apps/it'\''s preman.app'"));
            assert!(!script.contains(" /My Apps"), "{script}");
            assert!(script.contains("kill -0 42 "));
        }
        let windows = swap_script(Platform::Windows, &plan);
        assert!(windows.starts_with(UTF8_BOM));
        assert!(windows.contains("'/My Apps/it''s preman.app'"));
        assert!(windows.contains("Get-Process -Id 42 "));
        assert_eq!(powershell_quote("a\u{2019}b"), "'a\u{2019}\u{2019}b'");
    }

    #[test]
    fn given_the_mac_script_when_written_then_it_checks_the_bundles_executable_and_opens_it() {
        let plan = SwapPlan {
            pid: 1,
            install_path: "/Applications/preman.app".to_owned(),
            staged_path: "/Applications/.preman-update-x/preman.app".to_owned(),
            staging_path: "/Applications/.preman-update-x".to_owned(),
        };
        let script = mac_script(&plan);
        assert!(script.contains("if [ ! -x '/Applications/preman.app/Contents/MacOS/preman' ]; then"));
        assert!(script.contains(
            "xattr -dr com.apple.quarantine '/Applications/preman.app' 2>/dev/null\n\nopen '/Applications/preman.app'\n"
        ));
        let appimage = appimage_script(&SwapPlan {
            install_path: "/home/a/preman.AppImage".to_owned(),
            ..plan
        });
        assert!(appimage.contains("if [ ! -x '/home/a/preman.AppImage' ]; then"));
        assert!(appimage.contains("nohup '/home/a/preman.AppImage' >/dev/null 2>&1 &"));
    }

    #[test]
    fn given_a_quit_app_when_the_script_runs_then_the_new_bundle_replaces_it_and_nothing_is_left() {
        let (_dir, root) = root();
        let plan = plan(&root, DEAD_PID);
        bundle(Path::new(&plan.install_path), "old", true);
        bundle(Path::new(&plan.staged_path), "new", true);
        let (status, _) = run(&plan);
        assert_eq!(status, 0);
        assert_eq!(installed(&plan), "new");
        assert!(!Path::new(&format!("{}.old", plan.install_path)).exists());
        assert!(!Path::new(&plan.staging_path).exists());
    }

    #[test]
    fn given_a_staged_bundle_without_its_executable_when_the_script_runs_then_the_old_one_is_restored() {
        let (_dir, root) = root();
        let plan = plan(&root, DEAD_PID);
        bundle(Path::new(&plan.install_path), "old", true);
        bundle(Path::new(&plan.staged_path), "new", false);
        let (status, _) = run(&plan);
        assert_eq!(status, 1);
        assert_eq!(installed(&plan), "old");
        assert!(!Path::new(&format!("{}.old", plan.install_path)).exists());
        assert!(!Path::new(&plan.staging_path).exists());
    }

    #[test]
    fn given_a_stale_backup_when_the_script_runs_then_it_is_replaced() {
        let (_dir, root) = root();
        let plan = plan(&root, DEAD_PID);
        bundle(Path::new(&plan.install_path), "old", true);
        bundle(Path::new(&plan.staged_path), "new", true);
        bundle(Path::new(&format!("{}.old", plan.install_path)), "stale", true);
        let (status, _) = run(&plan);
        assert_eq!(status, 0);
        assert_eq!(installed(&plan), "new");
        assert!(!Path::new(&format!("{}.old", plan.install_path)).exists());
    }

    #[test]
    fn given_a_running_app_when_the_script_starts_then_it_touches_nothing_while_it_waits() {
        let (_dir, root) = root();
        let plan = plan(&root, std::process::id());
        bundle(Path::new(&plan.install_path), "old", true);
        bundle(Path::new(&plan.staged_path), "new", true);
        let text = mac_script(&plan);
        let script = root.join("swap.sh");
        fs::write(&script, text).expect("script");
        let mut child = Command::new(POSIX_SHELL).arg(&script).spawn().expect("sh");
        std::thread::sleep(Duration::from_millis(1200));
        let still_waiting = child.try_wait().expect("wait").is_none();
        let _ = child.kill();
        let _ = child.wait();
        assert!(still_waiting);
        assert_eq!(installed(&plan), "old");
        assert!(Path::new(&plan.staged_path).exists());
    }
}
