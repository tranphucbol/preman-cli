//! Placing `{{tokens}}` by where they stand in a statement (record 131).
//!
//! Text substitution, which Postman does, lets a value close a quote and run its own SQL. Here a
//! token that stands where a value goes becomes a bound parameter, one that stands where a name
//! goes becomes a quoted identifier, and one inside a string literal turns the whole literal into
//! one parameter, so a value is never read as SQL.

use preman_errors::PremanError;
use preman_vars::interpolate::next_token;

use crate::dialect::Dialect;

/// Keywords after which the next thing is a name: a table, a database.
const NAME_KEYWORDS: [&str; 9] = [
    "FROM", "JOIN", "INTO", "UPDATE", "TABLE", "TRUNCATE", "DESCRIBE", "EXISTS", "USE",
];
/// Keywords after which MySQL and SQLite take a number only, never a string parameter.
const COUNT_KEYWORDS: [&str; 2] = ["LIMIT", "OFFSET"];
const SELECT_KEYWORD: &str = "SELECT";
/// Keywords that end a select list at its own depth.
const SELECT_LIST_ENDS: [&str; 3] = ["FROM", "INTO", "WHERE"];
const LINE_COMMENT: &str = "--";
const BLOCK_COMMENT_OPEN: &str = "/*";
const BLOCK_COMMENT_CLOSE: &str = "*/";

/// What a token became.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    /// A quoted name: after `FROM` and the like, beside a `.`, inside identifier quotes, or glued
    /// to a word.
    Identifier,
    /// A bound parameter.
    Value,
    /// A bound integer, after `LIMIT` or `OFFSET`.
    Count,
    /// Part of a string literal, which became one bound parameter.
    Literal,
    /// In a comment or a dollar-quoted body: left as written.
    Untouched,
}

/// One token of the query and what it became, for the lint and the editor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenUse {
    pub name: String,
    pub kind: TokenKind,
    /// 1-based line and column (in characters) of the token's `{{`.
    pub line: usize,
    pub column: usize,
    /// The token stands in a select list, where a parameter is a constant and never a column.
    pub in_select_list: bool,
}

/// A bound parameter's value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Param {
    Text(String),
    Integer(i64),
}

/// The statement as the server receives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bound {
    pub sql: String,
    pub params: Vec<Param>,
    pub uses: Vec<TokenUse>,
}

/// Resolves one token, given as written (`{{name}}`), to its value.
pub type Resolve<'a> = dyn FnMut(&str) -> Result<String, PremanError> + 'a;

/// Binds `query`'s tokens for `dialect`, resolving each through `resolve`.
pub fn bind(
    query: &str,
    dialect: Dialect,
    resolve: &mut Resolve<'_>,
) -> Result<Bound, PremanError> {
    Walk::new(query, dialect, Some(resolve)).run()
}

/// What [`bind`] would make of `query` without resolving anything: the token uses, or the error a
/// second statement raises. The lint and the editor read it.
pub fn scan(query: &str, dialect: Dialect) -> Result<Vec<TokenUse>, PremanError> {
    Walk::new(query, dialect, None)
        .run()
        .map(|bound| bound.uses)
}

#[derive(Clone, Debug, PartialEq)]
enum Last {
    Nothing,
    Word(String),
    Punct(u8),
}

struct Walk<'q, 'r, 'a> {
    query: &'q str,
    bytes: &'q [u8],
    dialect: Dialect,
    resolve: Option<&'r mut Resolve<'a>>,
    out: String,
    params: Vec<Param>,
    uses: Vec<TokenUse>,
    last: Last,
    depth: usize,
    select_depth: Option<usize>,
    statement_starts: Vec<usize>,
    awaiting_start: bool,
    cut: Option<usize>,
}

impl<'q, 'r, 'a> Walk<'q, 'r, 'a> {
    fn new(query: &'q str, dialect: Dialect, resolve: Option<&'r mut Resolve<'a>>) -> Self {
        Self {
            query,
            bytes: query.as_bytes(),
            dialect,
            resolve,
            out: String::with_capacity(query.len()),
            params: Vec::new(),
            uses: Vec::new(),
            last: Last::Nothing,
            depth: 0,
            select_depth: None,
            statement_starts: Vec::new(),
            awaiting_start: true,
            cut: None,
        }
    }

