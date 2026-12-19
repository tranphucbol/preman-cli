//! Laying a query out for reading, and never changing what it runs (TableCraft's decisions 042,
//! 061 and 062). `sqlformat` prints; this module decides whether its print may replace the text.
//!
//! The formatter reads neither `{{tokens}}` nor every dialect's comments and quotes, so a token
//! goes in as a stand-in word, a block comment over several lines as a stand-in comment and a
//! dollar-quoted or escaped string as a stand-in string, and each comes back exactly as written. The printed text is then read again with preman's own
//! lexer: its tokens must be the input's, a keyword's case aside, or the text is left as it is.
//! Half a format is never applied.

use preman_errors::PremanError;
use preman_vars::interpolate::next_token;
use sqlformat::{FormatOptions, Indent, QueryParams};

use crate::dialect::Dialect;

const REFUSED: &str = "Format left this query as it is.";
const CHANGED: &str = "formatting would change the statement";
const UNCLOSED: &str = "a quote or a comment is not closed";
const LOST: &str = "a {{variable}} or a comment did not come back whole";
const INDENT_SPACES: u8 = 2;
const TOKEN_STAND_IN: &str = "preman_token_";
const SHIELD_STAND_IN: &str = "preman_shield_";

/// The words the formatter may write in capitals; any other word whose case it changed goes back
/// to how it was written. Postgres and SQLite read an unquoted name without regard to case, so
/// only MySQL, whose table names and aliases can care, decides the list: each word is one MySQL
/// reserves, which no unquoted name there can be, or one of the clause words `ANY`, `CAST`,
/// `END`, `FULL`, `OFFSET` and `RETURNING`, which no one names a table.
const KEYWORDS: &[&str] = &[
    "ADD",
    "ALL",
    "ALTER",
    "AND",
    "ANY",
    "AS",
    "ASC",
    "BETWEEN",
    "BY",
    "CASE",
    "CAST",
    "CHECK",
    "COLLATE",
    "COLUMN",
    "CONSTRAINT",
    "CREATE",
    "CROSS",
    "DEFAULT",
    "DELETE",
    "DESC",
    "DISTINCT",
    "DIV",
    "DROP",
    "DUAL",
    "ELSE",
    "END",
    "EXCEPT",
    "EXISTS",
    "EXPLAIN",
    "FALSE",
    "FETCH",
    "FOR",
    "FOREIGN",
    "FROM",
    "FULL",
    "GROUP",
    "HAVING",
    "IF",
    "IGNORE",
    "IN",
    "INDEX",
    "INNER",
    "INSERT",
    "INTERSECT",
    "INTERVAL",
    "INTO",
    "IS",
    "JOIN",
    "KEY",
    "LATERAL",
    "LEFT",
    "LIKE",
    "LIMIT",
    "MOD",
    "NATURAL",
    "NOT",
    "NULL",
    "OFFSET",
    "ON",
    "OR",
    "ORDER",
    "OUTER",
    "OVER",
    "PARTITION",
    "PRIMARY",
    "RANGE",
    "RECURSIVE",
    "REFERENCES",
    "REGEXP",
    "RENAME",
    "REPLACE",
    "RETURNING",
    "RIGHT",
    "SELECT",
    "SET",
    "TABLE",
    "THEN",
    "TO",
    "TRUE",
    "UNION",
    "UNIQUE",
    "UPDATE",
    "USING",
    "VALUES",
    "WHEN",
    "WHERE",
    "WINDOW",
    "WITH",
    "XOR",
];

/// Operators of more than one character, longest first so the lexer takes the whole of each.
const OPERATORS: &[&str] = &[
    "<=>", "->>", "#>>", "!~*", "||/", "<=", ">=", "<>", "!=", "||", "::", "->", ":=", "#>", "&&",
    "<<", ">>", "~*", "!~", "@>", "<@", "|/", "^@", "?|", "?&", "!!",
];

