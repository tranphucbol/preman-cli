//! Tauri's build step, and the CLI the app carries (record 102): `cargo xtask desktop package`
//! builds `preman` first and names it in `PREMAN_BUNDLED_CLI`, and the app embeds those bytes, so
//! every way the app is installed or updated brings the CLI with it.

const BUNDLED_CLI_ENV: &str = "PREMAN_BUNDLED_CLI";

fn main() {
    println!("cargo::rustc-check-cfg=cfg(bundled_cli)");
    println!("cargo::rerun-if-env-changed={BUNDLED_CLI_ENV}");
    if let Some(cli) = std::env::var_os(BUNDLED_CLI_ENV).filter(|value| !value.is_empty()) {
        let cli = std::path::PathBuf::from(cli);
        assert!(
            cli.is_file(),
            "{BUNDLED_CLI_ENV} names {}, which is not a file: build `preman` first",
            cli.display()
        );
        println!("cargo::rustc-cfg=bundled_cli");
        println!("cargo::rustc-env={BUNDLED_CLI_ENV}={}", cli.display());
        println!("cargo::rerun-if-changed={}", cli.display());
    }
    tauri_build::build();
}