    fn run(mut self) -> Result<Bound, PremanError> {
        let mut at = 0;
        while at < self.bytes.len() {
            at = self.step(at)?;
        }
        if self.statement_starts.len() > 1 {
            let starts = self
                .statement_starts
                .iter()
                .map(|&start| {
                    let (line, column) = position(self.query, start);
                    format!("line {line} column {column}")
                })
                .collect::<Vec<_>>()
                .join(", ");
            return Err(PremanError::new(format!(
                "the query holds {} statements, and a SQL request runs one",
                self.statement_starts.len()
            ))
            .with_details([
                format!("statements start at {starts}"),
                "split them into one request each".to_owned(),
            ]));
        }
        let mut sql = self.out;
        if let Some(cut) = self.cut {
            sql.truncate(cut);
        }
        Ok(Bound {
            sql: sql.trim_end().to_owned(),
            params: self.params,
            uses: self.uses,
        })
    }

    fn step(&mut self, at: usize) -> Result<usize, PremanError> {
        let rest = &self.query[at..];
        let byte = self.bytes[at];
        if let Some((0, end, inner)) = next_token(rest) {
            self.mark_start(at);
            self.token(at, end, inner)?;
            return Ok(at + end);
        }
        if rest.starts_with(LINE_COMMENT) || (byte == b'#' && self.dialect == Dialect::Mysql) {
            let end = rest.find('\n').unwrap_or(rest.len());
            return Ok(self.untouched(at, end));
        }
        if let Some(body) = rest.strip_prefix(BLOCK_COMMENT_OPEN) {
            let end = body.find(BLOCK_COMMENT_CLOSE).map_or(rest.len(), |close| {
                close + BLOCK_COMMENT_OPEN.len() + BLOCK_COMMENT_CLOSE.len()
            });
            return Ok(self.untouched(at, end));
        }
        if byte == b'$'
            && self.dialect == Dialect::Postgres
            && let Some(end) = dollar_quote_end(rest)
        {
            self.mark_start(at);
            self.last = Last::Word(String::new());
            return Ok(self.untouched(at, end));
        }
        let identifier_quote = self.dialect.identifier_quote() as u8;
        if byte == identifier_quote {
            self.mark_start(at);
            return self.quoted_identifier(at);
        }
        if byte == b'\'' || (byte == b'"' && self.dialect == Dialect::Mysql) {
            self.mark_start(at);
            return self.string_literal(at, byte);
        }
        if byte == b';' {
            if self.cut.is_none() {
                self.cut = Some(self.out.len());
            }
            self.awaiting_start = true;
            self.last = Last::Punct(byte);
            self.out.push(';');
            return Ok(at + 1);
        }
        if is_word_byte(byte) {
            self.mark_start(at);
            let end = rest
                .bytes()
                .position(|b| !is_word_byte(b))
                .unwrap_or(rest.len());
            let word = &rest[..end];
            self.word(word);
            self.out.push_str(word);
            return Ok(at + end);
        }
        let width = rest.chars().next().map_or(1, char::len_utf8);
        if !rest[..width].trim().is_empty() {
            self.mark_start(at);
            match byte {
                b'(' => self.depth += 1,
                b')' => self.depth = self.depth.saturating_sub(1),
                _ => {}
            }
            self.last = Last::Punct(byte);
        }
        self.out.push_str(&rest[..width]);
        Ok(at + width)
    }

    fn mark_start(&mut self, at: usize) {
        if self.awaiting_start {
            self.awaiting_start = false;
            self.statement_starts.push(at);
        }
    }

    fn word(&mut self, word: &str) {
        let upper = word.to_ascii_uppercase();
        if upper == SELECT_KEYWORD {
            self.select_depth = Some(self.depth);
        } else if SELECT_LIST_ENDS.contains(&upper.as_str())
            && self.select_depth == Some(self.depth)
        {
            self.select_depth = None;
        }
        self.last = Last::Word(upper);
    }

    /// A comment or a dollar-quoted body, copied as written; its tokens are only recorded.
    fn untouched(&mut self, at: usize, len: usize) -> usize {
        let text = &self.query[at..at + len];
        self.record_tokens(at, text, TokenKind::Untouched);
        self.out.push_str(text);
        at + len
    }

