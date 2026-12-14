//! What the runner will refuse in a body or a script, judged before it runs: one checker that
//! `preman lint` and the desktop editors share, so an underline and a lint finding cannot disagree
//! (record 123).
//!
//! Each kind is judged by the runner's own parser, called rather than restated (record 057).
//! `{{tokens}}` are masked, never resolved, and an error inside or right after a masked token is
//! dropped: a false error on a body that runs fine costs more than a real one missed.

use std::ops::Range;

use preman_json::utf16;
use preman_json::{TextPosition, mask_templates, position_at};
use preman_protobuf::json::ParseError;
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};

use crate::lint::{LintSeverity, rules};

/// The four texts the runner parses before it sends anything. A raw body of another type and a
/// urlencoded text body are sent as written, so nothing judges them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextKind {
    GrpcMessage,
    GraphqlVariables,
    HttpJsonBody,
    Script,
}

/// One thing wrong with a text, where it is. `message` is said without the place, because each
/// front end says the place its own way; `line` and `column` are 1-based, the column and
/// `from..to` in UTF-16 code units as an editor counts them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TextFinding {
    pub rule: &'static str,
    pub severity: LintSeverity,
    pub message: String,
    pub remedy: String,
    pub line: u32,
    pub column: u32,
    pub from: usize,
    pub to: usize,
}

const JSON_REMEDY: &str = "fix the JSON; the request fails before it is sent";
const BODY_JSON_REMEDY: &str =
    "fix the JSON, or set body.type: text if the server expects something else";
const COMMENT_REMEDY: &str =
    "remove it; only gRPC messages and GraphQL variables may carry comments";
const SCRIPT_REMEDY: &str = "fix the script; the request fails when it reaches this script";
const NOT_JSON: &str = "is not valid JSON";
const HAS_COMMENT: &str = "has a comment";
const DOES_NOT_PARSE: &str = "does not parse";
const COMMENT_WIRE: &str = "a json body is sent as written, so the server receives it";
/// Where the subject of a finding goes when the editor says it: the editor knows its own field.
const EDITOR_SUBJECT: &str = "this";
/// The tails V8's and serde's messages add to say the place, which a finding says itself.
const POSITION_TAILS: [&str; 5] = [
    " in JSON at position ",
    " at position ",
    " at line ",
    ", \"",
    ", ...\"",
];

/// What `check_text` found, before a front end words it.
struct Problem {
    rule: &'static str,
    severity: LintSeverity,
    /// `is not valid JSON`, `has a comment`, `does not parse`.
    verdict: &'static str,
    /// After the place: the parser's reason, or how many more comments.
    detail: String,
    remedy: &'static str,
    at: TextPosition,
}

impl Problem {
    fn sentence(&self, subject: &str, place: bool) -> String {
        let verdict = self.verdict;
        let detail = &self.detail;
        if place {
            let TextPosition { line, column, .. } = self.at;
            format!("{subject} {verdict} at line {line}, column {column}{detail}")
        } else {
            format!("{subject} {verdict}{detail}")
        }
    }

    fn finding(&self, message: String) -> TextFinding {
        TextFinding {
            rule: self.rule,
            severity: self.severity,
            message,
            remedy: self.remedy.to_owned(),
            line: self.at.line,
            column: self.at.column,
            from: self.at.from,
            to: self.at.to,
        }
    }
}

/// Everything the runner would refuse in `text`, at most one finding per rule (JSON parsers and
/// QuickJS stop at the first error). Each message leaves out the place, which the finding carries.
pub fn check_text(kind: TextKind, text: &str) -> Vec<TextFinding> {
    problems(kind, text)
        .iter()
        .map(|problem| problem.finding(capitalized(&problem.sentence(EDITOR_SUBJECT, false))))
        .collect()
}

/// [`check_text`] for lint: each message names `field` and the place, as the CLI prints it.
pub(crate) fn check_field(kind: TextKind, text: &str, field: &str) -> Vec<TextFinding> {
    problems(kind, text)
        .iter()
        .map(|problem| problem.finding(problem.sentence(field, true)))
        .collect()
}

fn problems(kind: TextKind, text: &str) -> Vec<Problem> {
    match kind {
        TextKind::GrpcMessage => grpc_message(text).into_iter().collect(),
        TextKind::GraphqlVariables => graphql_variables(text).into_iter().collect(),
        TextKind::HttpJsonBody => http_json_body(text),
        TextKind::Script => script(text).into_iter().collect(),
    }
}

/// `parse_message_body`'s judgement, on the text with its tokens masked.
fn grpc_message(text: &str) -> Option<Problem> {
    let masked = mask_templates(text);
    let ParseError { message, position } =
        preman_grpc::message::parse_message_json(&masked.text).err()?;
    json_problem(
        text,
        &masked.tokens,
        position,
        &message,
        rules::MESSAGE_JSON_INVALID,
        LintSeverity::Error,
        JSON_REMEDY,
    )
}

