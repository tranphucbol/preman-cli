//! Glue from the front door to `cli-rs`: the whole `packages/cli` is ported, so every argv
//! goes to `cli_rs::run` as the process received it (picocolors reads all of `process.argv`,
//! and `parseArgs` its own way of splitting flags), and its exit code is the process's.

use std::process::ExitCode;

use clap::ArgMatches;

const EXIT_CODE_MAX: i32 = 255;

pub fn run(_command: &str, _matches: &ArgMatches) -> ExitCode {
    let code = cli_rs::run(std::env::args_os());
    ExitCode::from(u8::try_from(code.clamp(0, EXIT_CODE_MAX)).unwrap_or(u8::MAX))
}
