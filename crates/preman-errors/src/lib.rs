//! The Rust port of `packages/core/src/errors.ts` (`core::errors` in the glossary).
//!
//! Every Rust crate builds its failures with this type. `From<PremanError> for String` keeps only
//! the message, as the TypeScript `error.message` did; the details, exit code and `abortsGroup`
//! reach a Rust caller.

#![forbid(unsafe_code)]

use std::fmt;

/// Process exit codes, kept in one place so the CLI and tests agree (`EXIT`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum Exit {
    Ok = 0,
    /// Bad CLI usage, missing workspace, unparseable request, unresolved variable...
    #[default]
    Cli = 1,
    /// Transport-level failure: gRPC status != OK.
    Transport = 2,
    /// Call succeeded but the payload reports a business failure (return_code != OK).
    Business = 3,
    /// Call and payload were fine, but a `pm.test` assertion failed.
    Test = 4,
}

impl Exit {
    /// The number the process exits with.
    pub fn code(self) -> i32 {
        self as i32
    }
}

/// An error we caused on purpose and whose message is safe to show verbatim.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PremanError {
    pub message: String,
    pub exit_code: Exit,
    /// Extra lines printed under the message, e.g. a list of available methods.
    pub details: Vec<String>,
    /// Set when the failure is a broken shared precondition (a collection- or folder-level
    /// script), so a group run stops instead of reporting the same failure once per request.
    pub aborts_group: bool,
    /// Where in a source file the failure points, for a front end to show as more than text.
    /// Boxed because almost no error has one, and every `Result` carrying a `PremanError`
    /// would otherwise pay for it.
    pub pointer: Option<Box<SourcePointer>>,
}

/// What a failure in a source file (a `.proto` that did not parse or import) can say beyond its
/// text: the place, and what was most likely meant.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SourcePointer {
    pub location: Option<SourceLocation>,
    /// A missing import's near namesake.
    pub suggestion: Option<String>,
}

/// A place in a file. `line` and `column` are 1-based; either is absent when unknown.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SourceLocation {
    pub file: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

impl PremanError {
    /// `new PremanError(message)`: exit code `CLI`, no details.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            ..Self::default()
        }
    }

    pub fn with_details(mut self, details: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.details = details.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_exit_code(mut self, exit_code: Exit) -> Self {
        self.exit_code = exit_code;
        self
    }

    pub fn aborting_group(mut self) -> Self {
        self.aborts_group = true;
        self
    }

    pub fn with_location(mut self, location: Option<SourceLocation>) -> Self {
        self.pointer_mut().location = location;
        self.drop_empty_pointer()
    }

    pub fn with_suggestion(mut self, suggestion: Option<String>) -> Self {
        self.pointer_mut().suggestion = suggestion;
        self.drop_empty_pointer()
    }

    pub fn location(&self) -> Option<&SourceLocation> {
        self.pointer.as_ref()?.location.as_ref()
    }

    pub fn suggestion(&self) -> Option<&str> {
        self.pointer.as_ref()?.suggestion.as_deref()
    }

    fn pointer_mut(&mut self) -> &mut SourcePointer {
        self.pointer.get_or_insert_with(Box::default)
    }

    fn drop_empty_pointer(mut self) -> Self {
        if self.pointer.as_deref() == Some(&SourcePointer::default()) {
            self.pointer = None;
        }
        self
    }
}

impl fmt::Display for PremanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for PremanError {}

impl From<PremanError> for String {
    fn from(error: PremanError) -> Self {
        error.message
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_exit_codes_when_read_then_match_typescript() {
        let codes = [
            Exit::Ok,
            Exit::Cli,
            Exit::Transport,
            Exit::Business,
            Exit::Test,
        ];
        assert_eq!(codes.map(Exit::code), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn given_message_only_when_constructed_then_defaults_match_typescript() {
        let error = PremanError::new("boom");
        assert_eq!(error.exit_code, Exit::Cli);
        assert!(error.details.is_empty());
        assert!(!error.aborts_group);
        assert_eq!(error.to_string(), "boom");
    }

    #[test]
    fn given_options_when_constructed_then_kept() {
        let error = PremanError::new("boom")
            .with_details(["a", "b"])
            .with_exit_code(Exit::Transport)
            .aborting_group();
        assert_eq!(error.details, ["a", "b"]);
        assert_eq!(error.exit_code, Exit::Transport);
        assert!(error.aborts_group);
        assert_eq!(String::from(error), "boom");
    }

    #[test]
    fn given_a_place_and_a_suggestion_when_constructed_then_kept_beside_the_message() {
        let at = SourceLocation {
            file: "/ws/a.proto".into(),
            line: Some(3),
            column: Some(9),
        };
        let error = PremanError::new("boom")
            .with_location(Some(at.clone()))
            .with_suggestion(Some("b.proto".into()));
        assert_eq!(error.location(), Some(&at));
        assert_eq!(error.suggestion(), Some("b.proto"));
        assert_eq!(error.to_string(), "boom");
        let plain = PremanError::new("boom")
            .with_location(None)
            .with_suggestion(None);
        assert_eq!(plain.location(), None);
        assert_eq!(plain, PremanError::new("boom"));
    }
}