/// `graphql_variables`' judgement. The runner fails on an empty source too, so this does.
fn graphql_variables(text: &str) -> Option<Problem> {
    let masked = mask_templates(text);
    let error = preman_http::body::parse_graphql_variables(&masked.text).err()?;
    let offset = serde_offset(&masked.text, &error);
    json_problem(
        text,
        &masked.tokens,
        offset,
        &error.to_string(),
        rules::BODY_GRAPHQL_VARIABLES_INVALID,
        LintSeverity::Error,
        JSON_REMEDY,
    )
}

/// A json body is sent byte for byte, comments included, so a comment is its own finding and the
/// rest is judged with the comments masked, to say each thing once. Nothing to send is nothing
/// to judge.
fn http_json_body(text: &str) -> Vec<Problem> {
    let mut found = Vec::new();
    if is_blank(text) {
        return found;
    }
    let masked = mask_templates(text);
    let comments: Vec<Range<usize>> = preman_json::comment_spans(&masked.text)
        .into_iter()
        .filter(|span| !inside_token(&masked.tokens, span.start))
        .collect();
    if let Some(first) = comments.first() {
        let more = comments.len() - 1;
        let detail = if more == 0 {
            format!("; {COMMENT_WIRE}")
        } else {
            format!(", and {more} more; {COMMENT_WIRE}")
        };
        found.push(Problem {
            rule: rules::BODY_JSON_COMMENT,
            severity: LintSeverity::Warning,
            verdict: HAS_COMMENT,
            detail,
            remedy: COMMENT_REMEDY,
            at: position_at(text, first.start),
        });
    }
    // INFALLIBLE: mask_comments returns Err only for arguments the bridge could not read.
    let uncommented = preman_json::mask_comments(masked.text).unwrap_or_default();
    if is_blank(&uncommented) {
        return found;
    }
    if let Err(error) = serde_json::from_str::<IgnoredAny>(&uncommented) {
        let offset = serde_offset(&uncommented, &error);
        found.extend(json_problem(
            text,
            &masked.tokens,
            offset,
            &error.to_string(),
            rules::BODY_JSON_INVALID,
            LintSeverity::Warning,
            BODY_JSON_REMEDY,
        ));
    }
    found
}

/// The sandbox skips a script with no code, so this does.
fn script(text: &str) -> Option<Problem> {
    if is_blank(text) {
        return None;
    }
    let error = preman_scripts::expression::check_request_script(text).err()?;
    // QuickJS counts columns in UTF-8 bytes, as serde does.
    let offset = preman_json::position::offset_of_byte_column(text, error.line, error.column);
    Some(Problem {
        rule: rules::SCRIPT_SYNTAX,
        severity: LintSeverity::Error,
        verdict: DOES_NOT_PARSE,
        detail: format!(": {}", error.message),
        remedy: SCRIPT_REMEDY,
        at: position_at(text, offset),
    })
}

fn json_problem(
    text: &str,
    tokens: &[Range<usize>],
    offset: usize,
    message: &str,
    rule: &'static str,
    severity: LintSeverity,
    remedy: &'static str,
) -> Option<Problem> {
    if inside_token(tokens, offset) {
        return None;
    }
    Some(Problem {
        rule,
        severity,
        verdict: NOT_JSON,
        detail: format!(": {}", reason(message)),
        remedy,
        at: position_at(text, offset),
    })
}

/// Inside a masked token or right after one, where the mask may be the cause.
fn inside_token(tokens: &[Range<usize>], offset: usize) -> bool {
    tokens
        .iter()
        .any(|token| (token.start..=token.end).contains(&offset))
}

/// serde counts lines and byte columns on the text it read.
fn serde_offset(read: &str, error: &serde_json::Error) -> usize {
    let line = u32::try_from(error.line()).unwrap_or(u32::MAX);
    let column = u32::try_from(error.column()).unwrap_or(u32::MAX);
    preman_json::position::offset_of_byte_column(read, line, column)
}

