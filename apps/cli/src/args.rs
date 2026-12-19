//! `node:util`'s `parseArgs` with `strict: true, allowPositionals: true`, as Node 22 runs it.
//!
//! The work is in UTF-16 units because Node's is: a short-option group splits an astral character
//! into its two surrogates, and the error then quotes a lone surrogate. Tokenising never fails;
//! the strict checks run token by token afterwards, so the first bad token in argv order wins.

use std::collections::HashMap;

use crate::text::{json_quote, lossy};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Boolean,
    String,
}

pub struct OptionSpec {
    pub name: &'static str,
    pub kind: Kind,
    pub short: Option<char>,
    pub multiple: bool,
}

const fn flag(name: &'static str, short: Option<char>) -> OptionSpec {
    OptionSpec {
        name,
        kind: Kind::Boolean,
        short,
        multiple: false,
    }
}

const fn text(name: &'static str, short: Option<char>) -> OptionSpec {
    OptionSpec {
        name,
        kind: Kind::String,
        short,
        multiple: false,
    }
}

const fn many(name: &'static str, short: Option<char>) -> OptionSpec {
    OptionSpec {
        name,
        kind: Kind::String,
        short,
        multiple: true,
    }
}

/// `OPTIONS` in `main.ts`, in its order: a short letter resolves to the first option naming it.
pub const OPTIONS: &[OptionSpec] = &[
    text("dir", Some('d')),
    text("env", Some('e')),
    text("url", None),
    flag("tls", None),
    flag("plaintext", None),
    text("ssl-extra-ca-certs", None),
    text("ssl-client-cert", None),
    text("ssl-client-key", None),
    text("ssl-client-passphrase", None),
    flag("insecure", Some('k')),
    text("working-dir", None),
    flag("insecure-file-read", None),
    flag("safe-eval", None),
    text("timeout", None),
    text("timeout-request", None),
    text("timeout-script", None),
    text("iteration-count", Some('n')),
    text("iteration-data", None),
    text("delay-request", None),
    many("var", None),
    flag("no-save", None),
    text("save-example", None),
    flag("descriptor", None),
    text("proto", None),
    many("import-path", None),
    flag("reflect", None),
    flag("commit", None),
    flag("bail", None),
    many("reporter", Some('r')),
    text("reporter-json-export", None),
    text("reporter-junit-export", None),
    flag("json", None),
    flag("verbose", Some('v')),
    text("format", None),
    text("into", None),
    text("name", None),
    text("from", None),
    text("workspace", None),
    text("out", None),
    flag("list", None),
    flag("dry-run", None),
    flag("repoint", None),
    flag("strict", None),
    flag("check", None),
    flag("help", Some('h')),
    flag("version", None),
];

/// `preman flow`'s own options (plan 034). None has a short letter, so no older one changes
/// meaning, and only `preman flow` knows them: `preman run x --environment prod` still fails as
/// an unknown option, as it did before flows.
const FLOW_ONLY: &[OptionSpec] = &[
    text("environment", None),
    many("input", None),
    text("scenario", None),
    text("idle", None),
    text("until", None),
    text("max-loop", None),
    text("log", None),
    text("node", None),
    flag("follow", None),
];

/// The options of [`OPTIONS`] a flow command reads; any other (`--insecure`, `--proto`, `--bail`
/// …) is unknown to `preman flow`, not silently dropped.
const FLOW_SHARED: &[&str] = &[
    "dir",
    "env",
    "var",
    "timeout",
    "timeout-request",
    "timeout-script",
    "no-save",
    "reporter",
    "reporter-json-export",
    "reporter-junit-export",
    "json",
    "verbose",
    "help",
    "version",
];

/// `preman mock`'s own options (record 122), known only to `preman mock` as flow's are to flow.
const MOCK_ONLY: &[OptionSpec] = &[
    text("port", None),
    text("host", None),
    text("delay", None),
    text("unmatched", None),
    text("unmatched-body", None),
    flag("follow", None),
    text("limit", None),
    flag("as-command", None),
    text("scenario", None),
    text("seed", None),
    text("session", None),
];

/// The options of [`OPTIONS`] a mock command reads.
const MOCK_SHARED: &[&str] = &["dir", "env", "json", "verbose", "help", "version"];

/// The commands with options of their own.
pub const FLOW_COMMAND: &str = "flow";
pub const MOCK_COMMAND: &str = "mock";

/// The options one command line is read against.
#[derive(Clone, Copy)]
struct Table {
    /// Only these of [`OPTIONS`], or all of them.
    shared: Option<&'static [&'static str]>,
    extra: &'static [&'static [OptionSpec]],
}

