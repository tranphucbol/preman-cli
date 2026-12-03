//! The include dirs a workspace declares in `.postman/preman.yaml` (record 090): the import roots
//! no declared spec's own tree reaches, read back for the protos pane and written by it.
//!
//! They live in `preman.yaml`, not `resources.yaml`: that file is Postman's, and Postman rewrites
//! it. Like every path in `preman.yaml` they resolve against `.postman/`, and like a declared spec
//! they may be spelled through the shared root, so one declaration works on every machine that
//! has the link.

use std::path::{Path, PathBuf};

use preman_errors::PremanError;
use preman_workspace::atomic::write_file_atomic;
use preman_workspace::discover::{
    INCLUDE_DIRS_KEY, PROTOS_KEY, Workspace, load_preman_config, preman_config_path,
    require_workspace,
};
use preman_workspace::links::{
    canonical_shared_path, declared_shared_path, link_name_for, link_root_for, list_shared_links,
    resolve_shared_path, shared_proto_root,
};
use preman_workspace::path;
use preman_workspace::resources::declared_include_dirs;
use preman_workspace::text::read_utf8;
use preman_yaml::Value;
use preman_yaml::edit_in::{Step, delete_in, set_in};
use preman_yaml::parse::{Mode, parse};

use crate::specs::{
    IncludeDir, SpecsView, checkout_for, describe_specs_in, posix, relative_declaration,
};

/// Each declared include dir as the pane lists it: where it resolves, whether it is there, and
/// the link it goes through.
pub(crate) fn include_dir_views(
    ws: &Workspace,
    shared_root: &str,
) -> Result<Vec<IncludeDir>, PremanError> {
    let base = config_dir(ws);
    Ok(declared_include_dirs(ws, shared_root)?
        .into_iter()
        .map(|dir| {
            let declared_path = path::resolve(&[&base, &dir.declared]);
            IncludeDir {
                exists: is_dir(&dir.path),
                link: link_name_for(
                    &resolve_shared_path(&declared_path, shared_root),
                    shared_root,
                ),
                declared: dir.declared,
                path: dir.path,
            }
        })
        .collect())
}

/// Declares `include_dir`, after every dir already declared. Declaring one twice changes
/// nothing.
pub fn add_include_dir(dir: &str, include_dir: &str) -> Result<SpecsView, PremanError> {
    add_include_dir_in(dir, include_dir, &shared_proto_root())
}

pub fn add_include_dir_in(
    dir: &str,
    include_dir: &str,
    shared_root: &str,
) -> Result<SpecsView, PremanError> {
    let ws = require_workspace(dir)?;
    let target = path::resolve1(include_dir);
    if !is_dir(&target) {
        return Err(PremanError::new(format!("{target} is not a directory")));
    }
    let declared = declaration_for(&ws, &target, shared_root);
    let current = declared_list(&ws)?;
    if !current.contains(&declared) {
        let mut next = current;
        next.push(declared);
        write_include_dirs(&ws, &next)?;
    }
    describe_specs_in(&ws.root, shared_root)
}

/// Undeclares one include dir, named as it is written.
pub fn remove_include_dir(dir: &str, declared: &str) -> Result<SpecsView, PremanError> {
    remove_include_dir_in(dir, declared, &shared_proto_root())
}

pub fn remove_include_dir_in(
    dir: &str,
    declared: &str,
    shared_root: &str,
) -> Result<SpecsView, PremanError> {
    let ws = require_workspace(dir)?;
    let current = declared_list(&ws)?;
    if !current.iter().any(|d| d == declared) {
        return Err(PremanError::new(format!(
            "{declared} is not declared in {}",
            preman_config_path(&ws)
        )));
    }
    let next: Vec<String> = current.into_iter().filter(|d| d != declared).collect();
    write_include_dirs(&ws, &next)?;
    describe_specs_in(&ws.root, shared_root)
}

/// How `target` is written so a teammate's machine resolves it too: relative to `.postman/`
/// when it is in the workspace's own checkout (record 087), through the shared root when it is
/// reached through a link, else relative anyway, which holds for a teammate whose checkouts sit
/// side by side.
fn declaration_for(ws: &Workspace, target: &str, shared_root: &str) -> String {
    let base = config_dir(ws);
    if let Some(relative) = relative_declaration(&base, target, &checkout_for(ws)) {
        return relative;
    }
    if link_root_for(target, shared_root).is_some() {
        return canonical_shared_path(target, shared_root, None).unwrap_or_default();
    }
    if let Some(through_link) = through_a_link(target, shared_root) {
        return through_link;
    }
    posix(&path::relative(&base, target))
}

/// `target` spelled through the first link on this machine whose checkout holds it.
fn through_a_link(target: &str, shared_root: &str) -> Option<String> {
    let real = canonical(target)?;
    list_shared_links(shared_root)
        .into_iter()
        .filter(|link| link.resolves)
        .find_map(|link| {
            let checkout = canonical(&path::join(&[shared_root, &link.name]))?;
            let rest = real.strip_prefix(&checkout).ok()?;
            let rest = rest.to_string_lossy();
            Some(posix(&declared_shared_path(&link.name, &rest)))
        })
}

fn canonical(dir: &str) -> Option<PathBuf> {
    std::fs::canonicalize(dir).ok()
}

fn is_dir(dir: &str) -> bool {
    Path::new(dir).is_dir()
}

/// `.postman/`, which every path in `preman.yaml` resolves against.
fn config_dir(ws: &Workspace) -> String {
    path::dirname(&preman_config_path(ws))
}

/// The list as written; refuses a `preman.yaml` that does not parse or has the wrong shape, so
/// a write never replaces a file it could not read.
fn declared_list(ws: &Workspace) -> Result<Vec<String>, PremanError> {
    Ok(load_preman_config(ws)?
        .map(|config| config.include_dirs)
        .unwrap_or_default())
}

/// Writes the list in place, leaving the rest of `preman.yaml` byte for byte (record 069). An
/// empty list takes its key with it, and `protos:` too once nothing else is under it.
fn write_include_dirs(ws: &Workspace, dirs: &[String]) -> Result<(), PremanError> {
    let file = preman_config_path(ws);
    let text = if Path::new(&file).exists() {
        read_utf8(&file).map_err(|e| PremanError::new(format!("failed to read {file}: {e}")))?
    } else {
        String::new()
    };
    let key = |k: &str| Step::Key(k.to_string());
    let written = if dirs.is_empty() {
        // The splice cannot take a map's last key, so the emptiest thing that holds the list is
        // what goes: the list, `protos:` when nothing else is under it, the file's text when
        // nothing else is in it.
        let tree = parse(&text, Mode::Strict).map_err(PremanError::new)?;
        let only_key = |map: Option<&preman_yaml::Map>| map.is_some_and(|m| m.len() == 1);
        let protos_alone = only_key(tree.get(PROTOS_KEY).and_then(Value::as_map));
        if protos_alone && only_key(tree.as_map()) {
            String::new()
        } else if protos_alone {
            delete_in(&text, &[key(PROTOS_KEY)]).map_err(PremanError::new)?
        } else {
            delete_in(&text, &[key(PROTOS_KEY), key(INCLUDE_DIRS_KEY)]).map_err(PremanError::new)?
        }
    } else {
        let list = Value::Seq(dirs.iter().cloned().map(Value::Str).collect());
        set_in(&text, &[key(PROTOS_KEY), key(INCLUDE_DIRS_KEY)], &list).map_err(PremanError::new)?
    };
    write_file_atomic(&file, &written)
}
