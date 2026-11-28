//! `packages/cli/src/prompt.ts`: the TTY `SelectionPort`.
//!
//! Prompting is only honest when a human is on both ends of the pipe; anywhere else the run fails
//! on the ambiguity and lists the candidates, exactly as `failOnAmbiguity` does. The picker itself
//! is `inquire`'s, not `@inquirer/prompts`': the same question and the same case-insensitive
//! substring filter, drawn by a different library.

use std::io::IsTerminal;

use core_api_rs::select::{FAIL_ON_AMBIGUITY, SelectionPort};
use core_errors_rs::PremanError;
use core_workspace_rs::port::collections::{RunTarget, target_labels};
use core_workspace_rs::port::environments::EnvironmentEntry;
use inquire::{InquireError, Select};

/// What `@inquirer/prompts` throws on Ctrl-C.
const FORCE_CLOSED: &str = "User force closed the prompt with SIGINT";

pub fn is_interactive() -> bool {
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

fn prompt_error(error: InquireError) -> PremanError {
    match error {
        InquireError::OperationCanceled | InquireError::OperationInterrupted => {
            PremanError::new(FORCE_CLOSED)
        }
        other => PremanError::new(other.to_string()),
    }
}

/// Picks one of `labels` by index, filtering on a case-insensitive substring.
fn pick(message: &str, labels: Vec<String>) -> Result<usize, PremanError> {
    let rows: Vec<Row> = labels
        .into_iter()
        .enumerate()
        .map(|(index, label)| Row { index, label })
        .collect();
    Select::new(message, rows)
        .with_scorer(&|input, _row, label, _index| {
            let needle = input.to_lowercase();
            (needle.is_empty() || label.to_lowercase().contains(&needle)).then_some(0)
        })
        .prompt()
        .map(|row| row.index)
        .map_err(prompt_error)
}

struct Row {
    index: usize,
    label: String,
}

impl std::fmt::Display for Row {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

pub struct InteractiveSelection;

impl SelectionPort for InteractiveSelection {
    fn pick_request(
        &self,
        candidates: &[RunTarget],
        selector: Option<&str>,
    ) -> Result<RunTarget, PremanError> {
        if !is_interactive() {
            return FAIL_ON_AMBIGUITY.pick_request(candidates, selector);
        }
        let message = match selector {
            None => "Select a request".to_string(),
            Some(selector) => format!("Select what to run matching \"{selector}\""),
        };
        let index = pick(&message, target_labels(candidates))?;
        candidates
            .get(index)
            .cloned()
            .ok_or_else(|| PremanError::new(FORCE_CLOSED))
    }

    fn pick_environment(
        &self,
        candidates: &[EnvironmentEntry],
    ) -> Result<EnvironmentEntry, PremanError> {
        if !is_interactive() {
            return FAIL_ON_AMBIGUITY.pick_environment(candidates);
        }
        let labels = candidates.iter().map(|e| e.name.clone()).collect();
        let index = pick("Select an environment", labels)?;
        candidates
            .get(index)
            .cloned()
            .ok_or_else(|| PremanError::new(FORCE_CLOSED))
    }
}
