//! What decides which workspace a launch opens and what happens when another launch asks for one:
//! `main/launch.ts`, `main/workspaces.ts`, the workspace checks in `main/main.ts`, and the one app
//! per profile a second launch hands its folder to.

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use protocol::session::CreateWorkspaceResult;
use serde::{Deserialize, Serialize};

/// `WORKSPACE_MARKERS`: either one inside a directory makes it a Postman workspace. Not searched
/// for upward: a folder inside a workspace is not one.
pub const WORKSPACE_MARKERS: [&str; 2] = [".postman/resources.yaml", "postman/collections"];
pub const NOT_A_WORKSPACE_MESSAGE: &str = "That directory is not a Postman workspace";
pub const REFUSED_LAUNCH_PREFIX: &str = "asked to open a directory that is not a Postman workspace: ";
/// The workspace a launch opens, besides a folder named on the command line: the e2e suites' and
/// a developer's way to open one without touching the profile.
pub const WORKSPACE_ENV: &str = "PREMAN_WORKSPACE";
const SWITCH_PREFIX: &str = "-";

const WORKSPACE_PARENT_SEGMENTS: [&str; 4] = [".local", "share", "preman", "workspace"];
const SCAFFOLD_SEGMENTS: [&str; 2] = ["postman", "collections"];
const RESERVED_NAMES: [&str; 2] = [".", ".."];
const FIRST_PRINTABLE_CODE: u32 = 0x20;
const DELETE_CODE: u32 = 0x7f;
const EMPTY_NAME_MESSAGE: &str = "A workspace needs a name.";
const UNSAFE_NAME_MESSAGE: &str =
    "A workspace name must be a single directory name: no slashes, no control characters, and not . or ..";

/// The file a running app leaves in its profile so the next launch can find it.
const INSTANCE_FILE: &str = "instance";
const INSTANCE_CONNECT: Duration = Duration::from_millis(500);
const INSTANCE_ANSWER: Duration = Duration::from_secs(2);
const INSTANCE_OK: &str = "ok";

pub fn looks_like_workspace(root: &Path) -> bool {
    WORKSPACE_MARKERS.iter().any(|marker| root.join(marker).exists())
}

/// `notAWorkspace`'s detail line.
pub fn not_a_workspace_detail(root: &str) -> String {
    format!("Expected {} inside:\n{root}", WORKSPACE_MARKERS.join(" or "))
}

/// `workspaceArgument`: the last operand on the command line that is not a switch, resolved
/// against the directory the launch ran in. The bundled binary is never a default app, so no
/// entry script follows the executable.
pub fn workspace_argument(argv: &[String], cwd: &Path) -> Option<PathBuf> {
    let last = argv.iter().skip(1).rfind(|arg| !arg.starts_with(SWITCH_PREFIX))?;
    Some(normalize(&cwd.join(last)))
}

/// `path.resolve`'s `.` and `..` handling, without touching the file system.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// The workspace this launch was asked for: a folder on the command line, else `PREMAN_WORKSPACE`.
pub fn requested_workspace(argv: &[String], cwd: &Path) -> Option<PathBuf> {
    workspace_argument(argv, cwd).or_else(|| {
        std::env::var_os(WORKSPACE_ENV)
            .filter(|dir| !dir.is_empty())
            .map(|dir| normalize(&cwd.join(dir)))
    })
}

fn is_unsafe(name: &str) -> bool {
    RESERVED_NAMES.contains(&name)
        || name.contains(['/', '\\'])
        || name
            .chars()
            .any(|character| u32::from(character) < FIRST_PRINTABLE_CODE || u32::from(character) == DELETE_CODE)
}

fn remove_scaffold(root: &Path) {
    let mut made: Vec<PathBuf> = (1..=SCAFFOLD_SEGMENTS.len())
        .map(|count| {
            SCAFFOLD_SEGMENTS[..count]
                .iter()
                .fold(root.to_path_buf(), |dir, part| dir.join(part))
        })
        .collect();
    made.reverse();
    made.push(root.to_path_buf());
    for path in made {
        if std::fs::remove_dir(path).is_err() {
            return;
        }
    }
}

