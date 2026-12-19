//! The `preman` command line in Rust: a port of `packages/cli/src/`.
//!
//! `run` is `bin.ts`: it takes the process arguments, runs one command through
//! `cli::main` (`main.ts`) and turns a `PremanError` into the same stderr lines
//! and exit code the TypeScript CLI prints.

pub mod args;
pub mod cli;
pub mod color;
pub mod desktop;
pub mod flow;
pub mod history;
pub mod import;
pub mod interrupt;
pub mod mock;
pub mod nodefs;
pub mod progress;
pub mod prompt;
pub mod render;
pub mod reporters;
pub mod stream;
pub mod text;

use std::ffi::OsString;

use crate::color::red;

/// `bin.ts`: `args` are the whole process arguments, the program name first.
pub fn run<I: IntoIterator<Item = OsString>>(args: I) -> i32 {
    let all: Vec<String> = args
        .into_iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    // picocolors reads the whole `process.argv`, a `--color` after `--` included.
    color::set_enabled(color::detect(&all));
    let argv = all.get(1..).unwrap_or_default();
    match cli::main(argv) {
        Ok(exit) => exit.code(),
        Err(error) => {
            let mut text = format!("{} {}\n", red("error:"), error.message);
            for detail in &error.details {
                text.push_str(detail);
                text.push('\n');
            }
            cli::err(&text);
            error.exit_code.code()
        }
    }
}
