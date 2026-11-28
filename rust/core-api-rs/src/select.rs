//! Port of `api/select.ts`: the [`SelectionPort`] a caller supplies to resolve ambiguity, and
//! [`FailOnAmbiguity`], the default that refuses to guess and lists the candidates.
//!
//! The TypeScript port returns promises; here a port is a plain blocking call, so a front end
//! that has to ask a window blocks the run thread on its own channel until the answer comes back.

use core_errors_rs::PremanError;
use core_workspace_rs::port::collections::{RunTarget, target_labels};
use core_workspace_rs::port::environments::EnvironmentEntry;

/// Consulted only where the engine has more than one legitimate answer. Every deterministic
/// branch stays in the engine, so a port can never widen or narrow what counts as a candidate.
pub trait SelectionPort {
    fn pick_request(
        &self,
        candidates: &[RunTarget],
        selector: Option<&str>,
    ) -> Result<RunTarget, PremanError>;
    fn pick_environment(
        &self,
        candidates: &[EnvironmentEntry],
    ) -> Result<EnvironmentEntry, PremanError>;
}

/// The default (`failOnAmbiguity`): refuse to guess and list the candidates. This is what the
/// CLI has always done when it is not attached to a terminal.
#[derive(Clone, Copy, Debug, Default)]
pub struct FailOnAmbiguity;

/// `failOnAmbiguity` as a value, for `args.select ?? failOnAmbiguity`.
pub const FAIL_ON_AMBIGUITY: FailOnAmbiguity = FailOnAmbiguity;

impl SelectionPort for FailOnAmbiguity {
    fn pick_request(
        &self,
        candidates: &[RunTarget],
        selector: Option<&str>,
    ) -> Result<RunTarget, PremanError> {
        let heading = match selector {
            None => "several requests exist; name one".to_string(),
            Some(selector) => format!("\"{selector}\" is ambiguous"),
        };
        // Labelled as a set, not one by one: two candidates that read the same tell the reader
        // nothing about which is which and leave them with nothing to type.
        let details = std::iter::once("candidates:".to_string()).chain(
            target_labels(candidates)
                .into_iter()
                .map(|label| format!("  {label}")),
        );
        Err(PremanError::new(heading).with_details(details))
    }

    fn pick_environment(
        &self,
        candidates: &[EnvironmentEntry],
    ) -> Result<EnvironmentEntry, PremanError> {
        let details = std::iter::once("available:".to_string()).chain(
            candidates
                .iter()
                .map(|environment| format!("  {}", environment.name)),
        );
        Err(PremanError::new("multiple environments exist; pass -e <NAME>").with_details(details))
    }
}