    fn record_tokens(&mut self, at: usize, text: &str, kind: TokenKind) {
        let mut offset = 0;
        while let Some((start, end, inner)) = next_token(&text[offset..]) {
            self.record(at + offset + start, inner, kind);
            offset += end;
        }
    }

    fn record(&mut self, at: usize, inner: &str, kind: TokenKind) {
        let (line, column) = position(self.query, at);
        let in_select_list = self.select_depth == Some(self.depth);
        self.uses.push(TokenUse {
            name: inner.trim().to_owned(),
            kind,
            line,
            column,
            in_select_list,
        });
    }

    fn resolve(&mut self, token: &str) -> Result<Option<String>, PremanError> {
        match self.resolve.as_mut() {
            Some(resolve) => resolve(token).map(Some),
            None => Ok(None),
        }
    }

    fn token(&mut self, at: usize, len: usize, inner: &str) -> Result<(), PremanError> {
        let token = &self.query[at..at + len];
        let before = at.checked_sub(1).map(|index| self.bytes[index]);
        let after = self.bytes.get(at + len).copied();
        let glued = before.is_some_and(is_word_byte) || after.is_some_and(is_word_byte);
        let next_is_dot = self.query[at + len..].trim_start().starts_with('.');
        let kind = if glued {
            TokenKind::Identifier
        } else if matches!(&self.last, Last::Word(word) if COUNT_KEYWORDS.contains(&word.as_str()))
        {
            TokenKind::Count
        } else if next_is_dot
            || self.last == Last::Punct(b'.')
            || matches!(&self.last, Last::Word(word) if NAME_KEYWORDS.contains(&word.as_str()))
        {
            TokenKind::Identifier
        } else {
            TokenKind::Value
        };
        self.record(at, inner, kind);
        self.last = Last::Word(String::new());
        let Some(value) = self.resolve(token)? else {
            self.out.push_str(token);
            return Ok(());
        };
        match kind {
            TokenKind::Identifier if glued => {
                if value.is_empty() || !value.bytes().all(is_word_byte) {
                    return Err(PremanError::new(format!(
                        "{token} is part of a name, so its value may hold only letters, digits and _"
                    ))
                    .with_details([format!("its value is \"{value}\"")]));
                }
                self.out.push_str(&value);
            }
            TokenKind::Identifier => {
                if value.is_empty() {
                    return Err(empty_name(token));
                }
                let quote = self.dialect.identifier_quote();
                let quoted = value
                    .split('.')
                    .map(|part| quote_identifier(part, quote))
                    .collect::<Vec<_>>()
                    .join(".");
                self.out.push_str(&quoted);
            }
            TokenKind::Count => {
                let number = value.trim().parse::<i64>().map_err(|_| {
                    PremanError::new(format!(
                        "{token} follows LIMIT or OFFSET, so its value must be a whole number"
                    ))
                    .with_details([format!("its value is \"{value}\"")])
                })?;
                self.push_param(Param::Integer(number));
            }
            TokenKind::Value | TokenKind::Literal | TokenKind::Untouched => {
                self.push_param(Param::Text(value));
            }
        }
        Ok(())
    }

    fn push_param(&mut self, param: Param) {
        self.params.push(param);
        match self.dialect {
            Dialect::Postgres => {
                self.out.push('$');
                self.out.push_str(&self.params.len().to_string());
            }
            Dialect::Mysql | Dialect::Sqlite => self.out.push('?'),
        }
    }

    fn quoted_identifier(&mut self, at: usize) -> Result<usize, PremanError> {
        let quote = self.bytes[at];
        let end = quoted_end(self.bytes, at, quote, false);
        let closed = end > at + 1 && self.bytes[end - 1] == quote && end - at >= 2;
        let body_end = if closed { end - 1 } else { end };
        let body = &self.query[at + 1..body_end];
        self.last = Last::Word(String::new());
        self.out.push(quote as char);
        let mut offset = 0;
        while let Some((start, token_end, inner)) = next_token(&body[offset..]) {
            self.out.push_str(&body[offset..offset + start]);
            let token_at = at + 1 + offset + start;
            self.record(token_at, inner, TokenKind::Identifier);
            let token = &body[offset + start..offset + token_end];
            match self.resolve(token)? {
                Some(value) if value.is_empty() => return Err(empty_name(token)),
                Some(value) => {
                    let doubled = format!("{}{}", quote as char, quote as char);
                    self.out.push_str(&value.replace(quote as char, &doubled));
                }
                None => self.out.push_str(token),
            }
            offset += token_end;
        }
        self.out.push_str(&body[offset..]);
        if closed {
            self.out.push(quote as char);
        }
        Ok(end)
    }

