//! What a request block's scripts set in the environment, read as a table: the side panel's Last
//! run shows one per write, saved or refused (record 115), where a note on one line could not be
//! read past a handful of values.

use protocol::flow::EnvWrite;

const SAVED: &str = "Saved";
const NOT_SAVED: &str = "Not saved";

/// One write as the side panel lays it out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteTable {
    /// `Saved to QC.environment.yaml`, or `Not saved: scripts may not update the environment
    /// (from the flow)`.
    pub heading: String,
    /// The file from the workspace root, for the heading's tooltip.
    pub file: Option<String>,
    pub refused: bool,
    /// Whether a Before column is drawn: some value's earlier value is known.
    pub before: bool,
    pub rows: Vec<WriteRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteRow {
    pub key: String,
    pub value: String,
    /// What the environment held before the request; `None` when it did not have the variable.
    pub before: Option<String>,
    /// The value is not what it was before.
    pub changed: bool,
}

#[must_use]
pub fn write_table(write: &EnvWrite) -> WriteTable {
    let heading = match (&write.refused, &write.file) {
        (Some(why), _) => format!("{NOT_SAVED}: {why}"),
        (None, Some(file)) => format!("{SAVED} to {}", file_name(file)),
        (None, None) => SAVED.to_owned(),
    };
    let rows = write
        .values
        .iter()
        .map(|value| WriteRow {
            key: value.key.clone(),
            value: value.value.clone(),
            before: value.before.clone(),
            changed: value.before.as_ref() != Some(&value.value),
        })
        .collect();
    WriteTable {
        heading,
        file: write.file.clone(),
        refused: write.refused.is_some(),
        before: write.values.iter().any(|value| value.before.is_some()),
        rows,
    }
}

/// `QC.environment.yaml` of `postman/environments/QC.environment.yaml`: the heading names the
/// environment, and the whole path is its tooltip.
fn file_name(file: &str) -> &str {
    file.rsplit(['/', '\\']).next().unwrap_or(file)
}

#[cfg(test)]
mod tests {
    use protocol::flow::EnvValue;

    use super::*;

    fn value(key: &str, value: &str, before: Option<&str>) -> EnvValue {
        EnvValue {
            key: key.to_owned(),
            value: value.to_owned(),
            before: before.map(str::to_owned),
        }
    }

    #[test]
    fn given_a_saved_write_when_tabled_then_the_file_heads_it_and_changed_values_are_marked() {
        let table = write_table(&EnvWrite {
            file: Some("postman/environments/LOCAL.environment.yaml".to_owned()),
            refused: None,
            values: vec![
                value("ac_order_no", "o-42", Some("o-old")),
                value("ac_fee_amount", "", Some("")),
                value("ac_app_trans_id", "t-1", None),
            ],
        });
        assert_eq!(table.heading, "Saved to LOCAL.environment.yaml");
        assert!(table.before);
        assert!(!table.refused);
        let changed: Vec<bool> = table.rows.iter().map(|row| row.changed).collect();
        assert_eq!(changed, [true, false, true]);
    }

    #[test]
    fn given_a_refused_write_when_tabled_then_its_reason_heads_it() {
        let table = write_table(&EnvWrite {
            file: None,
            refused: Some("scripts may not update the environment (from the flow)".to_owned()),
            values: vec![value("order_no", "o-42", None)],
        });
        assert_eq!(
            table.heading,
            "Not saved: scripts may not update the environment (from the flow)"
        );
        assert!(table.refused);
        assert!(!table.before);
    }
}
