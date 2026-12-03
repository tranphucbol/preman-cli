//! The user's editor, when one can be told a line and column (record 093). A default app cannot:
//! `open`, `start` and `xdg-open` take a path and nothing else, so a place in a file needs an
//! editor's own command line, and each family spells it differently.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The platform whose conventions a probe follows; a value, so a test can probe another one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Mac,
    Windows,
    Linux,
}

impl Os {
    pub const CURRENT: Self = if cfg!(target_os = "macos") {
        Self::Mac
    } else if cfg!(target_os = "windows") {
        Self::Windows
    } else {
        Self::Linux
    };

    fn path_separator(self) -> char {
        match self {
            Self::Windows => ';',
            Self::Mac | Self::Linux => ':',
        }
    }

    /// What a bare command name resolves to in a directory: Windows ships these CLIs as `.cmd`
    /// shims (VS Code and its forks) or `.exe` (Sublime, Zed).
    fn executable_names(self, command: &str) -> Vec<String> {
        match self {
            Self::Windows => WINDOWS_EXTENSIONS.iter().map(|ext| format!("{command}{ext}")).collect(),
            Self::Mac | Self::Linux => vec![command.to_owned()],
        }
    }
}

const WINDOWS_EXTENSIONS: [&str; 3] = [".exe", ".cmd", ".bat"];

/// How an editor's command line names a place in a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Goto {
    /// `code -g file:L:C`, and every fork of VS Code.
    Flag,
    /// `zed file:L:C`, `subl file:L:C`.
    Suffix,
    /// `idea --line L --column C file`, every JetBrains launcher.
    JetBrains,
    /// `gvim "+call cursor(L, C)" file`.
    Vim,
}

struct Known {
    command: &'static str,
    name: &'static str,
    goto: Goto,
    /// Looked for on its own when `$VISUAL` and `$EDITOR` name nothing that takes a line. A GUI
    /// Vim is only used when named: having one installed says little about what the user edits in.
    probed: bool,
}

const fn known(command: &'static str, name: &'static str, goto: Goto, probed: bool) -> Known {
    Known {
        command,
        name,
        goto,
        probed,
    }
}

/// In the order they are looked for when nothing names one.
const KNOWN: &[Known] = &[
    known("code", "VS Code", Goto::Flag, true),
    known("cursor", "Cursor", Goto::Flag, true),
    known("windsurf", "Windsurf", Goto::Flag, true),
    known("codium", "VSCodium", Goto::Flag, true),
    known("code-insiders", "VS Code Insiders", Goto::Flag, true),
    known("zed", "Zed", Goto::Suffix, true),
    // Arch and Fedora package Zed's CLI under this name.
    known("zeditor", "Zed", Goto::Suffix, true),
    known("subl", "Sublime Text", Goto::Suffix, true),
    known("idea", "IntelliJ IDEA", Goto::JetBrains, true),
    known("idea64", "IntelliJ IDEA", Goto::JetBrains, false),
    known("rustrover", "RustRover", Goto::JetBrains, true),
    known("goland", "GoLand", Goto::JetBrains, true),
    known("pycharm", "PyCharm", Goto::JetBrains, true),
    known("webstorm", "WebStorm", Goto::JetBrains, true),
    known("clion", "CLion", Goto::JetBrains, true),
    known("phpstorm", "PhpStorm", Goto::JetBrains, true),
    known("rider", "Rider", Goto::JetBrains, true),
    known("studio", "Android Studio", Goto::JetBrains, false),
    known("gvim", "gVim", Goto::Vim, false),
    known("mvim", "MacVim", Goto::Vim, false),
];

/// Where an installer leaves a CLI it does not put on `PATH`, under an applications folder. A
/// Finder-launched app has no login shell's `PATH`, so `code` is often found only here.
const MAC_BUNDLES: &[(&str, &str)] = &[
    ("code", "Visual Studio Code.app/Contents/Resources/app/bin/code"),
    ("cursor", "Cursor.app/Contents/Resources/app/bin/cursor"),
    ("windsurf", "Windsurf.app/Contents/Resources/app/bin/windsurf"),
    ("codium", "VSCodium.app/Contents/Resources/app/bin/codium"),
    ("zed", "Zed.app/Contents/MacOS/cli"),
    ("subl", "Sublime Text.app/Contents/SharedSupport/bin/subl"),
];