/// A parser's message without the place it names and with a lower-case start, to follow a colon.
fn reason(message: &str) -> String {
    let cut = POSITION_TAILS
        .iter()
        .filter_map(|tail| message.find(tail))
        .min()
        .unwrap_or(message.len());
    let reason = &message[..cut];
    let mut chars = reason.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn capitalized(sentence: &str) -> String {
    let mut chars = sentence.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// JavaScript's `trim`, which is what the runner asks of a body or a script.
fn is_blank(text: &str) -> bool {
    utf16::units(preman_http::headers::js_trim(text)).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn only(kind: TextKind, text: &str) -> TextFinding {
        let mut found = check_text(kind, text);
        assert_eq!(found.len(), 1, "{found:?}");
        found.remove(0)
    }

    #[test]
    fn given_a_missing_comma_in_a_message_when_checked_then_the_place_is_the_next_key() {
        let finding = only(TextKind::GrpcMessage, "{\n  \"a\": 1\n  \"b\": 2\n}");
        assert_eq!(finding.rule, rules::MESSAGE_JSON_INVALID);
        assert_eq!(finding.severity, LintSeverity::Error);
        assert_eq!(
            (finding.line, finding.column, finding.from, finding.to),
            (3, 3, 13, 14)
        );
        assert_eq!(
            finding.message,
            "This is not valid JSON: expected ',' or '}' after property value"
        );
    }

    #[test]
    fn given_a_message_with_comments_and_tokens_when_checked_then_nothing() {
        let text = "{\n  // who\n  \"id\": {{id}},\n  \"n\": -{{n}},\n  \"s\": \"{{s}}\"\n}";
        assert_eq!(check_text(TextKind::GrpcMessage, text), Vec::new());
    }

    #[test]
    fn given_an_empty_message_when_checked_then_nothing_as_the_runner_sends_braces() {
        assert_eq!(check_text(TextKind::GrpcMessage, "  \n"), Vec::new());
        assert_eq!(check_text(TextKind::GrpcMessage, "// only\n"), Vec::new());
    }

    #[test]
    fn given_graphql_variables_with_a_trailing_comma_when_checked_then_an_error_on_its_line() {
        let finding = only(TextKind::GraphqlVariables, "{\n  \"a\": \"é\",\n}");
        assert_eq!(finding.rule, rules::BODY_GRAPHQL_VARIABLES_INVALID);
        assert_eq!(finding.line, 3);
        assert_eq!(finding.message, "This is not valid JSON: trailing comma");
    }

    #[test]
    fn given_empty_graphql_variables_when_checked_then_an_error_as_the_runner_fails() {
        let finding = only(TextKind::GraphqlVariables, "");
        assert_eq!(finding.rule, rules::BODY_GRAPHQL_VARIABLES_INVALID);
        assert_eq!((finding.from, finding.to), (0, 0));
    }

    #[test]
    fn given_a_json_body_with_two_comments_when_checked_then_one_warning_counts_the_rest() {
        let finding = only(TextKind::HttpJsonBody, "{\n  // a\n  \"x\": 1 /* b */\n}");
        assert_eq!(finding.rule, rules::BODY_JSON_COMMENT);
        assert_eq!(finding.severity, LintSeverity::Warning);
        assert_eq!((finding.line, finding.column), (2, 3));
        assert_eq!(
            finding.message,
            "This has a comment, and 1 more; a json body is sent as written, so the server receives it"
        );
    }

    #[test]
    fn given_an_error_right_after_a_token_when_checked_then_nothing() {
        assert_eq!(
            check_text(TextKind::HttpJsonBody, "{\"a\": {{x}}\"b\": 1}"),
            Vec::new()
        );
    }

    #[test]
    fn given_a_script_error_on_line_2_when_checked_then_the_range_is_on_line_2() {
        let finding = only(TextKind::Script, "const a = 1;\nconsole.log(a));\n");
        assert_eq!(finding.rule, rules::SCRIPT_SYNTAX);
        assert_eq!(finding.line, 2);
        assert!(finding.from >= 13, "{finding:?}");
    }

    #[test]
    fn given_a_blank_script_when_checked_then_nothing() {
        assert_eq!(check_text(TextKind::Script, " \n "), Vec::new());
    }

    #[test]
    fn given_a_field_when_checked_for_lint_then_the_message_names_it_and_the_place() {
        let found = check_field(TextKind::GrpcMessage, "{\"a\" 1}", "message.content");
        assert_eq!(
            found[0].message,
            "message.content is not valid JSON at line 1, column 6: expected ':' after property name"
        );
    }

    #[test]
    fn given_non_ascii_before_a_missing_comma_in_a_json_body_when_checked_then_the_range_is_utf16()
    {
        let finding = only(TextKind::HttpJsonBody, "{\"é👍\": 1 \"b\": 2}");
        assert_eq!(finding.rule, rules::BODY_JSON_INVALID);
        assert_eq!(
            (finding.line, finding.column, finding.from, finding.to),
            (1, 11, 10, 11)
        );
    }

    #[test]
    fn given_non_ascii_before_a_script_error_when_checked_then_the_column_is_utf16() {
        let finding = only(TextKind::Script, "const s = 'é👍'; )");
        assert_eq!(
            (finding.line, finding.column, finding.from),
            (1, 18, 17),
            "{finding:?}"
        );
    }
}