/// Every option of every command: only to find which command a line names.
const ANY: Table = Table {
    shared: None,
    extra: &[FLOW_ONLY, MOCK_ONLY],
};
/// Every command but `flow` and `mock`: `main.ts`'s table as it was.
const COMMANDS: Table = Table {
    shared: None,
    extra: &[],
};
const FLOW: Table = Table {
    shared: Some(FLOW_SHARED),
    extra: &[FLOW_ONLY],
};
const MOCK: Table = Table {
    shared: Some(MOCK_SHARED),
    extra: &[MOCK_ONLY],
};

impl Table {
    /// The options in lookup order: a short letter resolves to the first one naming it.
    fn options(self) -> impl Iterator<Item = &'static OptionSpec> {
        OPTIONS
            .iter()
            .filter(move |o| self.shared.is_none_or(|shared| shared.contains(&o.name)))
            .chain(self.extra.iter().flat_map(|extra| extra.iter()))
    }
}

/// What `parseArgs` returns: `values` keyed by long name, and the positionals.
#[derive(Debug, Default)]
pub struct Parsed {
    strings: HashMap<&'static str, Vec<String>>,
    flags: HashMap<&'static str, bool>,
    pub positionals: Vec<String>,
}

impl Parsed {
    /// A single-valued string option: the last one given.
    pub fn string(&self, name: &str) -> Option<&str> {
        self.strings
            .get(name)
            .and_then(|v| v.last())
            .map(String::as_str)
    }

    pub fn strings(&self, name: &str) -> &[String] {
        self.strings.get(name).map_or(&[], Vec::as_slice)
    }

    pub fn flag(&self, name: &str) -> bool {
        self.flags.get(name).copied().unwrap_or(false)
    }
}

struct Token {
    /// The long name, or the short letter itself when no option claims it.
    name: Vec<u16>,
    raw_name: Vec<u16>,
    value: Option<Vec<u16>>,
    inline_value: bool,
}

enum Item {
    Option(Token),
    Positional(Vec<u16>),
}

const DASH: u16 = b'-' as u16;
const EQUALS: u16 = b'=' as u16;

fn spec(table: Table, name: &[u16]) -> Option<&'static OptionSpec> {
    table
        .options()
        .find(|o| o.name.encode_utf16().eq(name.iter().copied()))
}

/// `findLongOptionForShort`: the long name, or the unit itself.
fn long_for_short(table: Table, unit: u16) -> Vec<u16> {
    table
        .options()
        .find(|o| o.short.is_some_and(|s| u32::from(s) == u32::from(unit)))
        .map_or_else(|| vec![unit], |o| o.name.encode_utf16().collect())
}

fn is_string(table: Table, name: &[u16]) -> bool {
    spec(table, name).is_some_and(|o| o.kind == Kind::String)
}

fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn tokenize(table: Table, args: &[String]) -> Vec<Item> {
    let mut remaining: std::collections::VecDeque<Vec<u16>> =
        args.iter().map(|a| utf16(a)).collect();
    let mut items = Vec::new();
    while let Some(arg) = remaining.pop_front() {
        let len = arg.len();
        let starts_dash = arg.first() == Some(&DASH);
        if arg == [DASH, DASH] {
            items.extend(remaining.drain(..).map(Item::Positional));
            break;
        }
        if len == 2 && starts_dash && arg[1] != DASH {
            let name = long_for_short(table, arg[1]);
            let value = if is_string(table, &name) {
                remaining.pop_front()
            } else {
                None
            };
            items.push(Item::Option(Token {
                name,
                raw_name: arg,
                value,
                inline_value: false,
            }));
            continue;
        }
        if len > 2 && starts_dash && arg[1] != DASH {
            let first = long_for_short(table, arg[1]);
            if !is_string(table, &first) {
                let mut expanded = Vec::new();
                for index in 1..len {
                    let unit = arg[index];
                    if !is_string(table, &long_for_short(table, unit)) || index == len - 1 {
                        expanded.push(vec![DASH, unit]);
                    } else {
                        let mut rest = vec![DASH];
                        rest.extend_from_slice(&arg[index..]);
                        expanded.push(rest);
                        break;
                    }
                }
                for item in expanded.into_iter().rev() {
                    remaining.push_front(item);
                }
                continue;
            }
            items.push(Item::Option(Token {
                name: first,
                raw_name: arg[..2].to_vec(),
                value: Some(arg[2..].to_vec()),
                inline_value: true,
            }));
            continue;
        }
        if len > 2 && starts_dash && arg[1] == DASH {
            match arg[3..].iter().position(|&u| u == EQUALS).map(|i| i + 3) {
                None => {
                    let name = arg[2..].to_vec();
                    let value = if is_string(table, &name) {
                        remaining.pop_front()
                    } else {
                        None
                    };
                    items.push(Item::Option(Token {
                        name,
                        raw_name: arg,
                        value,
                        inline_value: false,
                    }));
                }
                Some(_) => {
                    let eq = arg.iter().position(|&u| u == EQUALS).unwrap_or(len);
                    items.push(Item::Option(Token {
                        name: arg[2..eq].to_vec(),
                        raw_name: arg[..eq].to_vec(),
                        value: Some(arg[(eq + 1).min(len)..].to_vec()),
                        inline_value: true,
                    }));
                }
            }
            continue;
        }
        items.push(Item::Positional(arg));
    }
    items
}