/// The same for Windows: (command, environment variable of the base folder, path under it).
const WINDOWS_INSTALLS: &[(&str, &str, &str)] = &[
    ("code", "LOCALAPPDATA", r"Programs\Microsoft VS Code\bin\code.cmd"),
    ("code", "ProgramFiles", r"Microsoft VS Code\bin\code.cmd"),
    (
        "cursor",
        "LOCALAPPDATA",
        r"Programs\cursor\resources\app\bin\cursor.cmd",
    ),
    ("windsurf", "LOCALAPPDATA", r"Programs\Windsurf\bin\windsurf.cmd"),
    ("codium", "LOCALAPPDATA", r"Programs\VSCodium\bin\codium.cmd"),
    ("subl", "ProgramFiles", r"Sublime Text\subl.exe"),
];

/// Folders a terminal's `PATH` has and a desktop launch's often lacks.
const MAC_EXTRA_DIRS: &[&str] = &["/usr/local/bin", "/opt/homebrew/bin"];
const LINUX_EXTRA_DIRS: &[&str] = &["/usr/local/bin", "/usr/bin", "/snap/bin"];
const HOME_EXTRA_DIRS: &[&str] = &[".local/bin", "bin"];
const MAC_APPLICATIONS: &str = "/Applications";
const USER_APPLICATIONS: &str = "Applications";

/// Flags that make the CLI wait for the tab to close: right for `git commit`, wrong here, where
/// nothing reads the editor's exit.
const WAIT_FLAGS: [&str; 3] = ["--wait", "-w", "-W"];
const EDITOR_VARIABLES: [&str; 2] = ["VISUAL", "EDITOR"];

/// An editor that opens a file at a line, and how to ask it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Editor {
    /// What the page names it by.
    pub name: &'static str,
    program: PathBuf,
    /// What `$VISUAL` gave beside the program, kept: `code -n` means a new window.
    args: Vec<String>,
    goto: Goto,
}

impl Editor {
    /// The arguments that open `target` at `line` and, when known, `column` (both 1-based).
    pub fn args_at(&self, target: &Path, line: u32, column: Option<u32>) -> Vec<OsString> {
        let place = match column {
            Some(column) => format!("{line}:{column}"),
            None => line.to_string(),
        };
        let suffixed = || {
            let mut at = target.as_os_str().to_owned();
            at.push(format!(":{place}"));
            at
        };
        let mut args: Vec<OsString> = self.args.iter().map(OsString::from).collect();
        match self.goto {
            Goto::Flag => {
                args.push("-g".into());
                args.push(suffixed());
            }
            Goto::Suffix => args.push(suffixed()),
            Goto::JetBrains => {
                args.extend(["--line".into(), line.to_string().into()]);
                if let Some(column) = column {
                    args.extend(["--column".into(), column.to_string().into()]);
                }
                args.push(target.into());
            }
            Goto::Vim => {
                args.push(format!("+call cursor({line}, {})", column.unwrap_or(1)).into());
                args.push(target.into());
            }
        }
        args
    }

    /// Starts the editor at the place without waiting for it, and says the command it started, for
    /// the log: when the editor lands somewhere else, that line is what tells why.
    pub fn open_at(&self, target: &Path, line: u32, column: Option<u32>) -> std::io::Result<String> {
        let mut command = std::process::Command::new(&self.program);
        command
            .args(self.args_at(target, line, column))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            // A `.cmd` shim would otherwise flash a console window.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        command.spawn().map(|_| format!("{command:?}"))
    }
}

/// What a probe may look at: the environment and the file system, both passed in so a test can
/// stand a machine up without touching this one.
pub struct Probe<'a> {
    pub os: Os,
    pub var: &'a dyn Fn(&str) -> Option<OsString>,
    pub is_file: &'a dyn Fn(&Path) -> bool,
}

/// The editor this machine would open a line in, if any. Probed on every ask: a few `stat`s, and
/// an editor installed while the app runs is found without a restart.
pub fn here() -> Option<Editor> {
    detect(&Probe {
        os: Os::CURRENT,
        var: &|name| std::env::var_os(name),
        is_file: &|path| path.is_file(),
    })
}

/// `$VISUAL`, then `$EDITOR`, when either names an editor that takes a line; then the first known
/// editor installed. A terminal editor there is passed over: the app has no terminal to give it.
pub fn detect(probe: &Probe) -> Option<Editor> {
    EDITOR_VARIABLES
        .iter()
        .filter_map(|name| (probe.var)(name))
        .find_map(|value| named(probe, &value.to_string_lossy()))
        .or_else(|| installed(probe))
}