/// `text` laid out for `dialect`, or an error naming why it was left as it is.
pub fn format(text: &str, dialect: Dialect) -> Result<String, PremanError> {
    if text.trim().is_empty() {
        return Ok(text.to_owned());
    }
    let refuse = |reason: &str| PremanError::new(REFUSED).with_details([reason.to_owned()]);
    let salt = salt_for(text);
    let (with_tokens, tokens) = shield_tokens(text, &salt);
    let input = lex(&with_tokens, dialect).map_err(|_| refuse(UNCLOSED))?;
    let (shielded, pieces) = shield_pieces(&with_tokens, &input, &salt);
    let expected = lex(&shielded, dialect).map_err(|_| refuse(UNCLOSED))?;
    let options = FormatOptions {
        indent: Indent::Spaces(INDENT_SPACES),
        uppercase: Some(true),
        dialect: match dialect {
            Dialect::Postgres => sqlformat::Dialect::PostgreSql,
            Dialect::Mysql | Dialect::Sqlite => sqlformat::Dialect::Generic,
        },
        ..FormatOptions::default()
    };
    let printed = sqlformat::format(&shielded, &QueryParams::None, &options);
    let printed = keep_case(&printed, &expected, dialect).ok_or_else(|| refuse(CHANGED))?;
    let restored = restore(&printed, &pieces)
        .and_then(|text| restore(&text, &tokens))
        .ok_or_else(|| refuse(LOST))?;
    Ok(if text.ends_with('\n') && !restored.ends_with('\n') {
        format!("{restored}\n")
    } else {
        restored
    })
}

/// A salt no stand-in of which already appears in `text`.
fn salt_for(text: &str) -> String {
    (0u32..)
        .map(|n| format!("{n}x"))
        .find(|salt| {
            !text.contains(&format!("{TOKEN_STAND_IN}{salt}"))
                && !text.contains(&format!("{SHIELD_STAND_IN}{salt}"))
        })
        .unwrap_or_default()
}

/// Every `{{token}}` replaced by a word the formatter reads as a name, and what each stood for.
fn shield_tokens(text: &str, salt: &str) -> (String, Vec<(String, String)>) {
    let mut out = String::with_capacity(text.len());
    let mut stand_ins = Vec::new();
    let mut rest = text;
    while let Some((start, end, _)) = next_token(rest) {
        let stand_in = format!("{TOKEN_STAND_IN}{salt}_{}_", stand_ins.len());
        out.push_str(&rest[..start]);
        out.push_str(&stand_in);
        stand_ins.push((stand_in, rest[start..end].to_owned()));
        rest = &rest[end..];
    }
    out.push_str(rest);
    (out, stand_ins)
}

/// Every block comment over more than one line replaced by a one-line comment, whose lines the
/// formatter would otherwise indent again, and every string or number it cannot read (a dollar
/// quote, a prefixed or backslash-escaped string, a hex or binary number) by a plain stand-in,
/// which it would otherwise split.
fn shield_pieces(text: &str, lexed: &[Lexeme], salt: &str) -> (String, Vec<(String, String)>) {
    let mut out = String::with_capacity(text.len());
    let mut stand_ins = Vec::new();
    let mut at = 0;
    for lexeme in lexed {
        let piece = &text[lexeme.start..lexeme.end];
        let n = stand_ins.len();
        let stand_in = match lexeme.kind {
            Kind::Comment if piece.starts_with("/*") && piece.contains('\n') => {
                format!("/*{SHIELD_STAND_IN}{salt}_{n}_*/")
            }
            Kind::Quoted if !piece.starts_with(['\'', '"', '`', '[']) || piece.contains('\\') => {
                format!("'{SHIELD_STAND_IN}{salt}_{n}_'")
            }
            // `0x1F`, `0b101`: the formatter splits the prefix from the digits.
            Kind::Number
                if piece.contains(|c: char| c.is_ascii_alphabetic() && c != 'e' && c != 'E') =>
            {
                format!("{SHIELD_STAND_IN}{salt}_{n}_")
            }
            _ => continue,
        };
        out.push_str(&text[at..lexeme.start]);
        out.push_str(&stand_in);
        stand_ins.push((stand_in, piece.to_owned()));
        at = lexeme.end;
    }
    out.push_str(&text[at..]);
    (out, stand_ins)
}