fn short_and_long(spec: &OptionSpec) -> String {
    match spec.short {
        Some(short) => format!("-{short}, --{}", spec.name),
        None => format!("--{}", spec.name),
    }
}

/// `checkOptionUsage` and `checkOptionLikeValue`, as `TypeError` messages.
fn check(table: Table, token: &Token) -> Result<&'static OptionSpec, String> {
    let raw = lossy(&token.raw_name);
    let Some(spec) = spec(table, &token.name) else {
        return Err(format!(
            "Unknown option '{raw}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- {}",
            json_quote(&token.raw_name)
        ));
    };
    match (spec.kind, &token.value) {
        (Kind::String, None) => {
            return Err(format!(
                "Option '{} <value>' argument missing",
                short_and_long(spec)
            ));
        }
        (Kind::Boolean, Some(_)) => {
            return Err(format!(
                "Option '{}' does not take an argument",
                short_and_long(spec)
            ));
        }
        _ => {}
    }
    let option_like = token
        .value
        .as_ref()
        .is_some_and(|v| v.len() > 1 && v[0] == DASH);
    if !token.inline_value && option_like {
        let example = if raw.starts_with("--") {
            format!("'{raw}=-XYZ'")
        } else {
            format!("'--{}=-XYZ' or '{raw}-XYZ'", spec.name)
        };
        return Err(format!(
            "Option '{raw}' argument is ambiguous.\nDid you forget to specify the option argument for '{raw}'?\nTo specify an option argument starting with a dash use {example}."
        ));
    }
    Ok(spec)
}

/// The options a line is read against, from the command it names: its first positional, read
/// with every option known.
fn table_for(args: &[String]) -> Table {
    let command = tokenize(ANY, args).into_iter().find_map(|item| match item {
        Item::Positional(units) => Some(units),
        Item::Option(_) => None,
    });
    let names = |name: &str| {
        command
            .as_ref()
            .is_some_and(|units| units.iter().copied().eq(name.encode_utf16()))
    };
    if names(FLOW_COMMAND) {
        FLOW
    } else if names(MOCK_COMMAND) {
        MOCK
    } else {
        COMMANDS
    }
}

