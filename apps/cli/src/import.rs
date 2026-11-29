//! `packages/cli/src/import.ts`: where a paste comes from, and which group it lands in.

use core_api_rs::import::CommandFormat;
use core_errors_rs::{Exit, PremanError};
use core_protobuf_rs::jsval::js_trim;
use core_workspace_rs::port::collections::{RequestGroup, list_groups, list_requests};
use core_workspace_rs::port::definitions::GroupKind;
use core_workspace_rs::port::discover::require_workspace;
use core_workspace_rs::port::path;
use std::io::IsTerminal;

use crate::nodefs;

const PARENT: &str = "..";
const PATH_SEPARATOR: &str = "/";
const SINGLE_QUOTE: &str = "'";
const ESCAPED_QUOTE: &str = "'\\''";

pub const FENCE_MESSAGE: &str = "put the pasted command after a `--` fence";
pub const FENCE_DETAILS: [&str; 2] = [
    "preman owns -d, -e, -k, -n, -r and -v, and curl spells all six differently",
    "example: preman import curl --into acme -- curl -k -H 'accept: application/json' https://api.test/orders",
];

fn usage(message: impl Into<String>, details: impl IntoIterator<Item = String>) -> PremanError {
    PremanError::new(message)
        .with_exit_code(Exit::Cli)
        .with_details(details)
}

fn format_named(name: &str) -> Option<CommandFormat> {
    match name {
        "curl" => Some(CommandFormat::Curl),
        "grpcurl" => Some(CommandFormat::Grpcurl),
        _ => None,
    }
}

pub fn import_format(raw: Option<&str>) -> Result<Option<CommandFormat>, PremanError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    match format_named(&js_trim(raw).to_lowercase()) {
        Some(format) => Ok(Some(format)),
        None => Err(usage(
            format!("unknown import format \"{raw}\""),
            ["expected curl or grpcurl".to_string()],
        )),
    }
}

/// Whether a positional is the optional format word rather than the start of the paste.
pub fn is_import_format(word: &str) -> bool {
    format_named(word).is_some()
}

/// `BARE_WORD`: `/^[A-Za-z0-9_@%+=:,./-]+$/`.
fn quoted(word: &str) -> String {
    let bare = !word.is_empty()
        && word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&b));
    if bare {
        return word.to_string();
    }
    format!(
        "{SINGLE_QUOTE}{}{SINGLE_QUOTE}",
        word.replace(SINGLE_QUOTE, ESCAPED_QUOTE)
    )
}

pub fn fence_error() -> PremanError {
    usage(FENCE_MESSAGE, FENCE_DETAILS.map(String::from))
}

/// The text to import: `--from`, then fenced positionals, then stdin.
pub fn pasted_text(
    from: Option<&str>,
    words: &[String],
    fenced: bool,
) -> Result<String, PremanError> {
    if let Some(from) = from {
        return nodefs::read_file(from)
            .map_err(|cause| usage(format!("could not read \"{from}\""), [cause]));
    }
    if !words.is_empty() {
        if !fenced {
            return Err(fence_error());
        }
        return Ok(words
            .iter()
            .map(|w| quoted(w))
            .collect::<Vec<_>>()
            .join(" "));
    }
    if std::io::stdin().is_terminal() {
        return Err(usage(
            "there is nothing to import",
            [
                "pipe the command in, or pass --from <file>, or fence it: preman import -- curl …"
                    .to_string(),
            ],
        ));
    }
    nodefs::read_stdin().map_err(|cause| usage(cause, []))
}

pub struct ImportDestination {
    pub root: String,
    /// The group's display path, e.g. `acme` or `acme/orders`.
    pub path: String,
    /// The directory the request file goes in.
    pub dir: String,
}

/// The directory a group occupies, climbed from a request: a group's `path` carries its display
/// name, which need not match the directory on disk.
fn directory_of(group: &RequestGroup) -> String {
    let Some(entry) = group.requests.first() else {
        return String::new();
    };
    let depth = entry.ancestors.iter().position(|a| a.path == group.path);
    let climb = depth.map_or(0, |d| entry.ancestors.len() - 1 - d);
    let base = path::dirname(&entry.file_path);
    let mut parts = vec![base.as_str()];
    parts.extend(std::iter::repeat_n(PARENT, climb));
    path::join(&parts)
}

pub fn resolve_destination(
    dir: &str,
    into: Option<&str>,
) -> Result<ImportDestination, PremanError> {
    let ws = require_workspace(dir)?;
    let groups = list_groups(&list_requests(&ws)?);
    if groups.is_empty() {
        return Err(usage(
            "this workspace has no collection to import into",
            ["a collection is a directory under postman/collections holding at least one request".to_string()],
        ));
    }
    let chosen = match into {
        None => only_collection(&groups)?,
        Some(into) => matching(&groups, into)?,
    };
    Ok(ImportDestination {
        root: ws.root.clone(),
        path: chosen.path.clone(),
        dir: directory_of(chosen),
    })
}

fn listed<'a>(groups: impl IntoIterator<Item = &'a RequestGroup>) -> Vec<String> {
    groups
        .into_iter()
        .map(|g| format!("  {}", g.path))
        .collect()
}

fn only_collection(groups: &[RequestGroup]) -> Result<&RequestGroup, PremanError> {
    let collections: Vec<&RequestGroup> = groups
        .iter()
        .filter(|g| g.kind == GroupKind::Collection)
        .collect();
    if let [only] = collections.as_slice() {
        return Ok(only);
    }
    let mut details = listed(collections);
    details.push("a folder works too: --into acme/orders".to_string());
    Err(usage(
        "say which collection to import into with --into <name>",
        details,
    ))
}

fn matching<'a>(groups: &'a [RequestGroup], into: &str) -> Result<&'a RequestGroup, PremanError> {
    let needle = js_trim(into).to_lowercase();
    let suffix = format!("{PATH_SEPARATOR}{needle}");
    let tiers: [&dyn Fn(&RequestGroup) -> bool; 3] = [
        &|g| g.path.to_lowercase() == needle,
        &|g| g.name.to_lowercase() == needle,
        &|g| g.path.to_lowercase().ends_with(&suffix),
    ];
    for predicate in tiers {
        let hits: Vec<&RequestGroup> = groups.iter().filter(|g| predicate(g)).collect();
        match hits.as_slice() {
            [] => {}
            [only] => return Ok(only),
            _ => {
                let mut details = listed(hits.iter().copied());
                details.push("name one of them exactly".to_string());
                return Err(usage(
                    format!("\"{into}\" matches {} groups", hits.len()),
                    details,
                ));
            }
        }
    }
    let mut details = listed(groups);
    details.push("run `preman list` to see the workspace".to_string());
    Err(usage(
        format!("no collection or folder matches \"{into}\""),
        details,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_words_when_quoted_then_shell_safe_words_stay_bare() {
        assert_eq!(quoted("https://x.test/a?b"), "'https://x.test/a?b'");
        assert_eq!(quoted("-k"), "-k");
        assert_eq!(quoted("it's"), "'it'\\''s'");
        assert_eq!(quoted(""), "''");
    }

    #[test]
    fn given_format_words_when_parsed_then_case_and_space_are_forgiven() {
        assert_eq!(
            import_format(Some(" CURL ")).ok().flatten(),
            Some(CommandFormat::Curl)
        );
        let error = import_format(Some("httpie")).err().unwrap_or_default();
        assert_eq!(error.message, "unknown import format \"httpie\"");
        assert!(!is_import_format("Curl"));
    }
}
