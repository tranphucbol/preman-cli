//! Port of `paths.ts`: where things live in a workspace, node ids, and turning display names
//! into file names.

use preman_errors::{Exit, PremanError};
use sha2::{Digest, Sha256};

use super::atomic::TEMP_SUFFIX;
use super::path::{self, SEP};
use super::text::{exists, is_js_space};

pub const REQUEST_SUFFIX: &str = ".request.yaml";
pub const ENVIRONMENT_SUFFIX: &str = ".environment.yaml";
pub const RESOURCES_DIR: &str = ".resources";
pub const DEFINITION_FILE: &str = "definition.yaml";
pub const COLLECTIONS_DIR: &str = "collections";
pub const ENVIRONMENTS_DIR: &str = "environments";
/// Postman's flows live in `postman/flows`, one `<name>.flow` each (decision 104), and in its
/// plain subdirectories, which are the flows' folders (decision 116).
pub const FLOWS_DIR: &str = "flows";
pub const FLOW_SUFFIX: &str = ".flow";
pub const POSTMAN_DIR: &str = "postman";
pub const DOT_POSTMAN_DIR: &str = ".postman";
pub const RESOURCES_FILE: &str = "resources.yaml";
pub const ORDER_STEP: f64 = 1000.0;
pub const PERSONAL_ID_PREFIX: &str = "~personal/";

const COLLISION_LIMIT: u32 = 100;
const FIRST_COLLISION_SUFFIX: u32 = 2;
const MAX_SEGMENT_BYTES: usize = 255;
/// ` (100)`, the longest collision marker.
const COLLISION_MARKER_LEN: usize = 6;
const MAX_NAME_BYTES: usize =
    MAX_SEGMENT_BYTES - ENVIRONMENT_SUFFIX.len() - COLLISION_MARKER_LEN - TEMP_SUFFIX.len();

const CONFIG_HOME_VARIABLE: &str = "XDG_CONFIG_HOME";
const DEFAULT_CONFIG_DIR: &str = ".config";
const APP_CONFIG_DIR: &str = "preman";
const WORKSPACES_CONFIG_DIR: &str = "workspaces";
const WORKSPACE_HASH_LENGTH: usize = 8;
const PARENT_SEGMENT: &str = "..";

fn is_unsafe(c: char) -> bool {
    matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c <= '\u{1f}'
}

/// `text.replace(/\s+/g, " ").trim().replace(/\.+$/, "").trim()`.
fn tidy(text: &str) -> String {
    let mut collapsed = String::with_capacity(text.len());
    let mut in_space = false;
    for c in text.chars() {
        if is_js_space(c) {
            if !in_space {
                collapsed.push(' ');
            }
            in_space = true;
        } else {
            collapsed.push(c);
            in_space = false;
        }
    }
    let trimmed = collapsed.trim_matches(' ');
    trimmed.trim_end_matches('.').trim_matches(' ').to_string()
}

fn truncate_bytes(text: &str, limit: usize) -> &str {
    if text.len() <= limit {
        return text;
    }
    let mut end = 0;
    for (i, c) in text.char_indices() {
        if i + c.len_utf8() > limit {
            break;
        }
        end = i + c.len_utf8();
    }
    &text[..end]
}

/// Node ids are posix whatever the host; the port is built for posix hosts only.
fn to_posix(path: &str) -> String {
    path.to_string()
}

/// `nodeIdFor`: the workspace-relative posix path, or `~personal/...` for a personal file.
pub fn node_id_for(root: &str, absolute: &str) -> String {
    let personal = format!("{}{SEP}", personal_environments_dir_for(root));
    match absolute.strip_prefix(&personal) {
        Some(rest) => format!("{PERSONAL_ID_PREFIX}{}", to_posix(rest)),
        None => to_posix(&path::relative(root, absolute)),
    }
}

fn within_dir(dir: &str, absolute: &str) -> Option<String> {
    let step = path::relative(dir, absolute);
    if step.is_empty()
        || path::is_absolute(&step)
        || step == PARENT_SEGMENT
        || step.starts_with(&format!("{PARENT_SEGMENT}{SEP}"))
    {
        return None;
    }
    Some(step)
}

