//! `preman`: the whole command line is the `preman` library, which owns its own argument parser
//! (`node:util` `parseArgs`) and reads all of argv, as picocolors reads all of `process.argv`.
//! Lifted by hand (ADR-043): no fallback to the TypeScript and no kill switch.

use std::process::ExitCode;

const EXIT_CODE_MAX: i32 = 255;

fn main() -> ExitCode {
    let code = preman::run(std::env::args_os());
    ExitCode::from(u8::try_from(code.clamp(0, EXIT_CODE_MAX)).unwrap_or(u8::MAX))
}
