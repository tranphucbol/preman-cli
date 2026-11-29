//! Port of `links.ts`: the shared proto root and its symlinks (ADR 038), and reading a link
//! that names the workspace's own checkout out of that checkout (ADR 042).

use preman_errors::{Exit, PremanError};

use super::path::{self, SEP, inside};
use super::text::{exists, io_message};

pub const DEFAULT_SHARED_PROTO_ROOT: &str = "/Users/Shared/postman-protos";
pub const SHARED_PROTO_ROOT_ENV: &str = "PREMAN_SHARED_PROTO_ROOT";
const REPO_MARKER: &str = ".git";

/// `sharedProtoRoot`, reading the override now as the TypeScript does.
pub fn shared_proto_root() -> String {
    shared_proto_root_from(std::env::var(SHARED_PROTO_ROOT_ENV).ok().as_deref())
}

/// `sharedProtoRoot` for a given value of the override.
pub fn shared_proto_root_from(configured: Option<&str>) -> String {
    match configured {
        None | Some("") => DEFAULT_SHARED_PROTO_ROOT.into(),
        Some(root) => path::resolve1(root),
    }
}

pub fn link_root_for(target: &str, shared_root: &str) -> Option<String> {
    let rel = path::relative(shared_root, &path::resolve1(target));
    if !inside(&rel) {
        return None;
    }
    match rel.split(SEP).next() {
        Some(name) if !name.is_empty() => Some(path::join(&[shared_root, name])),
        _ => None,
    }
}

/// `linkNameFor`: the link root, less the shared root and one separator, counted in UTF-16
/// units as `slice` counts them.
pub fn link_name_for(target: &str, shared_root: &str) -> Option<String> {
    let root = link_root_for(target, shared_root)?;
    let units: Vec<u16> = root.encode_utf16().collect();
    let skip = shared_root.encode_utf16().count() + SEP.len();
    Some(String::from_utf16_lossy(
        units.get(skip..).unwrap_or_default(),
    ))
}

pub fn resolve_shared_path(declared: &str, shared_root: &str) -> String {
    if shared_root == DEFAULT_SHARED_PROTO_ROOT {
        return declared.into();
    }
    let rel = path::relative(DEFAULT_SHARED_PROTO_ROOT, declared);
    if !inside(&rel) {
        return declared.into();
    }
    path::join(&[shared_root, &rel])
}

pub fn declared_shared_path(name: &str, rest: &str) -> String {
    path::join(&[DEFAULT_SHARED_PROTO_ROOT, name, rest])
}

pub fn own_checkout_path(declared: &str, shared_root: &str, repo_root: &str) -> Option<String> {
    let rel = path::relative(shared_root, &path::resolve1(declared));
    if !inside(&rel) {
        return None;
    }
    let mut segments = rel.split(SEP);
    if segments.next() != Some(link_name_for_repo(repo_root).as_str()) {
        return None;
    }
    let mut parts = vec![repo_root];
    parts.extend(segments);
    Some(path::join(&parts))
}

pub fn canonical_shared_path(
    target: &str,
    shared_root: &str,
    repo_root: Option<&str>,
) -> Option<String> {
    let resolved = path::resolve1(target);
    let rel = path::relative(shared_root, &resolved);
    if inside(&rel) {
        return Some(path::join(&[DEFAULT_SHARED_PROTO_ROOT, &rel]));
    }
    let repo_root = repo_root?;
    let from_repo = path::relative(repo_root, &resolved);
    if !inside(&from_repo) {
        return None;
    }
    Some(declared_shared_path(
        &link_name_for_repo(repo_root),
        &from_repo,
    ))
}

