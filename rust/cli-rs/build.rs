//! The version `preman --version` prints: `PREMAN_VERSION` when the release build sets it (the
//! tag, ADR 030), else `packages/cli/package.json`'s, as the TypeScript bundle falls back to.

use std::path::Path;

const PACKAGE_JSON: &str = "../../packages/cli/package.json";
const VERSION_KEY: &str = "\"version\"";

fn main() {
    println!("cargo:rerun-if-env-changed=PREMAN_VERSION");
    println!("cargo:rerun-if-changed={PACKAGE_JSON}");
    let version = std::env::var("PREMAN_VERSION")
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| package_version(Path::new(PACKAGE_JSON)))
        .unwrap_or_else(|| "0.0.0".to_string());
    println!("cargo:rustc-env=PREMAN_CLI_VERSION={version}");
}

fn package_version(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let after = &text[text.find(VERSION_KEY)? + VERSION_KEY.len()..];
    let start = after.find('"')? + 1;
    let end = start + after[start..].find('"')?;
    Some(after[start..end].to_string())
}
