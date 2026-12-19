//! `cargo xtask <command>`: the one build tool of the repository (ADR-066). It only orders other
//! tools — cargo, dx, vite, bun, node, npm and WebdriverIO — in the sequence their outputs depend
//! on, so CI, the release workflow and a person at a terminal run the same steps.
//!
//! Every step runs from the repository root, prints itself to stderr before it starts and stops
//! the command at the first failure. Stdout belongs to the tools: `npm` prints the publish order a
//! workflow reads.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const USAGE: &str = "\
usage: cargo xtask <command> [arguments]   (steps run from the repository root; so do paths)

  check                 fmt, the page, clippy in its three configurations, then `test`
  test [cargo args]     cargo test --workspace, the recorded goldens included; `-p <crate>` picks
  cases [replay args]   release CLI, its trycmd cases, then the 741 recorded cases (`replay.sh`)
  web                   the CodeMirror island (vite), then the Dioxus page (dx) -> target/dx
  desktop [run|build|package] [cargo or tauri args]
                        the page, then the shell: run it (default), build it, or bundle it
                        (.app/.dmg on macOS, .deb/AppImage on Linux, NSIS on Windows); a
                        package embeds the release CLI it installs on the user's PATH
  e2e [build|sample|live] [wdio args]
                        the e2e binary, then the WebdriverIO suites: both (default) or one
  e2e headless [build|sample|live] [wdio args]
                        the same, built and run in a Linux container with virtual displays
                        (tests/e2e/docker); $PREMAN_E2E_WORKERS apps at once, else by its memory
  perf [wdio args]      the e2e binary as a release build, then the performance gate
  media [--theme <id>] [wdio args]
                        the e2e binary, then the README scenes in <id> (default catppuccin-dark)
                        -> apps/desktop/media/*.gif, copied over docs/media/ when all pass
  evidence [--out <dir>] [--scale 1|2] [--theme <id>] [wdio args]
                        `media` in the headless box, its window grabbed at 30 fps and drawn at
                        <scale> (default 2): <scene>.mp4, .gif and any screenshots -> <dir>
                        (default a temp directory); the README's GIFs are not touched
  dist [--target <triple>] [--out <dir>]
                        release CLI, staged as <out>/cli/<triple>/ and archived with the google
                        protos as <out>/archive/preman-<version>-<triple>.{tar.gz,zip};
                        <out> defaults to target/dist, the version to $PREMAN_VERSION
  npm <version> <binaries-dir> <out-dir>
                        the CLI's npm package (npm/pack.mjs)
  codegen [--check]     the generated themes, the website's colour tokens and the sandbox's
                        script bundles; --check fails when one is stale instead of rewriting it
  verify                everything a release needs: the bun checks, `codegen --check`, `check`,
                        `cases`, then both e2e suites
";

const TAURI_CLI: &str = "@tauri-apps/cli@2.12.6";
const VITE: &str = "node_modules/vite/bin/vite.js";
const ISLAND_CONFIG: &str = "apps/web/island/vite.config.ts";
const WEB_OUT: &str = "target/dx/preman-web/release/web";
/// What `tauri::generate_context!` embeds (`frontendDist`): no desktop build compiles without it.
const WEB_PUBLIC: &str = "target/dx/preman-web/release/web/public";
const E2E_DIR: &str = "tests/e2e";
const E2E_PLUGIN_CONFIG: &str = "tests/e2e/vite.plugin.config.ts";
const NPM_INSTALLED: &str = "node_modules/.package-lock.json";
const DESKTOP_DIR: &str = "apps/desktop";
const DESKTOP_BIN: &str = "preman-desktop";
const KAFKA_FAKE_BIN: &str = "preman-kafka-fake";
const GRPC_FAKE_BIN: &str = "preman-grpc-fake";
const CLI_BIN: &str = "preman";
/// Read by `apps/desktop/build.rs`: the CLI binary a packaged app embeds.
const BUNDLED_CLI_ENV: &str = "PREMAN_BUNDLED_CLI";
const BUNDLED_CLI_DIR: &str = "target/bundled-cli";
const REPLAY: &str = "tests/cases/replay.sh";
const PROTOS: &str = "crates/preman-workspace/vendor";
const ARCHIVE_FILES: &[&str] = &["README.md", "LICENSE", "NOTICE"];
const DIST_OUT: &str = "target/dist";
const NPM_PACK: &str = "npm/pack.mjs";
const SCRIPT_BUNDLES: &str = "crates/preman-scripts/js/build.ts";
/// The website's colours, written from the app's themes by `site-tokens` (record 120).
const SITE_TOKENS: &str = "apps/website/src/styles/tokens.css";
/// The cases were recorded with these unset: picocolors, and the port after it, colours output
/// for any `CI`, which every runner sets.
const COLOUR_ENV: &[&str] = &["CI", "FORCE_COLOR", "NO_COLOR"];
const CHECK_FLAG: &str = "--check";
/// The root `package.json` scripts over the TypeScript that remains and the docs.
const BUN_CHECKS: &[&str] = &["typecheck", "lint", "format:check", "test", "website:build"];
const RELEASE_FLAG: &str = "--release";
const HEADLESS: &str = "headless";
const HEADLESS_COMPOSE: &str = "tests/e2e/docker/compose.yml";
const HEADLESS_SERVICE: &str = "e2e";
const HEADLESS_PROJECT_PREFIX: &str = "preman-e2e-";
const WORKERS_ENV: &str = "PREMAN_E2E_WORKERS";
/// Where a spec writes its screenshots. A host path means nothing in the box, so the box gets it
/// mounted at `BOX_SCREENSHOTS` and the spec writes there.
const SCREENSHOT_ENV: &str = "PREMAN_SCREENSHOT_DIR";
const BOX_SCREENSHOTS: &str = "/screenshots";
/// The live SQL servers a spec may test against (crates/preman-sql/tests/live.rs). The box's own
/// loopback is not this machine's, so a url on it reaches the host through `HOST_FROM_BOX`, which
/// compose.yml maps.
const SQL_URL_ENVS: [&str; 3] = [
    "PREMAN_SQL_MYSQL_URL",
    "PREMAN_SQL_TIDB_URL",
    "PREMAN_SQL_POSTGRES_URL",
];
const LOOPBACK_HOSTS: [&str; 2] = ["@127.0.0.1:", "@localhost:"];
const HOST_FROM_BOX: &str = "@host.docker.internal:";
const BUN_VERSION_FILE: &str = ".bun-version";
const DIOXUS_CRATE: &str = "dioxus";
/// What one app (the shell, its engine host and WebKitGTK's web process) and its share of the
/// suite's node processes take in the box, with room left for the build before it.
const WORKER_MEMORY_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_WORKERS: usize = 4;
const MEDIA_THEME_FLAG: &str = "--theme";
/// Read by `tests/e2e/wdio.media.conf.ts`, which owns the default theme (record 119).
const MEDIA_THEME_ENV: &str = "PREMAN_MEDIA_THEME";
const MEDIA_OUT: &str = "apps/desktop/media";
/// What the README shows (record 080).
const README_MEDIA: &str = "docs/media";
const GIF_EXTENSION: &str = "gif";
/// Read by `tests/e2e/media/record.ts`: where a scene's MP4 goes, and its GIF instead of
/// `MEDIA_OUT`.
const VIDEO_DIR_ENV: &str = "PREMAN_MEDIA_VIDEO_DIR";
const GIF_DIR_ENV: &str = "PREMAN_MEDIA_GIF_DIR";
const EVIDENCE_OUT_FLAG: &str = "--out";
const EVIDENCE_SCALE_FLAG: &str = "--scale";
const EVIDENCE_PREFIX: &str = "preman-evidence-";
const BOX_EVIDENCE: &str = "/evidence";
/// GTK's window scale: 2 draws the page at twice its CSS pixels, so the text stays sharp in a
/// video a reviewer watches at full width.
const GDK_SCALE_ENV: &str = "GDK_SCALE";
const EVIDENCE_SCALE: &str = "2";
/// Read by `tests/e2e/docker/entrypoint.sh`; the display must hold the app's window at its scale.
const SCREEN_ENV: &str = "PREMAN_E2E_SCREEN";
const EVIDENCE_SCREEN_1X: &str = "1920x1200x24";
const EVIDENCE_SCREEN_2X: &str = "3840x2400x24";

type Result<T = ()> = std::result::Result<T, String>;

fn main() -> ExitCode {
    let mut args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        eprint!("{USAGE}");
        return ExitCode::FAILURE;
    }
    let command = args.remove(0);
    let result = match command.as_str() {
        "check" => check(),
        "test" => test(&args),
        "cases" => cases(&args),
        "web" => web(),
        "desktop" => desktop(&args),
        "e2e" => e2e(&args),
        "perf" => perf(&args),
        "media" => media(&args),
        "evidence" => evidence(&args),
        "dist" => dist(&args),
        "npm" => pack(&args),
        "codegen" => codegen(&args),
        "verify" => verify(),
        "help" | "--help" | "-h" => {
            print!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        other => Err(format!("unknown command `{other}`\n\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("xtask: {message}");
            ExitCode::FAILURE
        }
    }
}

fn check() -> Result {
    run(cargo().args(["fmt", "--all", "--check"]))?;
    // Clippy compiles the desktop, which embeds the page.
    web()?;
    run(cargo().args([
        "clippy",
        "--locked",
        "--workspace",
        "--all-targets",
        "--",
        "-D",
        "warnings",
    ]))?;
    e2e_page()?;
    run(cargo().args([
        "clippy",
        "--locked",
        "-p",
        DESKTOP_BIN,
        "--all-targets",
        "--features",
        "e2e",
        "--",
        "-D",
        "warnings",
    ]))?;
    run(cargo().args([
        "clippy",
        "--locked",
        "-p",
        "preman-web",
        "--target",
        "wasm32-unknown-unknown",
        "--",
        "-D",
        "warnings",
    ]))?;
    test(&[])
}

fn test(args: &[String]) -> Result {
    if !root().join(WEB_PUBLIC).is_dir() {
        web()?;
    }
    let mut command = cargo();
    command.args(["test", "--locked"]);
    // Every crate's tests, the recorded goldens included, unless the arguments name the packages.
    if !args
        .iter()
        .any(|arg| arg == "-p" || arg.starts_with("--package"))
    {
        command.arg("--workspace");
    }
    // The workspace includes `apps/cli/tests/app_cases.rs`, which refuses to run with them set.
    run(without_colour(command.args(args)))
}

fn cases(args: &[String]) -> Result {
    run(cargo().args(["build", "--release", "--locked", "-p", CLI_BIN]))?;
    // The cases that need no fixture server or folder (`apps/cli/tests/app_cases.rs`).
    run(without_colour(cargo().args([
        "test",
        "--release",
        "--locked",
        "-p",
        CLI_BIN,
    ])))?;
    let binary = root()
        .join("target/release")
        .join(exe(CLI_BIN, cfg!(windows)));
    run(without_colour(
        tool("bash").arg(REPLAY).arg(binary).args(args),
    ))
}

fn web() -> Result {
    run(tool("node").args([VITE, "build", "-c", ISLAND_CONFIG]))?;
    // dx keeps every hashed asset it ever wrote, and Tauri embeds the whole directory.
    remove_dir(&root().join(WEB_OUT))?;
    // Without debug symbols dx runs wasm-opt over the page, fetching binaryen when it has none:
    // the page the app ships, and the one the size budget weighs (decision 106).
    run(tool("dx").args([
        "build",
        "--release",
        "--platform",
        "web",
        "-p",
        "preman-web",
        "--debug-symbols",
        "false",
    ]))
}

fn desktop(args: &[String]) -> Result {
    let (sub, rest) = subcommand(args, &["run", "build", "package"], "run");
    web()?;
    match sub {
        "package" => {
            let cli = bundled_cli(flag(rest, "--target")?)?;
            run(npx()
                .current_dir(root().join(DESKTOP_DIR))
                .env(BUNDLED_CLI_ENV, cli)
                .args(["-y", TAURI_CLI, "build", "--bundles", bundles()?])
                .args(rest))
        }
        _ => {
            run(cargo().args(["build", "-p", DESKTOP_BIN]).args(rest))?;
            if sub == "build" {
                return Ok(());
            }
            let profile = if rest.iter().any(|arg| arg == RELEASE_FLAG) {
                "release"
            } else {
                "debug"
            };
            let binary = root()
                .join("target")
                .join(profile)
                .join(exe(DESKTOP_BIN, cfg!(windows)));
            run(&mut Command::new(binary))
        }
    }
}

/// The release CLI a packaged app carries inside its own binary (record 102): built for the same
/// target, so `apps/desktop/build.rs` embeds the command the app installs and keeps updated.
///
/// The copy moves out of the release directory first: Tauri renames the app's binary to its
/// `mainBinaryName`, `preman`, in that same directory, over the CLI's.
fn bundled_cli(target: Option<&str>) -> Result<PathBuf> {
    let mut build = cargo();
    build.args(["build", "--release", "--locked", "-p", CLI_BIN]);
    let (release, staged) = match target {
        Some(target) => {
            build.args(["--target", target]);
            (
                root().join("target").join(target).join("release"),
                root().join(BUNDLED_CLI_DIR).join(target),
            )
        }
        None => (
            root().join("target/release"),
            root().join(BUNDLED_CLI_DIR).join("host"),
        ),
    };
    run(&mut build)?;
    let windows = target.map_or(cfg!(windows), |target| target.contains("windows"));
    let name = exe(CLI_BIN, windows);
    fs::create_dir_all(&staged).map_err(|e| format!("{}: {e}", staged.display()))?;
    copy(&release.join(&name), &staged.join(&name))?;
    Ok(staged.join(name))
}

fn e2e(args: &[String]) -> Result {
    if args.first().map(String::as_str) == Some(HEADLESS) {
        return headless(&args[1..]);
    }
    let (sub, rest) = subcommand(args, &["build", "sample", "live", "all"], "all");
    e2e_build(&[])?;
    if matches!(sub, "sample" | "all") {
        run(&mut wdio("wdio.conf.ts", &[], rest))?;
    }
    if matches!(sub, "live" | "all") {
        run(&mut wdio("wdio.live.conf.ts", &[], rest))?;
    }
    Ok(())
}

/// The same `e2e` run inside the headless box (record 098): a Linux container with virtual
/// displays, so no window opens on this machine and nothing takes its keyboard.
fn headless(args: &[String]) -> Result {
    let workers = headless_workers()?;
    eprintln!("==> {workers} worker(s) in the headless box");
    let mut command = headless_box(workers)?;
    if let Some(shots) = env::var_os(SCREENSHOT_ENV).filter(|dir| !dir.is_empty()) {
        let shots = PathBuf::from(shots);
        fs::create_dir_all(&shots).map_err(|error| format!("{}: {error}", shots.display()))?;
        command
            .arg("-v")
            .arg(format!("{}:{BOX_SCREENSHOTS}", shots.display()))
            .args(["-e", &format!("{SCREENSHOT_ENV}={BOX_SCREENSHOTS}")]);
    }
    command
        .args([HEADLESS_SERVICE, "cargo", "xtask", "e2e"])
        .args(args);
    run(&mut command)
}

/// `docker compose run` of the headless box with `workers` displays, up to the service name.
fn headless_box(workers: usize) -> Result<Command> {
    let compose = root().join(HEADLESS_COMPOSE);
    let mut command = tool("docker");
    command
        .args(["compose", "-f"])
        .arg(&compose)
        .args(["-p", &headless_project()])
        .args(["run", "--rm", "--build"])
        .args(["-e", &format!("{WORKERS_ENV}={workers}")])
        .env("DX_VERSION", locked_version(DIOXUS_CRATE)?)
        .env("BUN_VERSION", read(BUN_VERSION_FILE)?.trim());
    for name in SQL_URL_ENVS {
        if let Some(url) = env::var(name).ok().filter(|url| !url.is_empty()) {
            command.args(["-e", &format!("{name}={}", from_box(&url))]);
        }
    }
    Ok(command)
}

/// `url` as the box reaches it: a loopback host becomes the host machine.
fn from_box(url: &str) -> String {
    LOOPBACK_HOSTS.iter().fold(url.to_owned(), |url, loopback| {
        url.replacen(loopback, HOST_FROM_BOX, 1)
    })
}

/// A media scene recorded in the headless box as evidence for a pull request (record 132): the
/// recorder grabs the window at 30 frames a second there, and everything it writes goes to
/// `--out` (a temp directory by default), never to the README's GIFs.
fn evidence(args: &[String]) -> Result {
    let out = match flag(args, EVIDENCE_OUT_FLAG)? {
        Some(dir) => PathBuf::from(dir),
        None => env::temp_dir().join(format!("{EVIDENCE_PREFIX}{}", std::process::id())),
    };
    let scale = flag(args, EVIDENCE_SCALE_FLAG)?.unwrap_or(EVIDENCE_SCALE);
    let screen = match scale {
        "1" => EVIDENCE_SCREEN_1X,
        "2" => EVIDENCE_SCREEN_2X,
        other => return Err(format!("{EVIDENCE_SCALE_FLAG} is 1 or 2, not `{other}`")),
    };
    let passed = without_flag(&without_flag(args, EVIDENCE_OUT_FLAG), EVIDENCE_SCALE_FLAG);
    fs::create_dir_all(&out).map_err(|error| format!("{}: {error}", out.display()))?;
    let out = out
        .canonicalize()
        .map_err(|error| format!("{}: {error}", out.display()))?;
    let mut command = headless_box(1)?;
    command
        .arg("-v")
        .arg(format!("{}:{BOX_EVIDENCE}", out.display()))
        .args(["-e", &format!("{VIDEO_DIR_ENV}={BOX_EVIDENCE}")])
        .args(["-e", &format!("{GIF_DIR_ENV}={BOX_EVIDENCE}")])
        .args(["-e", &format!("{SCREENSHOT_ENV}={BOX_EVIDENCE}")])
        .args(["-e", &format!("{GDK_SCALE_ENV}={scale}")])
        .args(["-e", &format!("{SCREEN_ENV}={screen}")])
        .args([HEADLESS_SERVICE, "cargo", "xtask", "media"])
        .args(passed);
    run(&mut command)?;
    eprintln!("==> evidence in {}", out.display());
    Ok(())
}

/// Docker's project name, so each checkout keeps its own build output and node_modules volumes.
fn headless_project() -> String {
    let name: String = root()
        .file_name()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    format!("{HEADLESS_PROJECT_PREFIX}{name}")
}

/// `PREMAN_E2E_WORKERS` when set; otherwise as many apps as the Docker VM's memory holds next to
/// the build, shared with the boxes other checkouts already run.
fn headless_workers() -> Result<usize> {
    if let Ok(value) = env::var(WORKERS_ENV) {
        return value
            .parse::<usize>()
            .ok()
            .filter(|workers| *workers > 0)
            .ok_or_else(|| format!("{WORKERS_ENV} must be a positive number, not `{value}`"));
    }
    let memory = docker_output(&["info", "--format", "{{.MemTotal}}"])
        .and_then(|out| out.trim().parse::<u64>().ok())
        .unwrap_or(0);
    let running = docker_output(&[
        "ps",
        "--quiet",
        "--filter",
        &format!("label=com.docker.compose.service={HEADLESS_SERVICE}"),
    ])
    .map_or(0, |out| out.lines().filter(|line| !line.is_empty()).count());
    let fit = usize::try_from(memory / WORKER_MEMORY_BYTES).unwrap_or(1);
    Ok((fit.min(MAX_WORKERS) / (running + 1)).max(1))
}

fn docker_output(args: &[&str]) -> Option<String> {
    let output = tool("docker").args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The exact version of `name` in Cargo.lock, which `dx` must match.
fn locked_version(name: &str) -> Result<String> {
    let lock = read("Cargo.lock")?;
    let wanted = format!("name = \"{name}\"");
    let mut lines = lock.lines();
    while let Some(line) = lines.next() {
        if line == wanted
            && let Some(version) = lines
                .next()
                .and_then(|next| next.strip_prefix("version = \""))
                .and_then(|rest| rest.strip_suffix('"'))
        {
            return Ok(version.to_owned());
        }
    }
    Err(format!("Cargo.lock has no `{name}`"))
}

fn read(path: &str) -> Result<String> {
    let path = root().join(path);
    fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))
}

fn perf(args: &[String]) -> Result {
    e2e_build(&[RELEASE_FLAG])?;
    let binary = env::var("PREMAN_TAURI_BINARY").unwrap_or_else(|_| {
        let path = root()
            .join("target/release")
            .join(exe(DESKTOP_BIN, cfg!(windows)));
        path.display().to_string()
    });
    run(&mut wdio(
        "wdio.perf.conf.ts",
        &[("PREMAN_PERF", "1"), ("PREMAN_TAURI_BINARY", &binary)],
        args,
    ))
}

fn media(args: &[String]) -> Result {
    let theme = flag(args, MEDIA_THEME_FLAG)?;
    let passed = without_flag(args, MEDIA_THEME_FLAG);
    let mut vars = vec![("PREMAN_README_MEDIA", "1")];
    if let Some(theme) = theme {
        vars.push((MEDIA_THEME_ENV, theme));
    }
    e2e_build(&[])?;
    run(&mut wdio("wdio.media.conf.ts", &vars, &passed))?;
    // An evidence run writes its GIFs elsewhere and leaves the README's alone.
    if env::var_os(GIF_DIR_ENV).is_some_and(|dir| !dir.is_empty()) {
        return Ok(());
    }
    copy_gifs(MEDIA_OUT, README_MEDIA)
}

/// `args` less `name` and the value after it.
fn without_flag(args: &[String], name: &str) -> Vec<String> {
    let mut kept = Vec::with_capacity(args.len());
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if arg == name {
            rest.next();
        } else {
            kept.push(arg.clone());
        }
    }
    kept
}

/// Only after a green run, so a scene that broke its size or length cap never reaches the README.
fn copy_gifs(from: &str, to: &str) -> Result {
    let source = root().join(from);
    let target = root().join(to);
    let entries = fs::read_dir(&source).map_err(|e| format!("{}: {e}", source.display()))?;
    for entry in entries {
        let path = entry
            .map_err(|e| format!("{}: {e}", source.display()))?
            .path();
        if path.extension().and_then(|ext| ext.to_str()) != Some(GIF_EXTENSION) {
            continue;
        }
        let Some(name) = path.file_name() else {
            continue;
        };
        let copy = target.join(name);
        eprintln!("==> copy {} -> {}", path.display(), copy.display());
        fs::copy(&path, &copy).map_err(|e| format!("{}: {e}", copy.display()))?;
    }
    Ok(())
}

/// The page, the suite's own packages, the WebDriver plugin's page half, then the shell with
/// `--features e2e` for `tests/e2e/` to drive (ADR-019).
fn e2e_build(cargo_args: &[&str]) -> Result {
    web()?;
    e2e_page()?;
    run(cargo()
        .args(["build", "-p", DESKTOP_BIN, "--features", "e2e"])
        .args(cargo_args))?;
    // The Kafka specs' broker (record 124); always a debug build, where tests/e2e/kafka.ts looks.
    run(cargo().args(["build", "-p", KAFKA_FAKE_BIN]))?;
    // The gRPC streaming specs' server, built beside it.
    run(cargo().args(["build", "-p", GRPC_FAKE_BIN]))
}

fn e2e_page() -> Result {
    // The suite keeps its own lockfile so the root workspace never resolves WebdriverIO. npm
    // writes this file last; the headless box mounts node_modules as an empty volume.
    if !root().join(E2E_DIR).join(NPM_INSTALLED).is_file() {
        run(npm_cli()
            .current_dir(root().join(E2E_DIR))
            .args(["ci", "--no-audit", "--no-fund"]))?;
    }
    run(tool("node").args([VITE, "build", "-c", E2E_PLUGIN_CONFIG]))
}

fn wdio(config: &str, vars: &[(&str, &str)], args: &[String]) -> Command {
    let mut command = npx();
    command
        .current_dir(root().join(E2E_DIR))
        .env("PREMAN_TAURI_APP", "1")
        .args(["wdio", "run", config])
        .args(args);
    for (name, value) in vars {
        command.env(name, value);
    }
    command
}

fn dist(args: &[String]) -> Result {
    let target = flag(args, "--target")?;
    let out = root().join(flag(args, "--out")?.unwrap_or(DIST_OUT));
    // `apps/cli/build.rs` reads the same variable, so the binary and its archive agree.
    let version =
        env::var("PREMAN_VERSION").unwrap_or_else(|_| env!("CARGO_PKG_VERSION").to_owned());

    let mut build = cargo();
    build.args(["build", "--release", "--locked", "-p", CLI_BIN]);
    if let Some(target) = target {
        build.args(["--target", target]);
    }
    run(&mut build)?;

    let triple = match target {
        Some(target) => target.to_owned(),
        None => host_triple()?,
    };
    let release = match target {
        Some(target) => root().join("target").join(target).join("release"),
        None => root().join("target/release"),
    };
    let name = exe(CLI_BIN, triple.contains("windows"));
    let cli = out.join("cli").join(&triple);
    fs::create_dir_all(&cli).map_err(|e| format!("{}: {e}", cli.display()))?;
    copy(&release.join(&name), &cli.join(&name))?;

    // The archive is the binary plus the `google/**` import root it looks for beside itself
    // (`bundled_proto_root`); `npm/pack.mjs` adds the same tree to the npm packages.
    let stage = out.join("stage").join(&triple);
    remove_dir(&stage)?;
    fs::create_dir_all(&stage).map_err(|e| format!("{}: {e}", stage.display()))?;
    copy(&cli.join(&name), &stage.join(&name))?;
    for file in ARCHIVE_FILES {
        copy(&root().join(file), &stage.join(file))?;
    }
    copy_dir(&root().join(PROTOS), &stage.join("vendor"))?;

    let archives = out.join("archive");
    fs::create_dir_all(&archives).map_err(|e| format!("{}: {e}", archives.display()))?;
    let base = format!("{CLI_BIN}-{version}-{triple}");
    let archive = if triple.contains("windows") {
        let archive = archives.join(format!("{base}.zip"));
        remove_file(&archive)?;
        run(tool("7z")
            .current_dir(&stage)
            .arg("a")
            .arg(&archive)
            .arg("."))?;
        archive
    } else {
        let archive = archives.join(format!("{base}.tar.gz"));
        run(tool("tar")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(&stage)
            .arg("."))?;
        archive
    };
    remove_dir(&out.join("stage"))?;
    eprintln!("xtask: {}", archive.display());
    Ok(())
}

/// What the cutover used to prove by hand (ADR-066): the release is a merge and a tag once this
/// passes, so it runs every gate `ci.yml` runs, in the order a failure is cheapest to find.
fn verify() -> Result {
    run(tool("bun").args(["install", "--frozen-lockfile"]))?;
    for script in BUN_CHECKS {
        run(tool("bun").args(["run", script]))?;
    }
    codegen(&[CHECK_FLAG.to_owned()])?;
    check()?;
    cases(&[])?;
    e2e(&[])
}

fn pack(args: &[String]) -> Result {
    run(tool("node").arg(NPM_PACK).args(args))
}

fn codegen(args: &[String]) -> Result {
    let check: &[&str] = if args.iter().any(|arg| arg == CHECK_FLAG) {
        &[CHECK_FLAG]
    } else {
        &[]
    };
    run(cargo()
        .args([
            "run",
            "--locked",
            "-q",
            "-p",
            "preman-appearance",
            "--bin",
            "generate-themes",
            "--",
        ])
        .args(check))?;
    run(cargo()
        .args([
            "run",
            "--locked",
            "-q",
            "-p",
            "preman-appearance",
            "--bin",
            "site-tokens",
            "--",
        ])
        .arg(root().join(SITE_TOKENS))
        .args(check))?;
    run(tool("bun").args(["run", SCRIPT_BUNDLES]).args(check))
}

/// The repository root: this crate's parent.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives one level below the root")
        .to_path_buf()
}

fn tool(program: &str) -> Command {
    let mut command = Command::new(program);
    command.current_dir(root());
    command
}

/// The cargo that runs xtask, so every step builds with the same toolchain.
fn cargo() -> Command {
    tool(&env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned()))
}

/// npm's launchers are batch files on Windows, which `Command` does not find by bare name.
fn npm_cli() -> Command {
    tool(if cfg!(windows) { "npm.cmd" } else { "npm" })
}

fn npx() -> Command {
    tool(if cfg!(windows) { "npx.cmd" } else { "npx" })
}

fn without_colour(command: &mut Command) -> &mut Command {
    for name in COLOUR_ENV {
        command.env_remove(name);
    }
    command
}

fn run(command: &mut Command) -> Result {
    let shown = describe(command);
    eprintln!("==> {shown}");
    let status = command
        .status()
        .map_err(|e| format!("could not start `{shown}`: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("`{shown}` failed ({status})"))
    }
}

fn describe(command: &Command) -> String {
    let mut words = vec![command.get_program().to_string_lossy().into_owned()];
    words.extend(
        command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned()),
    );
    words.join(" ")
}

/// Splits an optional leading subcommand from the arguments passed through.
fn subcommand<'a>(
    args: &'a [String],
    known: &[&'a str],
    default: &'a str,
) -> (&'a str, &'a [String]) {
    match args.first() {
        Some(first) if known.contains(&first.as_str()) => (first.as_str(), &args[1..]),
        _ => (default, args),
    }
}

fn flag<'a>(args: &'a [String], name: &str) -> Result<Option<&'a str>> {
    match args.iter().position(|arg| arg == name) {
        None => Ok(None),
        Some(at) => args
            .get(at + 1)
            .map(|value| Some(value.as_str()))
            .ok_or_else(|| format!("{name} needs a value")),
    }
}

/// What `desktop package` asks Tauri for; a bundle format builds only on its own OS (ADR-023, ADR-024).
fn bundles() -> Result<&'static str> {
    match env::consts::OS {
        "macos" => Ok("app,dmg"),
        "linux" => Ok("deb,appimage"),
        "windows" => Ok("nsis"),
        other => Err(format!("no Tauri bundle for {other}")),
    }
}

fn host_triple() -> Result<String> {
    let rustc = env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned());
    let output = Command::new(&rustc)
        .arg("-vV")
        .output()
        .map_err(|e| format!("could not start `{rustc} -vV`: {e}"))?;
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .map(str::to_owned)
        .ok_or_else(|| format!("`{rustc} -vV` printed no host"))
}

fn exe(name: &str, windows: bool) -> String {
    if windows {
        format!("{name}.exe")
    } else {
        name.to_owned()
    }
}

fn copy(from: &Path, to: &Path) -> Result {
    fs::copy(from, to)
        .map(drop)
        .map_err(|e| format!("copy {} -> {}: {e}", from.display(), to.display()))
}

fn copy_dir(from: &Path, to: &Path) -> Result {
    fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let entries = fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", from.display()))?;
        let path = entry.path();
        let target = to.join(entry.file_name());
        if path.is_dir() {
            copy_dir(&path, &target)?;
        } else {
            copy(&path, &target)?;
        }
    }
    Ok(())
}

fn remove_dir(path: &Path) -> Result {
    match fs::remove_dir_all(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("{}: {e}", path.display()))
        }
        _ => Ok(()),
    }
}

fn remove_file(path: &Path) -> Result {
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("{}: {e}", path.display()))
        }
        _ => Ok(()),
    }
}