/// `createWorkspace`: a new empty workspace named `name` under `~/.local/share/preman/workspace`.
pub fn create_workspace(home: &Path, name: &str) -> CreateWorkspaceResult {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return CreateWorkspaceResult::refused(EMPTY_NAME_MESSAGE.to_owned());
    }
    if is_unsafe(trimmed) {
        return CreateWorkspaceResult::refused(UNSAFE_NAME_MESSAGE.to_owned());
    }
    let parent = WORKSPACE_PARENT_SEGMENTS
        .iter()
        .fold(home.to_path_buf(), |dir, part| dir.join(part));
    let root = parent.join(trimmed);
    if let Err(error) = std::fs::create_dir_all(&parent) {
        return CreateWorkspaceResult::refused(format!("Could not create {}: {error}", parent.display()));
    }
    if let Err(error) = std::fs::create_dir(&root) {
        return CreateWorkspaceResult::refused(match error.kind() {
            std::io::ErrorKind::AlreadyExists => format!(
                "{} already exists. Choose another name, or open it with Open workspace…",
                root.display()
            ),
            _ => format!("Could not create {}: {error}", root.display()),
        });
    }
    let scaffold = SCAFFOLD_SEGMENTS.iter().fold(root.clone(), |dir, part| dir.join(part));
    if let Err(error) = std::fs::create_dir_all(&scaffold) {
        remove_scaffold(&root);
        return CreateWorkspaceResult::refused(format!("Could not create {}: {error}", scaffold.display()));
    }
    CreateWorkspaceResult::created(root.to_string_lossy().into_owned())
}

/// `shell.showItemInFolder`: the file manager, with `target` selected where the platform can.
pub fn reveal_in_file_manager(target: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = std::process::Command::new("open");
        command.arg("-R").arg(target);
        command
    };
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = std::process::Command::new("explorer");
        command.arg(format!("/select,{}", target.display()));
        command
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut command = {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(target.parent().unwrap_or(target));
        command
    };
    command.spawn().map(drop)
}

/// `shell.openPath`: `target` in the app the platform opens its kind of file with, at its top: no
/// handler takes a line and column, so a place in the file goes to an editor (`editor.rs`).
pub fn open_in_default_app(target: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        // `open` fails at once when no app claims the extension, as nothing claims `.proto` on a
        // fresh Mac; the default text editor is the one app that always reads it. Waiting for
        // `open` costs nothing: it returns as soon as the app is asked, not when it closes.
        let claimed = std::process::Command::new("open").arg(target).status()?;
        if claimed.success() {
            return Ok(());
        }
        std::process::Command::new("open")
            .arg("-t")
            .arg(target)
            .spawn()
            .map(drop)
    }
    #[cfg(target_os = "windows")]
    {
        // `start` is a cmd builtin; its first quoted argument is a window title, hence the "".
        std::process::Command::new("cmd")
            .args(["/c", "start", ""])
            .arg(target)
            .spawn()
            .map(drop)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        std::process::Command::new("xdg-open").arg(target).spawn().map(drop)
    }
}

/// What a second launch hands the running app: its command line and where it ran.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Forwarded {
    token: String,
    pub argv: Vec<String>,
    pub cwd: PathBuf,
}

/// The one app per profile. Electron gets this from macOS, which hands a running app the folder
/// a second `open` names; a binary started directly, or on Windows and Linux, would otherwise be a
/// second app writing the same state file. Keyed on the profile, as Electron's own single-instance
/// lock is keyed on `userData`, so throwaway e2e profiles never meet.
pub enum Instance {
    /// This is the app: forwarded launches arrive on the listener, when a socket could be had.
    First(Option<Listener>),
    /// Another app has this profile and took this launch's folder.
    Forwarded,
}

pub struct Listener {
    listener: TcpListener,
    token: String,
}

impl Listener {
    /// Calls `on_launch` for each launch handed over, on its own thread.
    pub fn serve(self, on_launch: impl Fn(Forwarded) + Send + 'static) {
        std::thread::spawn(move || {
            for stream in self.listener.incoming().flatten() {
                let mut line = String::new();
                let mut reader = BufReader::new(&stream);
                if reader.read_line(&mut line).is_err() {
                    continue;
                }
                let Ok(forwarded) = serde_json::from_str::<Forwarded>(&line) else {
                    continue;
                };
                if forwarded.token != self.token {
                    continue;
                }
                let _ = (&stream).write_all(format!("{INSTANCE_OK}\n").as_bytes());
                on_launch(forwarded);
            }
        });
    }
}

fn token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u32(std::process::id());
    format!("{:016x}", hasher.finish())
}

