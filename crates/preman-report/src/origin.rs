use core_workspace_rs::port::files::{ScriptLevel, ScriptOrigin};

/// `originTag`. Decision 8: only a non-request origin is named, so inheritance does not reformat
/// the output of the request-level scripts that were the only kind preman used to run.
///
/// Shared by every reporter so a collection-level test reads the same in the terminal, in JUnit
/// XML and in the desktop app.
pub fn origin_tag(origin: &ScriptOrigin) -> String {
    if origin.level == ScriptLevel::Request {
        String::new()
    } else {
        format!(" [{}]", origin.label)
    }
}
