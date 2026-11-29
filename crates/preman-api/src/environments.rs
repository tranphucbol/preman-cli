//! Port of `api/environments.ts`: what the CLI `env` command reads and writes.
//!
//! Its `selectEnvironment` is stricter than the run's (`selection::select_environment`): no
//! environment is an error, and a name falls back to the filename stem.

use core_errors_rs::PremanError;
use core_workspace_rs::port::discover::{Workspace, require_workspace};
use core_workspace_rs::port::environments::{
    EnvironmentEntry, find_environment, list_environments, save_environment_values,
};
use indexmap::IndexMap;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EnvironmentView {
    pub name: String,
    pub file: String,
    pub values: IndexMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EnvironmentWrite {
    pub name: String,
    pub file: String,
    pub key: String,
    pub value: String,
}

fn available(all: &[EnvironmentEntry]) -> Vec<String> {
    std::iter::once("available:".to_string())
        .chain(all.iter().map(|e| format!("  {}", e.name)))
        .collect()
}

/// `selectEnvironment`: the named one, or the only one that exists. Ambiguity is an error rather
/// than a guess, so a `--env` typo cannot silently send a request at the wrong host.
pub fn select_environment(
    ws: &Workspace,
    name: Option<&str>,
) -> Result<EnvironmentEntry, PremanError> {
    let mut all = list_environments(ws)?;
    if all.is_empty() {
        return Err(PremanError::new(
            "no environments found under postman/environments",
        ));
    }

    if let Some(name) = name {
        if let Some(found) = find_environment(ws, name)? {
            return Ok(found);
        }
        return Err(
            PremanError::new(format!("environment \"{name}\" not found"))
                .with_details(available(&all)),
        );
    }

    if all.len() == 1 {
        return Ok(all.remove(0));
    }
    Err(
        PremanError::new("multiple environments exist; pass -e <NAME>")
            .with_details(available(&all)),
    )
}

/// `readEnvironment`.
pub fn read_environment(dir: &str, name: Option<&str>) -> Result<EnvironmentView, PremanError> {
    let env = select_environment(&require_workspace(dir)?, name)?;
    Ok(EnvironmentView {
        name: env.name,
        file: env.file_path,
        values: env.values,
    })
}

/// `writeEnvironmentValue`: one value spliced into the file (ADR-013).
pub fn write_environment_value(
    dir: &str,
    name: Option<&str>,
    key: &str,
    value: &str,
) -> Result<EnvironmentWrite, PremanError> {
    let env = select_environment(&require_workspace(dir)?, name)?;
    save_environment_values(&env.file_path, &[(key.to_string(), value.to_string())])?;
    Ok(EnvironmentWrite {
        name: env.name,
        file: env.file_path,
        key: key.to_string(),
        value: value.to_string(),
    })
}
