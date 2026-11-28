//! `api/git.ts`: what git says about the workspace's files, for the sidebar's status marks.

use std::collections::BTreeMap;
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

const NOT_A_REPOSITORY: &str = "not a git repository";
const STATUS_FAILED: &str = "git status failed";
const GIT_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_OUTPUT: usize = 4 * 1024 * 1024;
const POLL: Duration = Duration::from_millis(5);
const DETACHED: &str = "HEAD (no branch)";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GitFileStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
    Conflicted,
}

/// `GitStatus`: paths are relative to the workspace root, with `/` separators.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitStatus {
    pub repository: bool,
    pub branch: Option<String>,
    pub files: BTreeMap<String, GitFileStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

impl GitStatus {
    fn failed(repository: bool, warning: &str) -> GitStatus {
        GitStatus {
            repository,
            branch: None,
            files: BTreeMap::new(),
            warning: Some(warning.into()),
        }
    }
}

/// `execFileSync("git", args, { timeout, maxBuffer })`: stdout, or `None` on any failure.
fn git(root: &str, args: &[&str]) -> Option<Vec<u8>> {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        stdout
            .by_ref()
            .take(MAX_OUTPUT as u64 + 1)
            .read_to_end(&mut out)
            .map(|_| out)
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < GIT_TIMEOUT => std::thread::sleep(POLL),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let out = reader.join().ok()?.ok()?;
    (status.success() && out.len() <= MAX_OUTPUT).then_some(out)
}

fn status_of(index: char, worktree: char) -> GitFileStatus {
    if index == 'U' || worktree == 'U' || (index == 'A' && worktree == 'A') {
        GitFileStatus::Conflicted
    } else if index == '?' {
        GitFileStatus::Untracked
    } else if index == 'D' || worktree == 'D' {
        GitFileStatus::Deleted
    } else if index == 'R' || index == 'C' {
        GitFileStatus::Renamed
    } else if index == 'A' {
        GitFileStatus::Added
    } else {
        GitFileStatus::Modified
    }
}

fn branch_of(line: &str) -> String {
    if line.starts_with(DETACHED) {
        return DETACHED.into();
    }
    let cut = [line.find("..."), line.find(" [")]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(line.len());
    line[..cut].to_string()
}

/// `parseStatus`: `git status --porcelain=v1 -z -b` output, keeping the paths under `prefix`.
fn parse_status(out: &str, prefix: &str) -> (Option<String>, BTreeMap<String, GitFileStatus>) {
    let mut branch = None;
    let mut files = BTreeMap::new();
    let mut records = out.split('\0');
    while let Some(record) = records.next() {
        if let Some(rest) = record.strip_prefix("## ") {
            branch = Some(branch_of(rest));
            continue;
        }
        let mut chars = record.chars();
        let (Some(index), Some(worktree)) = (chars.next(), chars.next()) else {
            continue;
        };
        if record.chars().count() < 3 || index == '!' {
            continue;
        }
        let path: String = record.chars().skip(3).collect();
        if matches!(index, 'R' | 'C') || matches!(worktree, 'R' | 'C') {
            records.next();
        }
        if let Some(own) = path.strip_prefix(prefix) {
            files.insert(own.to_string(), status_of(index, worktree));
        }
    }
    (branch, files)
}

/// `readGitStatus`: never throws; a missing git or a non-repository is a warning.
pub fn read_git_status(root: &str) -> GitStatus {
    let Some(prefix) = git(root, &["rev-parse", "--show-prefix"]) else {
        return GitStatus::failed(false, NOT_A_REPOSITORY);
    };
    let prefix = String::from_utf8_lossy(&prefix).trim().to_string();
    let Some(out) = git(root, &["status", "--porcelain=v1", "-z", "-b", "-uall"]) else {
        return GitStatus::failed(true, STATUS_FAILED);
    };
    let (branch, files) = parse_status(&String::from_utf8_lossy(&out), &prefix);
    GitStatus {
        repository: true,
        branch,
        files,
        warning: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_porcelain_output_when_parsed_then_each_file_gets_its_mark() {
        let out = "## main...origin/main [ahead 1]\0 M ws/a.yaml\0A  ws/b.yaml\0R  ws/new.yaml\0ws/old.yaml\0?? ws/c.yaml\0UU ws/d.yaml\0 D ws/e.yaml\0?? other/x\0";
        let (branch, files) = parse_status(out, "ws/");
        assert_eq!(branch.as_deref(), Some("main"));
        let marks: Vec<(&str, GitFileStatus)> =
            files.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        assert_eq!(
            marks,
            [
                ("a.yaml", GitFileStatus::Modified),
                ("b.yaml", GitFileStatus::Added),
                ("c.yaml", GitFileStatus::Untracked),
                ("d.yaml", GitFileStatus::Conflicted),
                ("e.yaml", GitFileStatus::Deleted),
                ("new.yaml", GitFileStatus::Renamed),
            ]
        );
        assert_eq!(
            parse_status("## HEAD (no branch)\0", "").0.as_deref(),
            Some(DETACHED)
        );
    }

    #[test]
    fn given_a_directory_outside_git_when_read_then_it_is_a_warning() {
        let dir = tempfile::tempdir().unwrap();
        let status = read_git_status(&dir.path().to_string_lossy());
        assert_eq!(status, GitStatus::failed(false, NOT_A_REPOSITORY));
    }
}