/// `repoRootFor`: the nearest ancestor holding a `.git`.
pub fn repo_root_for(target: &str) -> Option<String> {
    let mut dir = path::resolve1(target);
    let stop_at = path::root_of(&dir);
    loop {
        if exists(&path::join(&[&dir, REPO_MARKER])) {
            return Some(dir);
        }
        if dir == stop_at {
            return None;
        }
        let parent = path::dirname(&dir);
        if parent == dir {
            return None;
        }
        dir = parent;
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedLink {
    pub name: String,
    /// Where it points, or `None` when the entry is a real directory.
    pub target: Option<String>,
    pub resolves: bool,
}

pub fn read_shared_link(shared_root: &str, name: &str) -> Option<SharedLink> {
    let link = path::join(&[shared_root, name]);
    if link.contains('\0') {
        return None;
    }
    let stat = std::fs::symlink_metadata(&link).ok()?;
    let target = if stat.is_symlink() {
        let pointed = std::fs::read_link(&link).ok()?;
        Some(path::resolve(&[
            &path::dirname(&link),
            &pointed.to_string_lossy(),
        ]))
    } else {
        None
    };
    Some(SharedLink {
        name: name.into(),
        target,
        resolves: exists(&link),
    })
}

/// `listSharedLinks`, name-sorted by code unit as `Array#sort` sorts.
pub fn list_shared_links(shared_root: &str) -> Vec<SharedLink> {
    let Ok(entries) = std::fs::read_dir(shared_root) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort_by(|a, b| super::text::code_unit_compare(a, b));
    names
        .iter()
        .filter_map(|name| read_shared_link(shared_root, name))
        .collect()
}

/// `writeSharedLink`.
pub fn write_shared_link(
    shared_root: &str,
    name: &str,
    target: &str,
    repoint: bool,
) -> Result<SharedLink, PremanError> {
    if name.is_empty() || name.contains(SEP) || name == "." || name == ".." {
        return Err(
            PremanError::new(format!("\"{name}\" is not a usable link name")).with_details([
                "a link name is one path segment, normally the repository directory name",
            ]),
        );
    }
    let resolved_target = path::resolve1(target);
    if !exists(&resolved_target) {
        return Err(PremanError::new(format!(
            "cannot link {name}: {resolved_target} does not exist"
        )));
    }
    let link = path::join(&[shared_root, name]);
    if let Some(existing) = read_shared_link(shared_root, name) {
        match &existing.target {
            Some(current) if *current == resolved_target => return Ok(existing),
            None => {
                return Err(
                    PremanError::new(format!("{link} is a real directory, not a link"))
                        .with_details([
                            "move it aside, or link this checkout under a different name",
                        ]),
                );
            }
            Some(current) if !repoint => {
                return Err(
                    PremanError::new(format!("{name} already points at {current}")).with_details([
                        format!("wanted: {resolved_target}"),
                        "repoint it only if no other workspace depends on the current target,"
                            .into(),
                        "otherwise link this checkout under a different name".into(),
                    ]),
                );
            }
            Some(_) => std::fs::remove_file(&link)
                .map_err(|e| PremanError::new(io_message(&e, "unlink", &link)))?,
        }
    }
    let created = std::fs::create_dir_all(shared_root)
        .map_err(|e| io_message(&e, "mkdir", shared_root))
        .and_then(|()| {
            symlink(&resolved_target, &link)
                .map_err(|e| io_message(&e, "symlink", &format!("{resolved_target}' -> '{link}")))
        });
    created.map_err(|message| {
        PremanError::new(format!(
            "failed to link {link} -> {resolved_target}: {message}"
        ))
        .with_exit_code(Exit::Cli)
    })?;
    Ok(SharedLink {
        name: name.into(),
        target: Some(resolved_target),
        resolves: true,
    })
}

#[cfg(unix)]
fn symlink(target: &str, link: &str) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

// Node's symlinkSync picks a directory or a file link from what the target is when no type is
// given; Windows needs the kind up front.
#[cfg(windows)]
fn symlink(target: &str, link: &str) -> std::io::Result<()> {
    if std::path::Path::new(target).is_dir() {
        std::os::windows::fs::symlink_dir(target, link)
    } else {
        std::os::windows::fs::symlink_file(target, link)
    }
}

pub fn link_name_for_repo(repo_root: &str) -> String {
    path::basename(&path::resolve1(repo_root))
}