/// `pathForPersonalId`.
pub fn path_for_personal_id(root: &str, id: &str) -> Result<Option<String>, PremanError> {
    let Some(rest) = id.strip_prefix(PERSONAL_ID_PREFIX) else {
        return Ok(None);
    };
    let dir = personal_environments_dir_for(root);
    let absolute = path::resolve(&[&dir, rest]);
    if within_dir(&dir, &absolute).is_none() {
        return Err(PremanError::new(format!(
            "\"{id}\" is outside the personal environments directory"
        ))
        .with_exit_code(Exit::Cli)
        .with_details([format!("personal environments: {dir}")]));
    }
    Ok(Some(absolute))
}

/// `$XDG_CONFIG_HOME`, else `~/.config`, read now: the TypeScript reads it on every call too.
pub fn config_home() -> String {
    match std::env::var(CONFIG_HOME_VARIABLE) {
        Ok(configured) if !configured.is_empty() => configured,
        _ => path::join(&[&home_dir(), DEFAULT_CONFIG_DIR]),
    }
}

/// `os.homedir()`: `$HOME`, else the account's directory.
fn home_dir() -> String {
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() => home,
        _ => std::env::home_dir()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
    }
}

/// `personalDirFor` under an explicit config home.
pub fn personal_dir_in(config_home: &str, root: &str) -> String {
    let absolute = path::resolve1(root);
    let digest = Sha256::digest(absolute.as_bytes());
    let hash: String = digest
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
        .chars()
        .take(WORKSPACE_HASH_LENGTH)
        .collect();
    let leaf = format!("{}-{hash}", path::basename(&absolute));
    path::join(&[config_home, APP_CONFIG_DIR, WORKSPACES_CONFIG_DIR, &leaf])
}

pub fn personal_dir_for(root: &str) -> String {
    personal_dir_in(&config_home(), root)
}

pub fn personal_environments_dir_for(root: &str) -> String {
    path::join(&[&personal_dir_for(root), ENVIRONMENTS_DIR])
}

/// `sanitiseSegment`.
pub fn sanitise_segment(name: &str) -> Result<String, PremanError> {
    let safe: String = name
        .chars()
        .map(|c| if is_unsafe(c) { ' ' } else { c })
        .collect();
    let cleaned = tidy(truncate_bytes(&tidy(&safe), MAX_NAME_BYTES));
    if cleaned.is_empty() || cleaned.chars().all(|c| c == '.') {
        return Err(
            PremanError::new(format!("\"{name}\" cannot be used as a file name"))
                .with_exit_code(Exit::Cli)
                .with_details([
                    "names must contain at least one character that is not a separator, a dot or a control code",
                ]),
        );
    }
    Ok(cleaned)
}

/// `resolveCollisionWith`.
pub fn resolve_collision_with(
    mut is_taken: impl FnMut(&str) -> bool,
    base: &str,
    suffix: &str,
) -> Result<String, PremanError> {
    let mut candidate = format!("{base}{suffix}");
    let mut n = FIRST_COLLISION_SUFFIX;
    while is_taken(&candidate) {
        if n > COLLISION_LIMIT {
            return Err(
                PremanError::new(format!("cannot find a free name for \"{base}\""))
                    .with_exit_code(Exit::Cli)
                    .with_details([format!(
                        "tried up to \"{base} ({COLLISION_LIMIT}){suffix}\""
                    )]),
            );
        }
        candidate = format!("{base} ({n}){suffix}");
        n += 1;
    }
    Ok(candidate)
}

pub fn resolve_collision(dir: &str, base: &str, suffix: &str) -> Result<String, PremanError> {
    let name = resolve_collision_with(|c| exists(&path::join(&[dir, c])), base, suffix)?;
    Ok(path::join(&[dir, &name]))
}

pub fn request_path_for(dir: &str, name: &str) -> Result<String, PremanError> {
    resolve_collision(dir, &sanitise_segment(name)?, REQUEST_SUFFIX)
}

pub fn group_path_for(dir: &str, name: &str) -> Result<String, PremanError> {
    resolve_collision(dir, &sanitise_segment(name)?, "")
}

