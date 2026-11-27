//! Port of `atomic.ts` and `bundled.ts`: the sibling-temp-file write, and the vendored
//! `google/protobuf` root.

use std::sync::OnceLock;

use core_errors_rs::{Exit, PremanError};

use super::path;
use super::text::{exists, io_message};

pub const TEMP_SUFFIX: &str = ".preman-tmp";

/// `writeFileAtomic`: a crash leaves the old file or the new one, never half of either.
pub fn write_file_atomic(file: &str, contents: &str) -> Result<(), PremanError> {
    let temp = format!("{file}{TEMP_SUFFIX}");
    let attempt = (|| {
        std::fs::create_dir_all(path::dirname(file))
            .map_err(|e| io_message(&e, "mkdir", &path::dirname(file)))?;
        std::fs::write(&temp, contents).map_err(|e| io_message(&e, "open", &temp))?;
        // Node names both ends: `rename 'temp' -> 'file'`.
        std::fs::rename(&temp, file)
            .map_err(|e| io_message(&e, "rename", &format!("{temp}' -> '{file}")))
    })();
    attempt.map_err(|message| {
        // Best effort: the temp file is already the failure, so its removal must not mask it.
        let _ = std::fs::remove_file(&temp);
        PremanError::new(format!("failed to write {file}: {message}"))
            .with_exit_code(Exit::Cli)
            .with_details(["the original file was left untouched"])
    })
}

const VENDOR_DIR: &str = "vendor";
const GOOGLE_PROTOS_DIR: &str = "google-protos";

/// `bundledProtoRoot`. The TypeScript looks beside its own module; a native library has no such
/// place, so this looks beside the running executable (a standalone Rust preman ships the
/// protos there) and then in this checkout's `packages/core/vendor`, which is where the
/// TypeScript finds them when it runs from source.
pub fn bundled_proto_root() -> Option<&'static str> {
    static ROOT: OnceLock<Option<String>> = OnceLock::new();
    ROOT.get_or_init(|| {
        let beside_exe = std::env::current_exe().ok().and_then(|exe| {
            let dir = exe.parent()?.to_string_lossy().into_owned();
            Some(path::resolve(&[&dir, VENDOR_DIR, GOOGLE_PROTOS_DIR]))
        });
        let checkout = path::resolve(&[
            env!("CARGO_MANIFEST_DIR"),
            "..",
            "..",
            "packages",
            "core",
            VENDOR_DIR,
            GOOGLE_PROTOS_DIR,
        ]);
        beside_exe
            .into_iter()
            .chain([checkout])
            .find(|candidate| exists(candidate))
    })
    .as_deref()
}

/// `withBundledProtoRoot`.
pub fn with_bundled_proto_root(dirs: &[String]) -> Vec<String> {
    let mut out = dirs.to_vec();
    out.extend(bundled_proto_root().map(str::to_string));
    out
}