pub fn parse_args(args: &[String]) -> Result<Parsed, String> {
    let table = table_for(args);
    let mut parsed = Parsed::default();
    for item in tokenize(table, args) {
        match item {
            Item::Positional(units) => parsed.positionals.push(lossy(&units)),
            Item::Option(token) => {
                let spec = check(table, &token)?;
                match (spec.kind, token.value) {
                    (Kind::String, Some(value)) => {
                        let values = parsed.strings.entry(spec.name).or_default();
                        if !spec.multiple {
                            values.clear();
                        }
                        values.push(lossy(&value));
                    }
                    _ => {
                        parsed.flags.insert(spec.name, true);
                    }
                }
            }
        }
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| (*w).to_string()).collect()
    }

    fn error(words: &[&str]) -> String {
        parse_args(&argv(words)).err().unwrap_or_default()
    }

    #[test]
    fn given_a_short_group_when_parsed_then_the_string_option_takes_the_next_word() {
        let parsed = parse_args(&argv(&["run", "-kd", "x", "--var", "a=1", "--var=b=2"]))
            .unwrap_or_default();
        assert!(parsed.flag("insecure"));
        assert_eq!(parsed.string("dir"), Some("x"));
        assert_eq!(parsed.strings("var"), ["a=1", "b=2"]);
        assert_eq!(parsed.positionals, ["run"]);
    }

    #[test]
    fn given_odd_tokens_when_parsed_then_node_messages_are_kept() {
        assert!(error(&["-v=1"]).starts_with("Unknown option '-='."));
        assert!(error(&["--=x"]).starts_with("Unknown option '--=x'."));
        assert_eq!(
            error(&["--color", "list"]),
            "Unknown option '--color'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--color\""
        );
        assert_eq!(
            error(&["run", "-d"]),
            "Option '-d, --dir <value>' argument missing"
        );
        assert_eq!(
            error(&["--json=1"]),
            "Option '--json' does not take an argument"
        );
        assert_eq!(
            error(&["-d", "-x"]),
            "Option '-d' argument is ambiguous.\nDid you forget to specify the option argument for '-d'?\nTo specify an option argument starting with a dash use '--dir=-XYZ' or '-d-XYZ'."
        );
        assert!(error(&["-k👍"]).starts_with("Unknown option '-\u{fffd}'. To specify"));
        assert!(error(&["-k👍"]).ends_with("as in '-- \"-\\ud83d\""));
    }

    #[test]
    fn given_a_flow_option_on_another_command_when_parsed_then_it_is_unknown_as_before() {
        assert_eq!(
            error(&["run", "x", "--environment", "prod"]),
            "Unknown option '--environment'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--environment\""
        );
        for option in [
            "--input",
            "--scenario",
            "--idle",
            "--until",
            "--log",
            "--node",
            "--follow",
        ] {
            assert!(
                error(&["run", "x", option, "y"])
                    .starts_with(&format!("Unknown option '{option}'.")),
                "{option}"
            );
        }
        assert!(error(&["--log", "flow", "run", "x"]).starts_with("Unknown option '--log'."));
    }

    #[test]
    fn given_a_run_option_flow_run_drops_when_parsed_then_it_is_unknown_to_flow() {
        for option in [
            "--insecure",
            "--proto",
            "--bail",
            "--tls",
            "--ssl-client-cert",
            "-k",
        ] {
            assert!(
                error(&["flow", "run", "x", option, "y"])
                    .starts_with(&format!("Unknown option '{option}'.")),
                "{option}"
            );
        }
    }

    #[test]
    fn given_flow_options_anywhere_on_a_flow_line_when_parsed_then_they_are_read() {
        let parsed = parse_args(&argv(&[
            "--scenario",
            "admin",
            "flow",
            "run",
            "x",
            "-e",
            "QC",
            "--input",
            "a=1",
            "--follow",
            "-r",
            "json",
        ]))
        .unwrap_or_default();
        assert_eq!(parsed.positionals, ["flow", "run", "x"]);
        assert_eq!(parsed.string("scenario"), Some("admin"));
        assert_eq!(parsed.string("env"), Some("QC"));
        assert_eq!(parsed.strings("input"), ["a=1"]);
        assert_eq!(parsed.strings("reporter"), ["json"]);
        assert!(parsed.flag("follow"));
    }

    #[test]
    fn given_mock_options_on_a_mock_line_when_parsed_then_they_are_read() {
        let parsed = parse_args(&argv(&[
            "--port",
            "4010",
            "mock",
            "admin",
            "--host",
            "0.0.0.0",
            "--delay",
            "50",
            "--unmatched",
            "200",
            "-e",
            "QC",
            "--json",
        ]))
        .unwrap_or_default();
        assert_eq!(parsed.positionals, ["mock", "admin"]);
        assert_eq!(parsed.string("port"), Some("4010"));
        assert_eq!(parsed.string("host"), Some("0.0.0.0"));
        assert_eq!(parsed.string("delay"), Some("50"));
        assert_eq!(parsed.string("unmatched"), Some("200"));
        assert_eq!(parsed.string("env"), Some("QC"));
        assert!(parsed.flag("json"));
    }

    #[test]
    fn given_a_mock_option_on_another_command_when_parsed_then_it_is_unknown() {
        for option in [
            "--port",
            "--host",
            "--delay",
            "--unmatched",
            "--unmatched-body",
        ] {
            assert!(
                error(&["run", "x", option, "y"])
                    .starts_with(&format!("Unknown option '{option}'.")),
                "{option}"
            );
        }
        assert!(error(&["mock", "x", "--insecure"]).starts_with("Unknown option '--insecure'."));
    }

    #[test]
    fn given_an_empty_inline_value_when_parsed_then_it_is_kept() {
        let parsed = parse_args(&argv(&["--dir=", "-", "--", "--json"])).unwrap_or_default();
        assert_eq!(parsed.string("dir"), Some(""));
        assert_eq!(parsed.positionals, ["-", "--json"]);
        assert!(!parsed.flag("json"));
    }
}
