//! `grep`'s answer: every request and group file that holds the query, as the workspace search
//! in the sidebar lists it.

use serde::{Deserialize, Serialize};

/// A field path step, the TypeScript's `string | number`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FieldStep {
    Index(u64),
    Key(String),
}

/// A hit on a key, or on a value: only the second is editable text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MatchPlace {
    Key,
    Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GrepMatch {
    pub node_id: String,
    pub file: String,
    pub field_path: Vec<FieldStep>,
    #[serde(rename = "where")]
    pub place: MatchPlace,
    pub line: u64,
    pub preview: String,
    pub offset: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrepResult {
    pub matches: Vec<GrepMatch>,
    /// The engine stopped at its match limit.
    pub truncated: bool,
    pub warnings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_the_engines_answer_when_read_then_paths_keep_keys_and_indexes() {
        let text = r#"{"matches":[{"nodeId":"a/b.request.yaml","file":"/w/a/b.request.yaml","fieldPath":["scripts",0,"code"],"where":"value","line":7,"preview":"pm.test","offset":42}],"truncated":false,"warnings":[]}"#;
        let result: Result<GrepResult, _> = serde_json::from_str(text);
        let matches = result.map(|result| result.matches).unwrap_or_default();
        assert_eq!(
            matches.first().map(|hit| hit.field_path.clone()),
            Some(vec![
                FieldStep::Key("scripts".to_owned()),
                FieldStep::Index(0),
                FieldStep::Key("code".to_owned())
            ])
        );
        assert_eq!(matches.first().map(|hit| hit.place), Some(MatchPlace::Value));
    }
}
