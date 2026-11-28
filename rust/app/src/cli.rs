use std::ffi::OsString;

use clap::{Arg, Command, value_parser};

/// The command `units::dispatch` gets when argv names no subcommand.
pub const ROOT: &str = "preman";

fn rest() -> Arg {
    Arg::new("args")
        .num_args(0..)
        .trailing_var_arg(true)
        .allow_hyphen_values(true)
        .value_parser(value_parser!(OsString))
}

/// Routes argv to a command. `cli-rs` ports the whole of `packages/cli`, its own argument
/// parser included (`node:util` `parseArgs`), so this router accepts every argv and hands it
/// over unparsed: a second parser here could only disagree with the one the CLI owns.
pub fn command() -> Command {
    Command::new(ROOT)
        .disable_help_flag(true)
        .disable_version_flag(true)
        .disable_help_subcommand(true)
        .allow_hyphen_values(true)
        .arg(rest())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_any_argv_when_routed_then_it_parses_as_the_root() {
        let shapes: &[&[&str]] = &[
            &[],
            &["--color", "list"],
            &["--", "x"],
            &["-h"],
            &["--version"],
            &["run", "--dir=x", "-kd", "y", "--", "--z"],
            &["-v=1"],
            &["--=x"],
            &["-"],
            &["migrate", "--list"],
        ];
        for shape in shapes {
            let argv = std::iter::once(ROOT).chain(shape.iter().copied());
            let matches = command().try_get_matches_from(argv);
            assert!(matches.is_ok(), "{shape:?}: {matches:?}");
        }
    }
}