fn named(probe: &Probe, value: &str) -> Option<Editor> {
    let mut words = split_command(value).into_iter();
    let program = words.next()?;
    let known = known_by_program(&program)?;
    let args = words.filter(|word| !WAIT_FLAGS.contains(&word.as_str())).collect();
    let program = if program.contains(['/', '\\']) {
        let path = PathBuf::from(&program);
        (probe.is_file)(&path).then_some(path)?
    } else {
        on_path(probe, known.command)?
    };
    Some(Editor {
        name: known.name,
        program,
        args,
        goto: known.goto,
    })
}

fn installed(probe: &Probe) -> Option<Editor> {
    let found = |known: &Known, program: PathBuf| Editor {
        name: known.name,
        program,
        args: Vec::new(),
        goto: known.goto,
    };
    KNOWN.iter().filter(|known| known.probed).find_map(|known| {
        on_path(probe, known.command)
            .or_else(|| install_location(probe, known.command))
            .map(|program| found(known, program))
    })
}

/// The editor a program names, by its file name without the extension Windows adds.
fn known_by_program(program: &str) -> Option<&'static Known> {
    let file = program
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(program)
        .to_ascii_lowercase();
    let stem = WINDOWS_EXTENSIONS
        .iter()
        .find_map(|ext| file.strip_suffix(ext))
        .unwrap_or(&file);
    KNOWN.iter().find(|known| known.command == stem)
}

fn on_path(probe: &Probe, command: &str) -> Option<PathBuf> {
    let home = (probe.var)("HOME").map(PathBuf::from);
    let path = (probe.var)("PATH").unwrap_or_default();
    let listed = path
        .to_string_lossy()
        .split(probe.os.path_separator())
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .collect::<Vec<_>>();
    let extra: &[&str] = match probe.os {
        Os::Mac => MAC_EXTRA_DIRS,
        Os::Linux => LINUX_EXTRA_DIRS,
        Os::Windows => &[],
    };
    let in_home = match probe.os {
        Os::Windows => Vec::new(),
        Os::Mac | Os::Linux => home
            .iter()
            .flat_map(|home| HOME_EXTRA_DIRS.iter().map(move |dir| home.join(dir)))
            .collect(),
    };
    let names = probe.os.executable_names(command);
    listed
        .into_iter()
        .chain(extra.iter().map(PathBuf::from))
        .chain(in_home)
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|candidate| (probe.is_file)(candidate))
}

fn install_location(probe: &Probe, command: &str) -> Option<PathBuf> {
    match probe.os {
        Os::Mac => {
            let user = (probe.var)("HOME").map(|home| PathBuf::from(home).join(USER_APPLICATIONS));
            let roots = [Some(PathBuf::from(MAC_APPLICATIONS)), user];
            MAC_BUNDLES
                .iter()
                .filter(|(name, _)| *name == command)
                .flat_map(|(_, bundle)| roots.iter().flatten().map(move |root| root.join(bundle)))
                .find(|candidate| (probe.is_file)(candidate))
        }
        Os::Windows => WINDOWS_INSTALLS
            .iter()
            .filter(|(name, _, _)| *name == command)
            .filter_map(|(_, base, under)| (probe.var)(base).map(|base| PathBuf::from(base).join(under)))
            .find(|candidate| (probe.is_file)(candidate)),
        Os::Linux => None,
    }
}