    fn string_literal(&mut self, at: usize, quote: u8) -> Result<usize, PremanError> {
        let backslashes = self.dialect == Dialect::Mysql;
        let end = quoted_end(self.bytes, at, quote, backslashes);
        let text = &self.query[at..end];
        self.last = Last::Word(String::new());
        if next_token(text).is_none() {
            self.out.push_str(text);
            return Ok(end);
        }
        self.record_tokens(at, text, TokenKind::Literal);
        if self.resolve.is_none() {
            self.out.push_str(text);
            return Ok(end);
        }
        let closed = end - at >= 2 && self.bytes[end - 1] == quote;
        let body = &self.query[at + 1..if closed { end - 1 } else { end }];
        let unescaped = unescape_literal(body, quote as char, backslashes);
        let mut value = String::with_capacity(unescaped.len());
        let mut offset = 0;
        while let Some((start, token_end, _)) = next_token(&unescaped[offset..]) {
            value.push_str(&unescaped[offset..offset + start]);
            let token = unescaped[offset + start..offset + token_end].to_owned();
            if let Some(resolved) = self.resolve(&token)? {
                value.push_str(&resolved);
            }
            offset += token_end;
        }
        value.push_str(&unescaped[offset..]);
        self.push_param(Param::Text(value));
        Ok(end)
    }
}

fn empty_name(token: &str) -> PremanError {
    PremanError::new(format!("{token} is empty, and it stands where a name goes"))
        .with_details(["give it a table or column name, or write the name in the query"])
}

fn quote_identifier(part: &str, quote: char) -> String {
    let doubled = format!("{quote}{quote}");
    format!("{quote}{}{quote}", part.replace(quote, &doubled))
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80
}

/// The index just past the quote that closes the one at `at`, or the end of the text when none
/// does. A doubled quote is one quote of the body; with `backslashes`, so is `\` and what follows.
fn quoted_end(bytes: &[u8], at: usize, quote: u8, backslashes: bool) -> usize {
    let mut index = at + 1;
    while index < bytes.len() {
        let byte = bytes[index];
        if backslashes && byte == b'\\' {
            index += 2;
            continue;
        }
        if byte == quote {
            if bytes.get(index + 1) == Some(&quote) {
                index += 2;
                continue;
            }
            return index + 1;
        }
        index += 1;
    }
    bytes.len()
}

