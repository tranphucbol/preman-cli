//! picocolors 1.1.1, the palette every renderer paints with.
//!
//! Decided once per process, as picocolors decides at import: `NO_COLOR` or a `--no-color`
//! anywhere in argv turns colour off; otherwise `FORCE_COLOR`, a `--color` anywhere in argv, a
//! TTY on stdout whose `TERM` is not `dumb`, or `CI` turns it on. Kept per thread so a test can
//! pick either without racing another.

use std::cell::Cell;
use std::io::IsTerminal;

thread_local! {
    static ENABLED: Cell<bool> = const { Cell::new(false) };
}

const NO_COLOR_FLAG: &str = "--no-color";
const COLOR_FLAG: &str = "--color";
const DUMB_TERM: &str = "dumb";

/// `isColorSupported`, from the process's environment and its whole argv.
pub fn detect(argv: &[String]) -> bool {
    let set = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    let has = |flag: &str| argv.iter().any(|a| a == flag);
    if set("NO_COLOR") || has(NO_COLOR_FLAG) {
        return false;
    }
    let tty = std::io::stdout().is_terminal()
        && std::env::var("TERM").map_or(true, |term| term != DUMB_TERM);
    set("FORCE_COLOR") || has(COLOR_FLAG) || cfg!(windows) || tty || set("CI")
}

pub fn set_enabled(enabled: bool) {
    ENABLED.with(|cell| cell.set(enabled));
}

pub fn enabled() -> bool {
    ENABLED.with(Cell::get)
}

/// picocolors' `formatter`: a nested close is replaced so the outer style survives it. The
/// search for a nested close starts `open.length` UTF-16 units into the *input*, as JS does.
fn paint(input: &str, open: &str, close: &str, replace: &str) -> String {
    if !enabled() {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len() + open.len() + close.len());
    out.push_str(open);
    let from = utf16_offset(input, open.len());
    match input[from..].find(close) {
        Some(at) => {
            let at = from + at;
            out.push_str(&input[..at]);
            out.push_str(&input[at..].replace(close, replace));
        }
        None => out.push_str(input),
    }
    out.push_str(close);
    out
}

/// The byte offset of the `units`-th UTF-16 unit, or the end; inside a pair, the pair's start.
fn utf16_offset(text: &str, units: usize) -> usize {
    let mut seen = 0;
    for (at, c) in text.char_indices() {
        if seen >= units {
            return at;
        }
        seen += c.len_utf16();
    }
    text.len()
}

const BOLD: (&str, &str, &str) = ("\x1b[1m", "\x1b[22m", "\x1b[22m\x1b[1m");
const DIM: (&str, &str, &str) = ("\x1b[2m", "\x1b[22m", "\x1b[22m\x1b[2m");
const FG_CLOSE: &str = "\x1b[39m";

pub fn bold(s: &str) -> String {
    paint(s, BOLD.0, BOLD.1, BOLD.2)
}

pub fn dim(s: &str) -> String {
    paint(s, DIM.0, DIM.1, DIM.2)
}

pub fn red(s: &str) -> String {
    paint(s, "\x1b[31m", FG_CLOSE, "\x1b[31m")
}

pub fn green(s: &str) -> String {
    paint(s, "\x1b[32m", FG_CLOSE, "\x1b[32m")
}

pub fn yellow(s: &str) -> String {
    paint(s, "\x1b[33m", FG_CLOSE, "\x1b[33m")
}

pub fn magenta(s: &str) -> String {
    paint(s, "\x1b[35m", FG_CLOSE, "\x1b[35m")
}

pub fn cyan(s: &str) -> String {
    paint(s, "\x1b[36m", FG_CLOSE, "\x1b[36m")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_colour_off_when_painted_then_text_is_unchanged() {
        set_enabled(false);
        assert_eq!(red("x"), "x");
    }

    #[test]
    fn given_a_nested_close_when_painted_then_outer_style_is_reopened() {
        set_enabled(true);
        assert_eq!(red("a"), "\x1b[31ma\x1b[39m");
        let inner = cyan("b");
        assert_eq!(
            yellow(&format!("a {inner} c")),
            "\x1b[33ma \x1b[36mb\x1b[33m c\x1b[39m"
        );
        assert_eq!(
            dim(&format!("x{}", bold("y"))),
            "\x1b[2mx\x1b[1my\x1b[22m\x1b[2m\x1b[22m"
        );
    }
}
