//! The version `preman --version` prints: `PREMAN_VERSION` when the release build sets it (the
//! tag, ADR 030), else the workspace's `version`, which is what `packages/cli/package.json` said.

fn main() {
    println!("cargo:rerun-if-env-changed=PREMAN_VERSION");
    let version = std::env::var("PREMAN_VERSION")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
    println!("cargo:rustc-env=PREMAN_CLI_VERSION={version}");
}