/// `text` with each stand-in put back; `None` when one is not there exactly once.
fn restore(text: &str, stand_ins: &[(String, String)]) -> Option<String> {
    let mut out = text.to_owned();
    for (stand_in, original) in stand_ins.iter().rev() {
        if out.matches(stand_in.as_str()).count() != 1 {
            return None;
        }
        out = out.replacen(stand_in.as_str(), original, 1);
    }
    Some(out)
}

/// `printed` with every word the formatter re-cased, other than a keyword, spelled as in
/// `expected`; `None` when its tokens are not `expected`'s.
fn keep_case(printed: &str, expected: &[Lexeme], dialect: Dialect) -> Option<String> {
    let got = lex(printed, dialect).ok()?;
    if got.len() != expected.len() {
        return None;
    }
    let mut out = String::with_capacity(printed.len());
    let mut at = 0;
    for (new, old) in got.iter().zip(expected) {
        let (new_text, old_text) = (new.text.as_str(), old.text.as_str());
        if new.kind != old.kind {
            return None;
        }
        if new_text == old_text {
            continue;
        }
        let recased = new.kind == Kind::Word && new_text.eq_ignore_ascii_case(old_text);
        if !recased {
            return None;
        }
        if !KEYWORDS.contains(&new_text.to_ascii_uppercase().as_str()) {
            out.push_str(&printed[at..new.start]);
            out.push_str(old_text);
            at = new.end;
        }
    }
    out.push_str(&printed[at..]);
    Some(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Word,
    Number,
    Quoted,
    Comment,
    Symbol,
}

/// One token as preman reads it: what decides what runs, whatever space is around it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Lexeme {
    kind: Kind,
    /// As compared: a line comment loses the space at its end.
    text: String,
    start: usize,
    end: usize,
}

struct Unclosed;

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$' || !c.is_ascii()
}

fn lex(text: &str, dialect: Dialect) -> Result<Vec<Lexeme>, Unclosed> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let c = rest.chars().next().unwrap_or_default();
        if c.is_whitespace() {
            at += c.len_utf8();
            continue;
        }
        let (kind, len) = lex_one(rest, c, dialect)?;
        let raw = &rest[..len];
        let shown = if kind == Kind::Comment && !raw.starts_with("/*") {
            raw.trim_end()
        } else {
            raw
        };
        out.push(Lexeme {
            kind,
            text: shown.to_owned(),
            start: at,
            end: at + len,
        });
        at += len;
    }
    Ok(out)
}

/// The kind and byte length of the token `rest` starts with; `c` is its first character.
fn lex_one(rest: &str, c: char, dialect: Dialect) -> Result<(Kind, usize), Unclosed> {
    let next = rest[c.len_utf8()..].chars().next();
    if rest.starts_with("--") && line_comment_opens(rest, dialect) {
        return Ok((Kind::Comment, rest.find('\n').unwrap_or(rest.len())));
    }
    if c == '#' && dialect == Dialect::Mysql {
        return Ok((Kind::Comment, rest.find('\n').unwrap_or(rest.len())));
    }
    if rest.starts_with("/*") {
        return block_comment(rest, dialect == Dialect::Postgres).map(|len| (Kind::Comment, len));
    }
    if c == '\'' {
        return quoted(rest, '\'', dialect == Dialect::Mysql).map(|len| (Kind::Quoted, len));
    }
    if c == '"' {
        return quoted(rest, '"', dialect == Dialect::Mysql).map(|len| (Kind::Quoted, len));
    }
    if c == '`' {
        return quoted(rest, '`', false).map(|len| (Kind::Quoted, len));
    }
    if c == '[' && dialect == Dialect::Sqlite {
        return rest
            .find(']')
            .map(|end| (Kind::Quoted, end + 1))
            .ok_or(Unclosed);
    }
    if c == '$' && dialect == Dialect::Postgres {
        if next.is_some_and(|n| n.is_ascii_digit()) {
            let len = 1 + rest[1..]
                .find(|n: char| !n.is_ascii_digit())
                .unwrap_or(rest.len() - 1);
            return Ok((Kind::Word, len));
        }
        if let Some(len) = dollar_quote(rest)? {
            return Ok((Kind::Quoted, len));
        }
    }
    if c.is_ascii_digit() || (c == '.' && next.is_some_and(|n| n.is_ascii_digit())) {
        return Ok((Kind::Number, number(rest)));
    }
    if is_word_char(c) {
        let word = rest.find(|n: char| !is_word_char(n)).unwrap_or(rest.len());
        // `E'..'`, `N'..'`, `x'..'`, `_utf8mb4'..'`: a prefix and its string are one token, so
        // a space the formatter put between them reads as a change.
        if rest[word..].starts_with('\'') {
            // Postgres lets `\` escape only in an `E'..'` string.
            let backslash = dialect == Dialect::Mysql
                || (dialect == Dialect::Postgres && rest[..word].eq_ignore_ascii_case("e"));
            let string = quoted(&rest[word..], '\'', backslash)?;
            return Ok((Kind::Quoted, word + string));
        }
        return Ok((Kind::Word, word));
    }
    if c == '@' && next.is_some_and(|n| is_word_char(n) || n == '@') {
        let sigils = rest.find(|n: char| n != '@').unwrap_or(rest.len());
        let word = rest[sigils..]
            .find(|n: char| !is_word_char(n))
            .unwrap_or(rest.len() - sigils);
        return Ok((Kind::Word, sigils + word));
    }
    let operator = OPERATORS
        .iter()
        .find(|operator| rest.starts_with(**operator))
        .map_or(c.len_utf8(), |operator| operator.len());
    Ok((Kind::Symbol, operator))
}

