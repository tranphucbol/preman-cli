//! `import/plan.ts` (the part with no dependency on the workspace): a dropped flag.
//! `ImportPlan` itself lives with `api/import.ts` in `core-api-rs`, beside the spec plan it holds.

use serde::{Deserialize, Serialize};

/// A flag the command carried that a request file has no field for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DroppedFlag {
    /// As the user wrote it, so it can be found in the paste.
    pub flag: String,
    /// One clause saying why, and where the capability lives instead.
    pub reason: String,
}

/// `{ key, value }`, the pair both parsers produce.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyValueEntry {
    pub key: String,
    pub value: String,
}

impl KeyValueEntry {
    pub fn new(key: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            value: value.into(),
        }
    }
}

/// The flag as the tokeniser read it.
#[derive(Debug, Clone)]
pub(crate) struct Flag {
    /// Canonical long name, without the leading dashes.
    pub name: String,
    /// As the user wrote it, so a message can be found in the paste.
    pub spelling: String,
    pub value: Option<String>,
}

pub(crate) fn drop_flag(dropped: &mut Vec<DroppedFlag>, spelling: &str, reason: &str) {
    if dropped.iter().any(|entry| entry.flag == spelling) {
        return;
    }
    dropped.push(DroppedFlag {
        flag: spelling.to_string(),
        reason: reason.to_string(),
    });
}

/// `stripCommand`: the words after the program name, if the paste led with one.
pub(crate) fn strip_command<'a>(words: &'a [String], programs: &[&str]) -> &'a [String] {
    let Some(first) = words.first() else {
        return words;
    };
    let program = first.rsplit('/').next().unwrap_or(first);
    if programs.contains(&program.to_lowercase().as_str()) {
        &words[1..]
    } else {
        words
    }
}

pub(crate) fn usage(message: String, details: Vec<String>) -> core_errors_rs::PremanError {
    core_errors_rs::PremanError::new(message)
        .with_exit_code(core_errors_rs::Exit::Cli)
        .with_details(details)
}

pub(crate) fn require_value(flag: &Flag) -> Result<String, core_errors_rs::PremanError> {
    flag.value.clone().ok_or_else(|| {
        usage(
            format!("{} needs a value", flag.spelling),
            vec!["the command ends before the value it expects".into()],
        )
    })
}
