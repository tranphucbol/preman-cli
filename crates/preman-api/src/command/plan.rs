//! `command/plan.ts`: what copying a request as a command produces, and what it could not carry.

use serde::Serialize;

use super::format::CommandFormat;
use crate::import::kind_tag;
use crate::mutate::RequestKind;

/// `Unexpressed`: a part of the request the command does not carry, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Unexpressed {
    pub field: String,
    pub reason: String,
}

impl Unexpressed {
    pub(crate) fn new(field: impl Into<String>, reason: &str) -> Unexpressed {
        Unexpressed {
            field: field.into(),
            reason: reason.to_owned(),
        }
    }
}

/// `AUTH_SCOPE`: the scope a rendered credential is reported under.
pub const AUTH_SCOPE: &str = "auth";

/// `Revealed`: a variable whose value is now in the command, and the scope that answered.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Revealed {
    pub name: String,
    /// A `Scope` name, or [`AUTH_SCOPE`].
    pub scope: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

/// `CommandPlan`: a plan is a value, so a stdout and a preview render one thing.
#[derive(Clone, Debug, Serialize)]
pub struct CommandPlan {
    pub format: CommandFormat,
    #[serde(serialize_with = "kind_tag")]
    pub kind: RequestKind,
    pub words: Vec<String>,
    pub command: String,
    pub unexpressed: Vec<Unexpressed>,
    pub revealed: Vec<Revealed>,
    pub warnings: Vec<String>,
}

/// `CommandCerts`: the paths a run read its certificates from; `Default` is `NO_CERTS`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandCerts {
    pub extra_ca_certs: Option<String>,
    pub client_cert: Option<String>,
    pub client_key: Option<String>,
    pub insecure: bool,
    pub passphrase: bool,
}

/// `{ words, unexpressed, warnings }`, as either renderer returns it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandWords {
    pub words: Vec<String>,
    pub unexpressed: Vec<Unexpressed>,
    pub warnings: Vec<String>,
}
