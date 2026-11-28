//! Where a search hit lives in the editor. Port of `model/search.ts`: a lookup table rather than a
//! rule, because the sub-tabs are a design decision about where fields belong.

use protocol::FieldStep;

use crate::model::tabs::SubTab;

/// Fields the method/URL bar already shows: a hit there leaves the sub-tab alone.
const BAR_FIELDS: [&str; 3] = ["url", "method", "methodPath"];

const SECTION_BY_FIELD: [(&str, SubTab); 11] = [
    ("queryParams", SubTab::Params),
    ("metadata", SubTab::Params),
    ("auth", SubTab::Auth),
    ("headers", SubTab::Headers),
    ("body", SubTab::Body),
    ("message", SubTab::Body),
    ("scripts", SubTab::Scripts),
    ("name", SubTab::Settings),
    ("description", SubTab::Settings),
    ("settings", SubTab::Settings),
    ("schema", SubTab::Settings),
];

/// The one place every field is visible, so an unmapped hit still lands where it can be read.
const FALLBACK: SubTab = SubTab::Yaml;
const PATH_SEPARATOR: &str = ".";

/// `sectionFor`: which sub-tab to open a hit on, or `None` to leave the current one alone.
pub fn section_for(field_path: &[FieldStep]) -> Option<SubTab> {
    let Some(FieldStep::Key(head)) = field_path.first() else {
        return Some(FALLBACK);
    };
    if BAR_FIELDS.contains(&head.as_str()) {
        return None;
    }
    let section = SECTION_BY_FIELD
        .iter()
        .find(|(field, _)| *field == head)
        .map_or(FALLBACK, |(_, section)| *section);
    Some(section)
}

/// `describeFieldPath`: a field path as one readable token.
pub fn describe_field_path(field_path: &[FieldStep]) -> String {
    field_path
        .iter()
        .map(|step| match step {
            FieldStep::Key(key) => key.clone(),
            FieldStep::Index(index) => index.to_string(),
        })
        .collect::<Vec<_>>()
        .join(PATH_SEPARATOR)
}

/// The summary line over the results: `Summary` in `SearchPane.tsx`.
pub fn summary(total: usize, truncated: bool) -> String {
    let counted = match total {
        0 => "No matches.".to_owned(),
        1 => "1 match".to_owned(),
        _ => format!("{total} matches"),
    };
    let more = if truncated {
        " (more were found than are shown)"
    } else {
        ""
    };
    format!("{counted}{more}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(text: &str) -> FieldStep {
        FieldStep::Key(text.to_owned())
    }

    #[test]
    fn given_field_paths_when_mapped_then_the_typescript_sections_come_back() {
        assert_eq!(section_for(&[key("url")]), None);
        assert_eq!(
            section_for(&[key("metadata"), FieldStep::Index(0)]),
            Some(SubTab::Params)
        );
        assert_eq!(
            section_for(&[key("scripts"), FieldStep::Index(0), key("code")]),
            Some(SubTab::Scripts)
        );
        assert_eq!(section_for(&[key("tls")]), Some(SubTab::Yaml));
        assert_eq!(section_for(&[FieldStep::Index(3)]), Some(SubTab::Yaml));
        assert_eq!(section_for(&[]), Some(SubTab::Yaml));
    }

    #[test]
    fn given_a_path_when_described_then_steps_join_with_dots() {
        assert_eq!(
            describe_field_path(&[key("scripts"), FieldStep::Index(0), key("code")]),
            "scripts.0.code"
        );
    }

    #[test]
    fn given_counts_when_summarised_then_the_copy_matches() {
        assert_eq!(summary(0, false), "No matches.");
        assert_eq!(summary(1, false), "1 match");
        assert_eq!(summary(23, true), "23 matches (more were found than are shown)");
    }
}