fn hand_over(file: &Path, argv: &[String], cwd: &Path) -> Option<()> {
    let contents = std::fs::read_to_string(file).ok()?;
    let (port, token) = contents.trim().split_once(' ')?;
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port.parse::<u16>().ok()?));
    let mut stream = TcpStream::connect_timeout(&address, INSTANCE_CONNECT).ok()?;
    stream.set_read_timeout(Some(INSTANCE_ANSWER)).ok()?;
    let forwarded = Forwarded {
        token: token.to_owned(),
        argv: argv.to_vec(),
        cwd: cwd.to_path_buf(),
    };
    let mut line = serde_json::to_string(&forwarded).ok()?;
    line.push('\n');
    stream.write_all(line.as_bytes()).ok()?;
    let mut answer = String::new();
    BufReader::new(&stream).read_line(&mut answer).ok()?;
    (answer.trim() == INSTANCE_OK).then_some(())
}

/// Hands this launch to the app already running on `profile`, or becomes that app.
pub fn claim(profile: &Path, argv: &[String], cwd: &Path) -> Instance {
    let file = profile.join(INSTANCE_FILE);
    if hand_over(&file, argv, cwd).is_some() {
        return Instance::Forwarded;
    }
    let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, 0)) {
        Ok(listener) => listener,
        // No socket is no second-launch hand-over, not no app.
        Err(_) => return Instance::First(None),
    };
    let token = token();
    if let Ok(address) = listener.local_addr() {
        let _ = std::fs::create_dir_all(profile);
        let partial = file.with_extension("partial");
        if std::fs::write(&partial, format!("{} {token}", address.port())).is_ok() {
            let _ = std::fs::rename(partial, &file);
        }
    }
    Instance::First(Some(Listener { listener, token }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| (*arg).to_owned()).collect()
    }

    #[test]
    fn given_a_command_line_when_read_then_the_last_operand_resolved() {
        let cwd = Path::new("/home/me");
        assert_eq!(
            workspace_argument(&strings(&["preman", "--flag", "ws", "../other"]), cwd),
            Some(PathBuf::from("/home/other"))
        );
        assert_eq!(workspace_argument(&strings(&["preman", "-psn_0_1"]), cwd), None);
        assert_eq!(
            workspace_argument(&strings(&["preman", "/abs/ws"]), cwd),
            Some(PathBuf::from("/abs/ws"))
        );
    }

    #[test]
    fn given_names_when_created_then_refusals_are_electrons() -> std::io::Result<()> {
        let home = tempfile::tempdir()?;
        let refused = |name: &str| match create_workspace(home.path(), name) {
            CreateWorkspaceResult::Refused { message, .. } => message,
            CreateWorkspaceResult::Created { root, .. } => root,
        };
        assert_eq!(refused("  "), EMPTY_NAME_MESSAGE);
        assert_eq!(refused(".."), UNSAFE_NAME_MESSAGE);
        assert_eq!(refused("a/b"), UNSAFE_NAME_MESSAGE);
        assert_eq!(refused("a\u{7f}"), UNSAFE_NAME_MESSAGE);
        let root = refused(" payments ");
        assert!(root.ends_with(".local/share/preman/workspace/payments"), "{root}");
        assert!(looks_like_workspace(Path::new(&root)));
        assert_eq!(
            refused("payments"),
            format!("{root} already exists. Choose another name, or open it with Open workspace…")
        );
        Ok(())
    }

    #[test]
    fn given_a_running_app_when_launched_again_then_the_folder_is_handed_over() -> std::io::Result<()> {
        let profile = tempfile::tempdir()?;
        let Instance::First(Some(listener)) = claim(profile.path(), &strings(&["preman"]), Path::new("/")) else {
            panic!("the first launch must be the app");
        };
        let (sender, receiver) = std::sync::mpsc::channel();
        listener.serve(move |forwarded| drop(sender.send(forwarded)));
        let second = claim(profile.path(), &strings(&["preman", "ws"]), Path::new("/w"));
        assert!(matches!(second, Instance::Forwarded));
        let forwarded = receiver
            .recv_timeout(Duration::from_secs(5))
            .map_err(std::io::Error::other)?;
        assert_eq!(forwarded.argv, strings(&["preman", "ws"]));
        assert_eq!(forwarded.cwd, PathBuf::from("/w"));
        let other = tempfile::tempdir()?;
        assert!(matches!(
            claim(other.path(), &strings(&["preman"]), Path::new("/")),
            Instance::First(_)
        ));
        Ok(())
    }
}