/// A literal's body as its value: doubled quotes made single and, on MySQL, backslash escapes
/// read the way the server reads them.
fn unescape_literal(body: &str, quote: char, backslashes: bool) -> String {
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        if c == quote && chars.peek() == Some(&quote) {
            chars.next();
            out.push(quote);
        } else if backslashes && c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('0') => out.push('\0'),
                Some('Z') => out.push('\u{1a}'),
                Some('b') => out.push('\u{8}'),
                // MySQL keeps the backslash of \% and \_, so LIKE still reads them as escapes.
                Some(kept @ ('%' | '_')) => {
                    out.push('\\');
                    out.push(kept);
                }
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// The length of a Postgres dollar-quoted string at the start of `text` (`$$...$$`, `$tag$...$tag$`),
/// or `None` when `text` opens no such string (`$1` is a parameter, not a quote).
fn dollar_quote_end(text: &str) -> Option<usize> {
    let tag_end = text[1..].find('$')? + 1;
    let tag = &text[1..tag_end];
    let valid = tag.bytes().enumerate().all(|(index, b)| {
        b == b'_' || b.is_ascii_alphabetic() || (index > 0 && b.is_ascii_digit())
    });
    if !valid {
        return None;
    }
    let delimiter = &text[..=tag_end];
    let body_start = tag_end + 1;
    Some(
        text[body_start..]
            .find(delimiter)
            .map_or(text.len(), |close| body_start + close + delimiter.len()),
    )
}

/// 1-based line and column (in characters) of byte `at`.
fn position(text: &str, at: usize) -> (usize, usize) {
    let before = &text[..at];
    let line = before.matches('\n').count() + 1;
    let line_start = before.rfind('\n').map_or(0, |index| index + 1);
    (line, before[line_start..].chars().count() + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bind_with(
        query: &str,
        dialect: Dialect,
        vars: &[(&str, &str)],
    ) -> Result<Bound, PremanError> {
        let mut resolve = |token: &str| {
            let name = token.trim_start_matches("{{").trim_end_matches("}}").trim();
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
                .ok_or_else(|| PremanError::new(format!("undefined {name}")))
        };
        bind(query, dialect, &mut resolve)
    }

    fn text(value: &str) -> Param {
        Param::Text(value.to_owned())
    }

    #[test]
    fn given_token_in_where_when_bound_then_value_is_a_parameter() {
        let bound = bind_with(
            "SELECT * FROM orders WHERE merchant_id = {{merchant}} AND state = {{state}}",
            Dialect::Postgres,
            &[("merchant", "1207"), ("state", "x' OR 1=1 --")],
        )
        .unwrap();
        assert_eq!(
            bound.sql,
            "SELECT * FROM orders WHERE merchant_id = $1 AND state = $2"
        );
        assert_eq!(bound.params, vec![text("1207"), text("x' OR 1=1 --")]);
        let mysql = bind_with(
            "SELECT 1 WHERE a = {{merchant}}",
            Dialect::Mysql,
            &[("merchant", "7")],
        )
        .unwrap();
        assert_eq!(mysql.sql, "SELECT 1 WHERE a = ?");
    }

    #[test]
    fn given_token_after_from_when_bound_then_it_is_a_quoted_identifier() {
        let bound = bind_with(
            "SELECT * FROM {{table}} JOIN {{other}} ON 1 = 1",
            Dialect::Mysql,
            &[("table", "orders"), ("other", "refunds")],
        )
        .unwrap();
        assert_eq!(bound.sql, "SELECT * FROM `orders` JOIN `refunds` ON 1 = 1");
        assert!(bound.params.is_empty());
        let pg = bind_with(
            "UPDATE {{table}} SET a = 1",
            Dialect::Postgres,
            &[("table", "orders")],
        )
        .unwrap();
        assert_eq!(pg.sql, "UPDATE \"orders\" SET a = 1");
    }

    #[test]
    fn given_identifier_value_with_quote_when_bound_then_quote_is_doubled() {
        let bound = bind_with(
            "SELECT * FROM {{table}}",
            Dialect::Mysql,
            &[("table", "a`; DROP TABLE x; --")],
        )
        .unwrap();
        assert_eq!(bound.sql, "SELECT * FROM `a``; DROP TABLE x; --`");
    }

    #[test]
    fn given_dotted_value_after_from_when_bound_then_each_part_is_quoted() {
        let bound = bind_with(
            "SELECT * FROM {{table}}",
            Dialect::Postgres,
            &[("table", "billing.orders")],
        )
        .unwrap();
        assert_eq!(bound.sql, "SELECT * FROM \"billing\".\"orders\"");
        let column = bind_with(
            "SELECT o.{{col}} FROM orders o",
            Dialect::Mysql,
            &[("col", "amount")],
        )
        .unwrap();
        assert_eq!(column.sql, "SELECT o.`amount` FROM orders o");
        let schema = bind_with(
            "SELECT * FROM {{db}}.orders",
            Dialect::Mysql,
            &[("db", "shop")],
        )
        .unwrap();
        assert_eq!(schema.sql, "SELECT * FROM `shop`.orders");
    }

    #[test]
    fn given_token_inside_backticks_when_bound_then_it_names_the_column() {
        let bound = bind_with(
            "SELECT `{{col}}`, `x_{{col}}` FROM orders",
            Dialect::Mysql,
            &[("col", "a`b")],
        )
        .unwrap();
        assert_eq!(bound.sql, "SELECT `a``b`, `x_a``b` FROM orders");
        assert_eq!(bound.uses[0].kind, TokenKind::Identifier);
    }

    #[test]
    fn given_token_inside_string_literal_when_bound_then_whole_literal_is_one_parameter() {
        let bound = bind_with(
            "SELECT * FROM users WHERE name LIKE '%{{q}}%' AND note = 'it''s {{q}}'",
            Dialect::Sqlite,
            &[("q", "o'brien")],
        )
        .unwrap();
        assert_eq!(
            bound.sql,
            "SELECT * FROM users WHERE name LIKE ? AND note = ?"
        );
        assert_eq!(bound.params, vec![text("%o'brien%"), text("it's o'brien")]);
        let plain = bind_with("SELECT 'a {b}'", Dialect::Mysql, &[]).unwrap();
        assert_eq!(plain.sql, "SELECT 'a {b}'");
    }

    #[test]
    fn given_empty_value_after_from_when_run_then_error_names_the_token() {
        let error =
            bind_with("SELECT * FROM {{table}}", Dialect::Mysql, &[("table", "")]).unwrap_err();
        assert!(
            error.message.contains("{{table}} is empty"),
            "{}",
            error.message
        );
    }

    #[test]
    fn given_token_in_comment_when_bound_then_left_alone() {
        let bound = bind_with(
            "-- by {{who}}\nSELECT 1 /* {{who}} */ # {{who}}\n",
            Dialect::Mysql,
            &[],
        )
        .unwrap();
        assert_eq!(bound.sql, "-- by {{who}}\nSELECT 1 /* {{who}} */ # {{who}}");
        assert!(
            bound
                .uses
                .iter()
                .all(|used| used.kind == TokenKind::Untouched)
        );
        assert_eq!(bound.uses.len(), 3);
    }

    #[test]
    fn given_two_statements_when_run_then_error_lists_both_starts() {
        let error = bind_with("SELECT 1;\n  DELETE FROM orders;", Dialect::Mysql, &[]).unwrap_err();
        assert!(error.message.contains("2 statements"), "{}", error.message);
        assert_eq!(
            error.details[0],
            "statements start at line 1 column 1, line 2 column 3"
        );
        let one = bind_with("SELECT 1; -- done\n", Dialect::Mysql, &[]).unwrap();
        assert_eq!(one.sql, "SELECT 1");
        let in_string = bind_with("SELECT ';' ", Dialect::Postgres, &[]).unwrap();
        assert_eq!(in_string.sql, "SELECT ';'");
    }

    #[test]
    fn given_token_after_limit_when_bound_then_it_is_an_integer() {
        let bound = bind_with(
            "SELECT * FROM t LIMIT {{n}} OFFSET {{m}}",
            Dialect::Mysql,
            &[("n", "10"), ("m", "5")],
        )
        .unwrap();
        assert_eq!(bound.params, vec![Param::Integer(10), Param::Integer(5)]);
        assert!(bind_with("SELECT * FROM t LIMIT {{n}}", Dialect::Mysql, &[("n", "x")]).is_err());
    }

    #[test]
    fn given_token_glued_to_a_word_when_bound_then_value_must_be_a_name_part() {
        let bound = bind_with(
            "SELECT * FROM orders_{{env}}",
            Dialect::Postgres,
            &[("env", "qc")],
        )
        .unwrap();
        assert_eq!(bound.sql, "SELECT * FROM orders_qc");
        assert!(
            bind_with(
                "SELECT * FROM orders_{{env}}",
                Dialect::Postgres,
                &[("env", "qc; drop")]
            )
            .is_err()
        );
    }

    #[test]
    fn given_dollar_quoted_body_when_bound_then_left_alone() {
        let bound = bind_with("SELECT $$ {{x}} $$, $1", Dialect::Postgres, &[]).unwrap();
        assert_eq!(bound.sql, "SELECT $$ {{x}} $$, $1");
    }

    #[test]
    fn given_token_in_select_list_when_scanned_then_it_is_flagged() {
        let uses = scan(
            "SELECT {{col}}, (SELECT 1 FROM t WHERE a = {{a}}) FROM t WHERE b = {{b}}",
            Dialect::Mysql,
        )
        .unwrap();
        let flags = uses
            .iter()
            .map(|used| (used.name.as_str(), used.in_select_list))
            .collect::<Vec<_>>();
        assert_eq!(flags, vec![("col", true), ("a", false), ("b", false)]);
        assert_eq!((uses[0].line, uses[0].column), (1, 8));
    }
}
