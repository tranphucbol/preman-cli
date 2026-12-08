//! The flow settings a workspace keeps in `.postman/preman.yaml` (record 115): whether request
//! blocks' scripts may update the environment, for one flow or for every flow.
//!
//! They live in `preman.yaml`, not in the flow file: Postman writes a flow file from its own
//! model, so a key it does not know would not outlive Postman saving the flow.

use std::path::Path;

use preman_errors::PremanError;
use preman_workspace::atomic::write_file_atomic;
use preman_workspace::discover::{
    FLOW_FILES_KEY, FLOWS_KEY, SCRIPTS_WRITE_KEY, load_preman_config, preman_config_path,
    require_workspace,
};
use preman_workspace::text::read_utf8;
use preman_yaml::Value;
use preman_yaml::edit_in::{Step, delete_in, rename_key_in, set_in};
use preman_yaml::parse::{Mode, parse};

/// Whose setting a write changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingScope<'a> {
    /// One flow's, by its file's path from the workspace root (`postman/flows/<name>.flow`).
    Flow(&'a str),
    /// Every flow's in the workspace.
    Workspace,
}

/// Sets whether request blocks' scripts may update the environment, for `scope`; `None` takes
/// the setting away, so the next layer answers. The rest of `preman.yaml` stays byte for byte
/// (record 069).
pub fn set_scripts_write(
    dir: &str,
    scope: SettingScope<'_>,
    value: Option<bool>,
) -> Result<(), PremanError> {
    let ws = require_workspace(dir)?;
    // A `preman.yaml` that does not read is refused before it is written over.
    load_preman_config(&ws)?;
    let path = setting_path(scope);
    let file = preman_config_path(&ws);
    let text = read(&file)?;
    let written = match value {
        Some(on) => set_in(&text, &path, &Value::Bool(on)).map_err(PremanError::new)?,
        None => match without(&text, &path)? {
            Some(written) => written,
            None => return Ok(()),
        },
    };
    write_file_atomic(&file, &written)
}

/// Moves each flow's setting from its old path to its new one, `(from, to)` from the workspace
/// root, when it has one: a renamed or moved flow keeps what it said (decision 116). Only the
/// keys change.
pub fn move_flow_settings(dir: &str, moves: &[(String, String)]) -> Result<(), PremanError> {
    let ws = require_workspace(dir)?;
    let file = preman_config_path(&ws);
    if !Path::new(&file).exists() {
        return Ok(());
    }
    let original = read(&file)?;
    let mut text = original.clone();
    for (from, to) in moves {
        let key = |k: &str| Step::Key(k.to_string());
        let path = [key(FLOWS_KEY), key(FLOW_FILES_KEY), key(from)];
        text = rename_key_in(&text, &path, to).map_err(PremanError::new)?;
    }
    if text == original {
        return Ok(());
    }
    write_file_atomic(&file, &text)
}

fn setting_path(scope: SettingScope<'_>) -> Vec<Step> {
    let key = |k: &str| Step::Key(k.to_string());
    match scope {
        SettingScope::Flow(flow) => vec![
            key(FLOWS_KEY),
            key(FLOW_FILES_KEY),
            key(flow),
            key(SCRIPTS_WRITE_KEY),
        ],
        SettingScope::Workspace => vec![key(FLOWS_KEY), key(SCRIPTS_WRITE_KEY)],
    }
}

fn read(file: &str) -> Result<String, PremanError> {
    if Path::new(file).exists() {
        read_utf8(file).map_err(|e| PremanError::new(format!("failed to read {file}: {e}")))
    } else {
        Ok(String::new())
    }
}

/// `text` without the value at `path`, or `None` when it has none. The splice cannot take a
/// map's last key, so what goes is the emptiest thing that holds the value: the key, then each
/// map it leaves empty, then the file's text when nothing else is in it.
fn without(text: &str, path: &[Step]) -> Result<Option<String>, PremanError> {
    let tree = parse(text, Mode::Strict).map_err(PremanError::new)?;
    let mut maps = Vec::with_capacity(path.len());
    let mut at = Some(&tree);
    for step in path {
        let map = at.and_then(Value::as_map);
        maps.push(map);
        let Step::Key(key) = step else {
            return Ok(None);
        };
        at = map.and_then(|map| map.get(key));
    }
    if at.is_none() {
        return Ok(None);
    }
    let alone = |depth: usize| maps[depth].is_some_and(|map| map.len() == 1);
    let mut cut = path.len();
    while cut > 1 && alone(cut - 1) {
        cut -= 1;
    }
    if cut == 1 && alone(0) {
        return Ok(Some(String::new()));
    }
    delete_in(text, &path[..cut])
        .map(Some)
        .map_err(PremanError::new)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace(preman: Option<&str>) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let postman = dir.path().join(".postman");
        std::fs::create_dir_all(&postman).unwrap();
        std::fs::write(postman.join("resources.yaml"), "").unwrap();
        if let Some(text) = preman {
            std::fs::write(postman.join("preman.yaml"), text).unwrap();
        }
        dir
    }

    fn written(dir: &tempfile::TempDir) -> String {
        std::fs::read_to_string(dir.path().join(".postman/preman.yaml")).unwrap_or_default()
    }

    const FLOW: &str = "postman/flows/Normal Refund.flow";

    #[test]
    fn given_no_preman_yaml_when_a_flow_is_set_then_the_file_holds_only_that() {
        let dir = workspace(None);
        let root = dir.path().to_str().unwrap();
        set_scripts_write(root, SettingScope::Flow(FLOW), Some(false)).unwrap();
        let text = written(&dir);
        let ws = require_workspace(root).unwrap();
        let config = load_preman_config(&ws).unwrap().unwrap();
        assert_eq!(config.flows.scripts_write_of(FLOW), Some(false), "{text}");
        assert_eq!(config.flows.scripts_write, None);
    }

    #[test]
    fn given_other_settings_when_the_workspace_is_set_and_cleared_then_they_stay_byte_for_byte() {
        let original = "# kept\nsafeEval: true\nprotos:\n  includeDirs:\n    - ../protos\n";
        let dir = workspace(Some(original));
        let root = dir.path().to_str().unwrap();
        set_scripts_write(root, SettingScope::Workspace, Some(true)).unwrap();
        let set = written(&dir);
        assert!(set.starts_with(original), "{set}");
        assert!(set.contains("scriptsModifyEnvVars: true"), "{set}");
        set_scripts_write(root, SettingScope::Workspace, None).unwrap();
        assert_eq!(written(&dir), original);
    }

    #[test]
    fn given_a_flow_and_the_workspace_set_when_the_flow_is_cleared_then_the_workspace_stays() {
        let dir = workspace(None);
        let root = dir.path().to_str().unwrap();
        set_scripts_write(root, SettingScope::Workspace, Some(false)).unwrap();
        let before = written(&dir);
        set_scripts_write(root, SettingScope::Flow(FLOW), Some(true)).unwrap();
        set_scripts_write(root, SettingScope::Flow(FLOW), None).unwrap();
        assert_eq!(written(&dir), before);
        set_scripts_write(root, SettingScope::Workspace, None).unwrap();
        assert_eq!(written(&dir), "");
    }

    #[test]
    fn given_nothing_set_when_cleared_then_no_file_is_written() {
        let dir = workspace(None);
        let root = dir.path().to_str().unwrap();
        set_scripts_write(root, SettingScope::Flow(FLOW), None).unwrap();
        assert!(!dir.path().join(".postman/preman.yaml").exists());
    }
}
