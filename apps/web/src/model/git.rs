//! Which rows carry a git mark. Port of `packages/desktop/src/renderer/model/git.ts`.

use protocol::{CatalogNode, GROUP_DEFINITION_SUFFIX, GitFileStatus};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitDecoration {
    Own(GitFileStatus),
    /// A group with a changed file somewhere below it.
    Descendant,
}

impl GitDecoration {
    /// Glyph, text colour class, tooltip.
    pub fn mark(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Own(GitFileStatus::Modified) => ("M", "text-warn", "Modified in git"),
            Self::Own(GitFileStatus::Added) => ("A", "text-ok", "Added in git"),
            Self::Own(GitFileStatus::Deleted) => ("D", "text-danger", "Deleted in git"),
            Self::Own(GitFileStatus::Renamed) => ("R", "text-accent", "Renamed in git"),
            Self::Own(GitFileStatus::Untracked) => ("U", "text-ok", "Untracked in git"),
            Self::Own(GitFileStatus::Conflicted) => ("!", "text-danger", "Conflicted in git"),
            Self::Descendant => ("•", "text-ink-faint", "Contains changes in git"),
        }
    }
}

/// Node id to its decoration: a request owns its file's status, a group its definition file's,
/// and every group above a changed path that has no status of its own gets `Descendant`.
pub fn decorations(nodes: &[CatalogNode], files: &BTreeMap<String, GitFileStatus>) -> HashMap<String, GitDecoration> {
    let mut decorations = HashMap::new();
    if files.is_empty() || nodes.is_empty() {
        return decorations;
    }
    let mut requests = HashSet::new();
    let mut groups = HashSet::new();
    for node in nodes {
        if node.kind.is_group() {
            groups.insert(node.id.as_str());
        } else {
            requests.insert(node.id.as_str());
        }
    }
    // Own status first, so the roll-up below can never overwrite one.
    for (path, status) in files {
        let owner = if requests.contains(path.as_str()) {
            Some(path.as_str())
        } else {
            path.strip_suffix(GROUP_DEFINITION_SUFFIX)
                .filter(|dir| groups.contains(dir))
        };
        if let Some(owner) = owner {
            decorations.insert(owner.to_owned(), GitDecoration::Own(*status));
        }
    }
    for path in files.keys() {
        let mut cut = path.rfind('/');
        while let Some(at) = cut {
            let ancestor = &path[..at];
            if groups.contains(ancestor) && !decorations.contains_key(ancestor) {
                decorations.insert(ancestor.to_owned(), GitDecoration::Descendant);
            }
            cut = ancestor.rfind('/');
        }
    }
    decorations
}

pub const UNSAVED_TITLE: &str = "Unsaved changes";

/// The row's tooltip when it has unsaved edits, a git mark, or both; the glyph shows only one.
pub fn title(unsaved: bool, decoration: Option<GitDecoration>) -> Option<String> {
    match (unsaved, decoration) {
        (false, None) => None,
        (false, Some(decoration)) => Some(decoration.mark().2.to_owned()),
        (true, None) => Some(UNSAVED_TITLE.to_owned()),
        (true, Some(decoration)) => Some(format!("{UNSAVED_TITLE} · {}", decoration.mark().2)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::{collection, folder, request};

    #[test]
    fn given_changed_files_when_decorated_then_owners_and_ancestors_are_marked() {
        let nodes = vec![
            collection("c", 1000.0),
            folder("c/f", "c", 1000.0, 1),
            request("c/f/r.request.yaml", "c/f", 1000.0, 2),
            folder("c/g", "c", 2000.0, 1),
        ];
        let files = BTreeMap::from([
            ("c/f/r.request.yaml".to_owned(), GitFileStatus::Modified),
            ("c/g/.resources/definition.yaml".to_owned(), GitFileStatus::Added),
            ("elsewhere.txt".to_owned(), GitFileStatus::Untracked),
        ]);
        let marks = decorations(&nodes, &files);
        assert_eq!(marks["c/f/r.request.yaml"], GitDecoration::Own(GitFileStatus::Modified));
        assert_eq!(marks["c/g"], GitDecoration::Own(GitFileStatus::Added));
        assert_eq!(marks["c/f"], GitDecoration::Descendant);
        assert_eq!(marks["c"], GitDecoration::Descendant);
        assert_eq!(marks.len(), 4);
    }

    #[test]
    fn given_both_facts_when_titled_then_they_compose() {
        let modified = Some(GitDecoration::Own(GitFileStatus::Modified));
        assert_eq!(title(true, modified).unwrap(), "Unsaved changes · Modified in git");
        assert_eq!(title(false, modified).unwrap(), "Modified in git");
        assert_eq!(title(true, None).unwrap(), "Unsaved changes");
        assert_eq!(title(false, None), None);
    }
}