/// `$VISUAL` split as a shell would split a plain command: on blanks, with quotes grouping. A
/// backslash is kept as it is, since it separates folders on Windows.
fn split_command(value: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    let mut started = false;
    for character in value.chars() {
        match (quote, character) {
            (Some(open), _) if character == open => quote = None,
            (Some(_), _) => word.push(character),
            (None, '"' | '\'') => {
                quote = Some(character);
                started = true;
            }
            (None, _) if character.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            (None, _) => {
                word.push(character);
                started = true;
            }
        }
    }
    if started {
        words.push(word);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};

    struct Machine {
        os: Os,
        vars: HashMap<&'static str, String>,
        files: HashSet<PathBuf>,
    }

    impl Machine {
        fn new(os: Os) -> Self {
            Self {
                os,
                vars: HashMap::from([("PATH", "/usr/bin:/bin".to_owned()), ("HOME", "/Users/me".to_owned())]),
                files: HashSet::new(),
            }
        }

        fn var(mut self, name: &'static str, value: &str) -> Self {
            self.vars.insert(name, value.to_owned());
            self
        }

        fn file(mut self, path: impl Into<PathBuf>) -> Self {
            self.files.insert(path.into());
            self
        }

        fn detect(&self) -> Option<Editor> {
            detect(&Probe {
                os: self.os,
                var: &|name| self.vars.get(name).map(OsString::from),
                is_file: &|path| self.files.contains(path),
            })
        }
    }

    fn strings(args: Vec<OsString>) -> Vec<String> {
        args.into_iter().map(|arg| arg.to_string_lossy().into_owned()).collect()
    }

    fn editor(command: &str, args: &[&str]) -> Editor {
        let known = known_by_program(command).expect("a known editor");
        Editor {
            name: known.name,
            program: PathBuf::from(command),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            goto: known.goto,
        }
    }

    const TARGET: &str = "/ws/src/main/proto/echo/broken.proto";

    #[test]
    fn given_vs_code_when_args_at_then_goto_flag_and_place_suffix() {
        let args = editor("code", &[]).args_at(Path::new(TARGET), 4, Some(9));
        assert_eq!(strings(args), ["-g", "/ws/src/main/proto/echo/broken.proto:4:9"]);
    }

    #[test]
    fn given_no_column_when_args_at_then_line_only() {
        let args = editor("cursor", &[]).args_at(Path::new(TARGET), 4, None);
        assert_eq!(strings(args), ["-g", "/ws/src/main/proto/echo/broken.proto:4"]);
    }

    #[test]
    fn given_zed_or_sublime_when_args_at_then_place_suffix_alone() {
        for command in ["zed", "subl"] {
            let args = editor(command, &[]).args_at(Path::new(TARGET), 12, Some(3));
            assert_eq!(
                strings(args),
                ["/ws/src/main/proto/echo/broken.proto:12:3"],
                "{command}"
            );
        }
    }

    #[test]
    fn given_jetbrains_when_args_at_then_line_and_column_flags_before_file() {
        let args = editor("idea", &[]).args_at(Path::new(TARGET), 4, Some(9));
        assert_eq!(strings(args), ["--line", "4", "--column", "9", TARGET]);
        let args = editor("goland", &[]).args_at(Path::new(TARGET), 4, None);
        assert_eq!(strings(args), ["--line", "4", TARGET]);
    }

    #[test]
    fn given_gui_vim_when_args_at_then_cursor_call_before_file() {
        let args = editor("gvim", &[]).args_at(Path::new(TARGET), 4, Some(9));
        assert_eq!(strings(args), ["+call cursor(4, 9)", TARGET]);
        let args = editor("mvim", &[]).args_at(Path::new(TARGET), 4, None);
        assert_eq!(strings(args), ["+call cursor(4, 1)", TARGET]);
    }

    #[test]
    fn given_editor_arguments_when_args_at_then_they_come_first() {
        let args = editor("code", &["-n"]).args_at(Path::new(TARGET), 4, Some(9));
        assert_eq!(strings(args), ["-n", "-g", "/ws/src/main/proto/echo/broken.proto:4:9"]);
    }

    #[test]
    fn given_visual_names_code_with_wait_when_detect_then_code_on_path_without_wait() {
        let machine = Machine::new(Os::Mac)
            .var("PATH", "/usr/bin:/opt/tools")
            .var("VISUAL", "code --wait -n")
            .file("/opt/tools/code");
        let found = machine.detect().expect("an editor");
        assert_eq!(found.name, "VS Code");
        assert_eq!(found.program, PathBuf::from("/opt/tools/code"));
        assert_eq!(found.args, ["-n"]);
    }

    #[test]
    fn given_visual_is_an_absolute_quoted_path_when_detect_then_that_path() {
        let machine = Machine::new(Os::Mac)
            .var(
                "EDITOR",
                "'/Applications/Sublime Text.app/Contents/SharedSupport/bin/subl' -w",
            )
            .file("/Applications/Sublime Text.app/Contents/SharedSupport/bin/subl");
        let found = machine.detect().expect("an editor");
        assert_eq!(found.name, "Sublime Text");
        assert_eq!(
            found.program,
            PathBuf::from("/Applications/Sublime Text.app/Contents/SharedSupport/bin/subl")
        );
        assert!(found.args.is_empty());
    }

    #[test]
    fn given_visual_is_a_terminal_editor_when_detect_then_editor_named_by_editor_variable() {
        let machine = Machine::new(Os::Linux)
            .var("VISUAL", "nvim")
            .var("EDITOR", "zed --wait")
            .file("/usr/bin/nvim")
            .file("/usr/bin/zed");
        let found = machine.detect().expect("an editor");
        assert_eq!(found.name, "Zed");
        assert_eq!(found.program, PathBuf::from("/usr/bin/zed"));
    }

    #[test]
    fn given_only_terminal_editors_named_when_detect_then_installed_editor() {
        let machine = Machine::new(Os::Linux)
            .var("VISUAL", "vim")
            .var("EDITOR", "nano")
            .file("/snap/bin/code");
        let found = machine.detect().expect("an editor");
        assert_eq!(found.name, "VS Code");
        assert_eq!(found.program, PathBuf::from("/snap/bin/code"));
    }

    #[test]
    fn given_named_editor_is_missing_when_detect_then_installed_editor() {
        let machine = Machine::new(Os::Mac)
            .var("VISUAL", "cursor")
            .file("/usr/local/bin/subl");
        assert_eq!(machine.detect().map(|found| found.name), Some("Sublime Text"));
    }

    #[test]
    fn given_finder_path_when_detect_then_code_inside_app_bundle() {
        let machine =
            Machine::new(Os::Mac).file("/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code");
        let found = machine.detect().expect("an editor");
        assert_eq!(found.name, "VS Code");
        assert_eq!(
            found.program,
            PathBuf::from("/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code")
        );
    }

    #[test]
    fn given_zed_in_user_applications_when_detect_then_its_cli() {
        let machine = Machine::new(Os::Mac).file("/Users/me/Applications/Zed.app/Contents/MacOS/cli");
        let found = machine.detect().expect("an editor");
        assert_eq!(found.name, "Zed");
        assert_eq!(found.goto, Goto::Suffix);
    }

    #[test]
    fn given_cli_in_home_local_bin_when_detect_then_found() {
        let machine = Machine::new(Os::Linux)
            .var("HOME", "/home/me")
            .file("/home/me/.local/bin/rustrover");
        let found = machine.detect().expect("an editor");
        assert_eq!(found.name, "RustRover");
        assert_eq!(found.goto, Goto::JetBrains);
    }

    #[test]
    fn given_windows_cmd_shim_on_path_when_detect_then_found_by_extension() {
        let dir = r"C:\Users\me\AppData\Local\Programs\Microsoft VS Code\bin";
        let machine = Machine::new(Os::Windows)
            .var("PATH", &format!(r"C:\Windows;{dir}"))
            .file(PathBuf::from(dir).join("code.cmd"));
        let found = machine.detect().expect("an editor");
        assert_eq!(found.name, "VS Code");
        assert_eq!(found.program, PathBuf::from(dir).join("code.cmd"));
    }

    #[test]
    fn given_windows_visual_names_exe_path_when_detect_then_known_by_stem() {
        let program = r"C:\Program Files\Sublime Text\subl.exe";
        let machine = Machine::new(Os::Windows)
            .var("VISUAL", &format!("\"{program}\" -w"))
            .file(program);
        let found = machine.detect().expect("an editor");
        assert_eq!(found.name, "Sublime Text");
        assert_eq!(found.program, PathBuf::from(program));
    }

    #[test]
    fn given_windows_install_off_path_when_detect_then_found_under_local_app_data() {
        let local = r"C:\Users\me\AppData\Local";
        let machine = Machine::new(Os::Windows)
            .var("PATH", r"C:\Windows")
            .var("LOCALAPPDATA", local)
            .file(PathBuf::from(local).join(r"Programs\cursor\resources\app\bin\cursor.cmd"));
        assert_eq!(machine.detect().map(|found| found.name), Some("Cursor"));
    }

    #[test]
    fn given_gui_vim_installed_but_not_named_when_detect_then_none() {
        let machine = Machine::new(Os::Linux).file("/usr/bin/gvim");
        assert_eq!(machine.detect(), None);
    }

    #[test]
    fn given_gui_vim_named_when_detect_then_gvim() {
        let machine = Machine::new(Os::Linux).var("VISUAL", "gvim -f").file("/usr/bin/gvim");
        let found = machine.detect().expect("an editor");
        assert_eq!(found.name, "gVim");
        assert_eq!(found.args, ["-f"]);
    }

    #[test]
    fn given_nothing_installed_when_detect_then_none() {
        assert_eq!(Machine::new(Os::Mac).var("EDITOR", "vi").detect(), None);
    }

    #[test]
    fn given_two_editors_installed_when_detect_then_first_in_preference_order() {
        let machine = Machine::new(Os::Linux).file("/usr/bin/subl").file("/usr/bin/cursor");
        assert_eq!(machine.detect().map(|found| found.name), Some("Cursor"));
    }

    #[test]
    fn given_quoted_words_when_split_command_then_quotes_group_and_backslashes_stay() {
        assert_eq!(
            split_command(r#""C:\Program Files\x\code.cmd"  --wait 'a b'"#),
            [r"C:\Program Files\x\code.cmd", "--wait", "a b"]
        );
        assert_eq!(split_command("  "), Vec::<String>::new());
        assert_eq!(split_command("code ''"), ["code", ""]);
    }
}
