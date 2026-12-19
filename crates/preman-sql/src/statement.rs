//! Whether a statement changes data, read from its words.
//!
//! Postgres refuses a write inside `BEGIN READ ONLY` and SQLite under `PRAGMA query_only`, so
//! neither needs this. MySQL does not: DDL commits the read-only transaction and runs anyway, and
//! TiDB ignores (4.x) or refuses (5.x and later) the read-only switch. So the MySQL family is
//! classified here before anything is sent, as TableCraft does.

/// The first words of a statement that only reads.
const READ_VERBS: [&str; 8] = [
    "SELECT", "SHOW", "EXPLAIN", "DESCRIBE", "DESC", "WITH", "VALUES", "TABLE",
];
/// Verbs whose statement never runs another one, whatever follows.
const DESCRIBING_VERBS: [&str; 3] = ["SHOW", "DESCRIBE", "DESC"];
/// Words that make a reading statement write: a CTE before `UPDATE`, `EXPLAIN ANALYZE DELETE`,
/// `SELECT ... INTO OUTFILE`.
const WRITE_WORDS: [&str; 17] = [
    "INSERT", "UPDATE", "DELETE", "REPLACE", "MERGE", "CREATE", "ALTER", "DROP", "TRUNCATE",
    "RENAME", "GRANT", "REVOKE", "CALL", "LOAD", "LOCK", "OUTFILE", "DUMPFILE",
];
const ANALYZE_WORD: &str = "ANALYZE";
const EXPLAIN_VERB: &str = "EXPLAIN";
/// `SELECT ... FOR UPDATE` locks rows and writes nothing.
const LOCKING_PREFIX: &str = "FOR";
const UPDATE_WORD: &str = "UPDATE";

/// True when `sql` may change data or schema.
pub fn changes_data(sql: &str) -> bool {
    let words = words(sql);
    let Some(first) = words.first() else {
        return false;
    };
    if !READ_VERBS.contains(&first.as_str()) {
        return true;
    }
    if DESCRIBING_VERBS.contains(&first.as_str()) {
        return false;
    }
    if first == EXPLAIN_VERB && !words.iter().any(|word| word == ANALYZE_WORD) {
        return false;
    }
    words.iter().enumerate().any(|(index, word)| {
        WRITE_WORDS.contains(&word.as_str())
            && !(word == UPDATE_WORD && index > 0 && words[index - 1] == LOCKING_PREFIX)
    })
}

/// The statement's bare words in upper case, outside quotes and comments.
fn words(sql: &str) -> Vec<String> {
    let bytes = sql.as_bytes();
    let mut words = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        let rest = &sql[at..];
        if rest.starts_with("--") || byte == b'#' {
            at += rest.find('\n').unwrap_or(rest.len());
        } else if let Some(body) = rest.strip_prefix("/*") {
            at += body.find("*/").map_or(rest.len(), |close| close + 4);
        } else if matches!(byte, b'\'' | b'"' | b'`') {
            let close = bytes[at + 1..]
                .iter()
                .position(|b| *b == byte)
                .map_or(bytes.len(), |offset| at + 1 + offset + 1);
            at = close;
        } else if byte.is_ascii_alphabetic() || byte == b'_' {
            let end = rest
                .bytes()
                .position(|b| !(b.is_ascii_alphanumeric() || b == b'_' || b == b'$'))
                .unwrap_or(rest.len());
            words.push(rest[..end].to_ascii_uppercase());
            at += end;
        } else {
            at += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_reads_when_classified_then_they_do_not_change_data() {
        for sql in [
            "SELECT * FROM orders WHERE note = 'drop table'",
            "  -- note\n select id, updated_at from t for update",
            "SHOW CREATE TABLE orders",
            "EXPLAIN DELETE FROM orders",
            "WITH x AS (SELECT 1) SELECT * FROM x",
            "DESC orders",
        ] {
            assert!(!changes_data(sql), "{sql}");
        }
    }

    #[test]
    fn given_writes_when_classified_then_they_change_data() {
        for sql in [
            "UPDATE orders SET state = 'x'",
            "drop table orders",
            "WITH x AS (SELECT 1) DELETE FROM orders",
            "EXPLAIN ANALYZE DELETE FROM orders",
            "SELECT * FROM t INTO OUTFILE '/tmp/x'",
            "SET @a = 1",
            "CALL refund(1)",
        ] {
            assert!(changes_data(sql), "{sql}");
        }
    }
}
