//! `cargo run -p preman-appearance --bin generate-themes [-- --check]`
//!
//! Converts every vendored palette, prints what the audit found, and writes `src/themes/generated.rs`
//! only when every theme ships. `--check` writes nothing and fails when the file is stale.

use std::fs;
use std::process::ExitCode;

use appearance::palettes::{convert_all, generated_file, palette_dir, render};

const CHECK_FLAG: &str = "--check";
const METHOD_COLOURS: usize = 6;

fn main() -> ExitCode {
    let check = std::env::args().any(|arg| arg == CHECK_FLAG);
    let converted = match convert_all(&palette_dir()) {
        Ok(converted) => converted,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::FAILURE;
        }
    };

    let mut failed = 0;
    for entry in converted.iter().filter(|c| !c.violations.is_empty()) {
        failed += 1;
        println!("{}", entry.theme.id);
        for violation in &entry.violations {
            println!("  {violation}");
        }
    }
    println!(
        "{} palettes converted, {failed} with violations, {} minimum ladder step, {METHOD_COLOURS} method colours each",
        converted.len(),
        appearance::audit::SURFACE_MIN_STEP
    );
    if failed > 0 {
        return ExitCode::FAILURE;
    }

    let themes: Vec<_> = converted.into_iter().map(|c| c.theme).collect();
    let source = render(&themes);
    let file = generated_file();
    if check {
        let current = fs::read_to_string(&file).unwrap_or_default();
        if current != source {
            eprintln!("{} is stale; run generate-themes", file.display());
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }
    if let Err(error) = fs::write(&file, source) {
        eprintln!("{}: {error}", file.display());
        return ExitCode::FAILURE;
    }
    println!("wrote {}", file.display());
    ExitCode::SUCCESS
}