pub fn environment_path_for(dir: &str, name: &str) -> Result<String, PremanError> {
    resolve_collision(dir, &sanitise_segment(name)?, ENVIRONMENT_SUFFIX)
}

pub fn definition_path_for(dir: &str) -> String {
    path::join(&[dir, RESOURCES_DIR, DEFINITION_FILE])
}

pub fn collections_dir_for(root: &str) -> String {
    path::join(&[root, POSTMAN_DIR, COLLECTIONS_DIR])
}

pub fn flows_dir_for(root: &str) -> String {
    path::join(&[root, POSTMAN_DIR, FLOWS_DIR])
}

/// A flow is a `.flow` file in `postman/flows/` or a folder of it, where preman lists them: a
/// `.flow` anywhere else under the root is not one of the workspace's flows (decisions 104 and
/// 116). A hidden directory is no folder.
pub fn is_flow_file(root: &str, target: &str) -> bool {
    target.ends_with(FLOW_SUFFIX) && flow_steps(root, target).is_some()
}

/// A folder of flows: a directory inside `postman/flows/`, at any depth, none of it hidden
/// (decision 116). `postman/flows/` itself is not one.
pub fn is_flow_folder(root: &str, target: &str) -> bool {
    !target.ends_with(FLOW_SUFFIX) && flow_steps(root, target).is_some()
}

/// The steps from `postman/flows/` down to `target`, when it lies inside it and no step is hidden.
fn flow_steps(root: &str, target: &str) -> Option<String> {
    within_dir(&flows_dir_for(root), target)
        .filter(|step| step.split(SEP).all(|segment| !segment.starts_with('.')))
}

pub fn flow_path_for(dir: &str, name: &str) -> Result<String, PremanError> {
    resolve_collision(dir, &sanitise_segment(name)?, FLOW_SUFFIX)
}

/// `collectionDirOf`.
pub fn collection_dir_of(root: &str, target: &str) -> Option<String> {
    let collections = collections_dir_for(root);
    let step = within_dir(&collections, &path::resolve(&[root, target]))?;
    let first = step.split(SEP).next().unwrap_or_default();
    Some(path::join(&[&collections, first]))
}

pub fn environments_dir_for(root: &str) -> String {
    path::join(&[root, POSTMAN_DIR, ENVIRONMENTS_DIR])
}

/// `nextOrder`: `Math.max` of the declared orders plus a step, so NaN stays NaN.
pub fn next_order(existing: &[Option<f64>]) -> f64 {
    let declared: Vec<f64> = existing.iter().flatten().copied().collect();
    if declared.is_empty() {
        return ORDER_STEP;
    }
    let max = declared.iter().fold(f64::NEG_INFINITY, |m, &x| {
        if m.is_nan() || x.is_nan() {
            f64::NAN
        } else {
            m.max(x)
        }
    });
    max + ORDER_STEP
}

#[cfg(test)]
mod flow_file_tests {
    use super::*;

    #[test]
    fn given_flow_files_in_and_out_of_the_flows_folder_when_asked_then_only_those_in_it_are_flows()
    {
        let root = "/ws";
        assert!(is_flow_file(root, "/ws/postman/flows/login.flow"));
        assert!(!is_flow_file(
            root,
            "/ws/postman/collections/admin/login.flow"
        ));
        assert!(is_flow_file(root, "/ws/postman/flows/nested/login.flow"));
        assert!(!is_flow_file(root, "/ws/postman/flows/.trash/login.flow"));
        assert!(!is_flow_file(root, "/ws/postman/flows/login.request.yaml"));
    }

    #[test]
    fn given_directories_in_and_out_of_the_flows_folder_when_asked_then_only_those_in_it_are_folders()
     {
        let root = "/ws";
        assert!(is_flow_folder(root, "/ws/postman/flows/refunds"));
        assert!(is_flow_folder(root, "/ws/postman/flows/refunds/fx"));
        assert!(!is_flow_folder(root, "/ws/postman/flows"));
        assert!(!is_flow_folder(root, "/ws/postman/flows/.git"));
        assert!(!is_flow_folder(root, "/ws/postman/collections/admin"));
    }
}
