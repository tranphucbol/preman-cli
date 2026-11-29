//! `command/format.ts`: the two programs a command line is for, shared by import and copy.

use serde::Serialize;

/// `CommandFormat`: which program a command line is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CommandFormat {
    Curl,
    Grpcurl,
}

impl CommandFormat {
    pub fn name(self) -> &'static str {
        match self {
            CommandFormat::Curl => "curl",
            CommandFormat::Grpcurl => "grpcurl",
        }
    }

    /// `FORMAT_BY_COMMAND`, over a program name already lowered.
    pub(crate) fn of_program(program: &str) -> Option<CommandFormat> {
        match program {
            "curl" => Some(CommandFormat::Curl),
            "grpcurl" => Some(CommandFormat::Grpcurl),
            _ => None,
        }
    }
}