/// MySQL reads `--` as a comment only before a space or a line's end: `1--1` is one minus
/// minus one.
fn line_comment_opens(rest: &str, dialect: Dialect) -> bool {
    dialect != Dialect::Mysql
        || rest[2..]
            .chars()
            .next()
            .is_none_or(|c| c.is_whitespace() || c.is_control())
}

fn block_comment(rest: &str, nests: bool) -> Result<usize, Unclosed> {
    let mut depth = 0usize;
    let mut at = 0;
    while at < rest.len() {
        if rest[at..].starts_with("/*") && (nests || depth == 0) {
            depth += 1;
            at += 2;
        } else if rest[at..].starts_with("*/") {
            depth -= 1;
            at += 2;
            if depth == 0 {
                return Ok(at);
            }
        } else {
            at += rest[at..].chars().next().map_or(1, char::len_utf8);
        }
    }
    Err(Unclosed)
}

/// A run quoted by `quote`, a doubled quote inside it; `backslash` also lets `\` escape.
fn quoted(rest: &str, quote: char, backslash: bool) -> Result<usize, Unclosed> {
    let mut chars = rest.char_indices().skip(1).peekable();
    while let Some((at, c)) = chars.next() {
        if backslash && c == '\\' {
            chars.next();
        } else if c == quote {
            if chars.peek().is_some_and(|(_, n)| *n == quote) {
                chars.next();
            } else {
                return Ok(at + c.len_utf8());
            }
        }
    }
    Err(Unclosed)
}

/// `$tag$ ... $tag$`: `None` when `rest` opens no dollar quote.
fn dollar_quote(rest: &str) -> Result<Option<usize>, Unclosed> {
    let Some(close) = rest[1..].find('$') else {
        return Ok(None);
    };
    let tag = &rest[..close + 2];
    if !tag[1..tag.len() - 1].chars().all(is_word_char) || tag[1..tag.len() - 1].contains('$') {
        return Ok(None);
    }
    rest[tag.len()..]
        .find(tag)
        .map(|end| Some(tag.len() + end + tag.len()))
        .ok_or(Unclosed)
}

