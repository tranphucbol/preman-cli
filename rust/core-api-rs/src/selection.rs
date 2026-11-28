//! Port of `api/selection.ts`: turning a selector and an `--env` into the one request and one
//! environment a call needs.
//!
//! Shared by the run (`core-runner-rs`) and the command copy path so the two cannot disagree
//! about which environment is in play. It lives apart from the runner because the copy path must
//! reach it without the transports (repo ADR 029).

use core_errors_rs::PremanError;
use core_workspace_rs::port::collections::{RequestEntry, RunTarget, resolve_selector};
use core_workspace_rs::port::discover::Workspace;
use core_workspace_rs::port::environments::{EnvironmentEntry, list_environments};
use core_workspace_rs::port::text::trim;

use crate::select::SelectionPort;

/// Layer labels, echoed back to the user when a certificate cannot be read.
pub const CLI_CERT_LABEL: &str = "--ssl-*";
pub const CONFIG_CERT_LABEL: &str = ".postman/preman.yaml";
pub const NO_ENVIRONMENT_WARNING: &str = "no environment selected; only --var values are available";

/// `env: string | null | undefined`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum EnvironmentChoice {
    /// `undefined`: nobody has chosen yet, so a sole environment is adopted or the port asks.
    #[default]
    Unchosen,
    /// `null`: "none" said out loud; no environment is resolved and no ambiguity raised.
    NoEnvironment,
    /// A name picks that environment, case-insensitively.
    Named(String),
}

fn choose_target(
    mut choices: Vec<RunTarget>,
    selector: Option<&str>,
    port: &dyn SelectionPort,
) -> Result<RunTarget, PremanError> {
    match choices.len() {
        0 => Err(PremanError::new(
            "no requests found under postman/collections",
        )),
        1 => Ok(choices.remove(0)),
        _ => port.pick_request(&choices, selector),
    }
}

/// `selectTarget`.
pub fn select_target(
    requests: &[RequestEntry],
    selector: Option<&str>,
    port: &dyn SelectionPort,
) -> Result<RunTarget, PremanError> {
    let Some(selector) = selector else {
        let all = requests.iter().cloned().map(RunTarget::Request).collect();
        return choose_target(all, None, port);
    };

    let resolved = resolve_selector(requests, selector);
    if let Some(target) = resolved.target {
        return Ok(target);
    }
    if !resolved.candidates.is_empty() {
        return choose_target(resolved.candidates, Some(selector), port);
    }

    let details: Vec<String> = if requests.is_empty() {
        vec!["no requests found".into()]
    } else {
        std::iter::once("available:".to_string())
            .chain(requests.iter().map(|r| format!("  {}", r.path)))
            .collect()
    };
    Err(
        PremanError::new(format!("no request or collection matches \"{selector}\""))
            .with_details(details),
    )
}

/// `selectEnvironment`.
pub fn select_environment(
    ws: &Workspace,
    choice: &EnvironmentChoice,
    port: &dyn SelectionPort,
) -> Result<Option<EnvironmentEntry>, PremanError> {
    // "None" is an answer, not a missing one: never adopt a sole environment, never ask.
    if *choice == EnvironmentChoice::NoEnvironment {
        return Ok(None);
    }

    let mut all = list_environments(ws)?;

    if let EnvironmentChoice::Named(name) = choice {
        let needle = trim(name).to_lowercase();
        if let Some(found) = all.iter().find(|e| e.name.to_lowercase() == needle) {
            return Ok(Some(found.clone()));
        }
        let details: Vec<String> = if all.is_empty() {
            vec!["no environments exist".into()]
        } else {
            std::iter::once("available:".to_string())
                .chain(all.iter().map(|e| format!("  {}", e.name)))
                .collect()
        };
        return Err(
            PremanError::new(format!("environment \"{name}\" not found")).with_details(details),
        );
    }

    match all.len() {
        0 => Ok(None),
        1 => Ok(Some(all.remove(0))),
        _ => port.pick_environment(&all).map(Some),
    }
}