fn number(rest: &str) -> usize {
    let bytes = rest.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let b = bytes[at];
        let exponent_sign = (b == b'+' || b == b'-')
            && at > 0
            && matches!(bytes[at - 1], b'e' | b'E')
            && bytes.get(at + 1).is_some_and(u8::is_ascii_digit);
        if b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || exponent_sign {
            at += 1;
        } else {
            break;
        }
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;

    fn formatted(text: &str, dialect: Dialect) -> String {
        format(text, dialect).expect("formatted")
    }

    #[test]
    fn given_a_one_line_select_when_formatted_then_clauses_take_their_own_lines() {
        let out = formatted(
            "select id, total from orders where merchant_id = 7 order by id",
            Dialect::Mysql,
        );
        assert_eq!(
            out,
            "SELECT\n  id,\n  total\nFROM\n  orders\nWHERE\n  merchant_id = 7\nORDER BY\n  id"
        );
        let update = formatted(
            "UPDATE orders SET status = 'cancelled' WHERE status = 'pending'",
            Dialect::Sqlite,
        );
        assert_eq!(
            update,
            "UPDATE\n  orders\nSET\n  status = 'cancelled'\nWHERE\n  status = 'pending'"
        );
    }

    #[test]
    fn given_a_query_with_tokens_when_formatted_then_every_token_comes_back_as_written() {
        let text = "select * from {{table}}_archive where id = {{ orderId }} and note = '{{note}}' and m in ({{$randomInt}})";
        let out = formatted(text, Dialect::Mysql);
        for token in [
            "{{table}}_archive",
            "{{ orderId }}",
            "'{{note}}'",
            "{{$randomInt}}",
        ] {
            assert!(out.contains(token), "{token} in {out}");
        }
        assert!(!out.contains(TOKEN_STAND_IN));
    }

    #[test]
    fn given_a_multiline_comment_when_formatted_then_it_is_unchanged() {
        let comment = "/* why:\n     the merchant\n   asked */";
        let out = formatted(&format!("{comment}\nselect 1 from dual"), Dialect::Mysql);
        assert!(out.contains(comment), "{out}");
    }

    #[test]
    fn given_text_the_formatter_cannot_read_when_formatted_then_it_refuses_and_keeps_the_text() {
        let error = format("select 'open", Dialect::Postgres).expect_err("refused");
        assert_eq!(error.message, REFUSED);
        assert_eq!(error.details, vec![UNCLOSED.to_owned()]);
    }

    #[test]
    fn given_a_formatted_query_when_formatted_again_then_nothing_changes() {
        for text in [
            "select o.id, count(*) as n from orders o left join items i on i.order_id = o.id where o.status = 'paid' group by o.id having count(*) > 1",
            "update orders set status = 'shipped' where id = {{orderId}}",
            "insert into t (a, b) values (1, 'x'), (2, 'y')",
        ] {
            let once = formatted(text, Dialect::Mysql);
            assert_eq!(formatted(&once, Dialect::Mysql), once);
        }
    }

    #[test]
    fn given_names_the_formatter_capitalises_when_formatted_then_they_keep_their_case() {
        let out = formatted(
            "select status, user, `key` from accounts where date > now()",
            Dialect::Mysql,
        );
        assert!(out.contains("status"), "{out}");
        assert!(out.contains("user"), "{out}");
        assert!(out.contains("date"), "{out}");
        assert!(out.contains("now()"), "{out}");
        assert!(out.starts_with("SELECT"), "{out}");
    }

    #[test]
    fn given_dialect_quotes_and_comments_when_formatted_then_they_survive() {
        let postgres = formatted(
            "select $$it's$$, e'a\\'b', x::int, $1 from t -- tail\n where y @> '{1}'",
            Dialect::Postgres,
        );
        for piece in ["$$it's$$", "e'a\\'b'", "$1", "-- tail", "@>"] {
            assert!(postgres.contains(piece), "{piece} in {postgres}");
        }
        let mysql = formatted(
            "select `a b`, \"x\\\"y\", 0x1F from t # why\nwhere 1--1",
            Dialect::Mysql,
        );
        for piece in ["`a b`", "\"x\\\"y\"", "# why", "0x1F"] {
            assert!(mysql.contains(piece), "{piece} in {mysql}");
        }
    }

    #[test]
    fn given_text_ending_in_a_newline_when_formatted_then_it_still_does() {
        assert!(formatted("select 1\n", Dialect::Sqlite).ends_with('\n'));
        assert_eq!(formatted("  \n", Dialect::Sqlite), "  \n");
    }

    #[test]
    fn given_a_printed_text_whose_tokens_differ_when_kept_then_it_is_refused() {
        let expected = lex("a <= b", Dialect::Mysql).ok().expect("lexed");
        assert_eq!(keep_case("a < = b", &expected, Dialect::Mysql), None);
        assert_eq!(
            keep_case("a<=b", &expected, Dialect::Mysql).as_deref(),
            Some("a<=b")
        );
    }
}
