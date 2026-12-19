//! `packages/cli/src/main.ts`: argv in, one command run, an exit code out.

use std::io::Write;
use std::sync::Arc;

use indexmap::IndexMap;
use preman_api::command::{CopySelectionArgs, copy_selection};
use preman_api::environments::{read_environment, write_environment_value};
use preman_api::import::{PlanImportArgs, apply_import_plan, plan_import};
use preman_api::inspect::describe_workspace;
use preman_api::lint::lint_workspace;
use preman_api::migrate::{MigrateArgs, list_cloud_workspaces, migrate_cloud_workspace};
use preman_api::selection::EnvironmentChoice;
use preman_api::spec_check::check_specs;
use preman_api::specs::{describe_specs, link_checkout, unlink_specs};
use preman_errors::{Exit, PremanError};
use preman_protobuf::jsval::{js_trim, number_to_string};
use preman_report::RunReport;
use preman_runner::{
    AbortSignal, RunEventSink, RunPorts, RunSelectionArgs, SharedFaker, SqlWrites, StreamDeadline,
    run_selection,
};
use preman_tls::certs::TlsCertInput;
use preman_workspace::discover::find_workspace;
use preman_workspace::paths::node_id_for;
use regex::Regex;

use crate::args::{FLOW_COMMAND, MOCK_COMMAND, Parsed, parse_args};
use crate::color::{bold, yellow};
use crate::desktop::open_in_app;
use crate::history::Recording;
use crate::import::{
    fence_error, import_format, is_import_format, pasted_text, resolve_destination,
};
use crate::progress::ProgressWriter;
use crate::prompt::InteractiveSelection;
use crate::render::command::render_command;
use crate::render::env::{render_environment, render_environment_set};
use crate::render::import::{ImportReport, render_import};
use crate::render::lint::render_lint;
use crate::render::list::render_list;
use crate::render::migrate::{render_migration, render_workspace_list};
use crate::render::protos::{render_check, render_link_write, render_specs, render_unlink};
use crate::reporters::{
    Reporter, has_human_reporter, render_reports, reporter_names, resolve_reporter_targets,
};
use crate::stream::{StreamPrinter, cancel_on_interrupt};

pub const VERSION: &str = env!("PREMAN_CLI_VERSION");
const DEFAULT_REQUEST_TIMEOUT_MS: u64 = 600_000;
const DEFAULT_SCRIPT_TIMEOUT_MS: u64 = 5_000;
const DEFAULT_RUN_TIMEOUT_MS: u64 = 0;
const TIMEOUT_DEPRECATION: &str =
    "--timeout now means the whole-run budget; use --timeout-request for the per-call deadline";
const END_OF_FLAGS: &str = "--";
const IMPORT_COMMAND: &str = "import";
const USAGE_HINT: &str = "run `preman --help` for usage";
const HELP_TEMPLATE: &str = include_str!("help.txt");

pub fn out(text: &str) {
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(text.as_bytes());
    let _ = stdout.flush();
}

pub fn err(text: &str) {
    let mut stderr = std::io::stderr().lock();
    let _ = stderr.write_all(text.as_bytes());
    let _ = stderr.flush();
}

/// `HELP`: the template literal in `main.ts`, its interpolations filled in.
pub fn help() -> String {
    let bolded = Regex::new(r#"\$\{pc\.bold\("([^"]*)"\)\}"#)
        .map(|re| {
            re.replace_all(HELP_TEMPLATE, |caps: &regex::Captures<'_>| bold(&caps[1]))
                .into_owned()
        })
        .unwrap_or_else(|_| HELP_TEMPLATE.to_string());
    bolded
        .replace(
            "${DEFAULT_REQUEST_TIMEOUT_MS}",
            &DEFAULT_REQUEST_TIMEOUT_MS.to_string(),
        )
        .replace(
            "${DEFAULT_SCRIPT_TIMEOUT_MS}",
            &DEFAULT_SCRIPT_TIMEOUT_MS.to_string(),
        )
        .replace("${reporterNames().join(\", \")}", &reporter_names())
}

fn parse_vars(entries: &[String]) -> Result<IndexMap<String, String>, PremanError> {
    let mut vars = IndexMap::new();
    for entry in entries {
        match entry.find('=') {
            Some(at) if at > 0 => {
                vars.insert(entry[..at].to_string(), entry[at + 1..].to_string());
            }
            _ => {
                return Err(PremanError::new(format!(
                    "invalid --var \"{entry}\"; expected key=value"
                )));
            }
        }
    }
    Ok(vars)
}

/// `Number.parseInt(raw, 10)` that survives `String(ms) === raw.trim()`: only a canonical decimal
/// integer does.
fn canonical_integer(raw: &str) -> Option<f64> {
    let trimmed = js_trim(raw);
    let digits = trimmed.strip_prefix('-').unwrap_or(trimmed);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: f64 = trimmed.parse().ok()?;
    (number_to_string(n) == trimmed).then_some(n)
}

/// A whole number of milliseconds; JS numbers past `u64::MAX` saturate, as no budget gets there.
fn as_ms(n: f64) -> u64 {
    // INFALLIBLE: `as` saturates a float into range, and n is a non-negative integer here.
    n as u64
}

fn parse_positive_integer(raw: &str, flag: &str) -> Result<u64, PremanError> {
    match canonical_integer(raw) {
        Some(n) if n > 0.0 => Ok(as_ms(n)),
        _ => Err(PremanError::new(format!(
            "invalid {flag} \"{raw}\"; expected a positive integer"
        ))),
    }
}

fn parse_timeout(raw: Option<&str>, flag: &str, fallback: u64) -> Result<u64, PremanError> {
    raw.map_or(Ok(fallback), |raw| parse_positive_integer(raw, flag))
}

fn parse_budget(raw: Option<&str>, flag: &str) -> Result<u64, PremanError> {
    let Some(raw) = raw else {
        return Ok(DEFAULT_RUN_TIMEOUT_MS);
    };
    match canonical_integer(raw) {
        Some(n) if n >= 0.0 => Ok(as_ms(n)),
        _ => Err(PremanError::new(format!(
            "invalid {flag} \"{raw}\"; expected a non-negative integer"
        ))),
    }
}

struct Timeouts {
    run_ms: u64,
    request_ms: u64,
    script_ms: u64,
    warning: Option<&'static str>,
}

/// `--timeout` alone keeps its old meaning, the per-call deadline, and says it is deprecated.
fn resolve_timeouts(values: &Parsed) -> Result<Timeouts, PremanError> {
    let script_ms = parse_timeout(
        values.string("timeout-script"),
        "--timeout-script",
        DEFAULT_SCRIPT_TIMEOUT_MS,
    )?;
    let timeout = values.string("timeout");
    let request = values.string("timeout-request");
    if request.is_none() && timeout.is_some() {
        return Ok(Timeouts {
            run_ms: DEFAULT_RUN_TIMEOUT_MS,
            request_ms: parse_timeout(timeout, "--timeout", DEFAULT_REQUEST_TIMEOUT_MS)?,
            script_ms,
            warning: Some(TIMEOUT_DEPRECATION),
        });
    }
    Ok(Timeouts {
        run_ms: parse_budget(timeout, "--timeout")?,
        request_ms: parse_timeout(request, "--timeout-request", DEFAULT_REQUEST_TIMEOUT_MS)?,
        script_ms,
        warning: None,
    })
}

fn owned(value: Option<&str>) -> Option<String> {
    value.map(str::to_string)
}

pub(crate) fn environment_choice(values: &Parsed) -> EnvironmentChoice {
    values
        .string("env")
        .map_or(EnvironmentChoice::Unchosen, |name| {
            EnvironmentChoice::Named(name.to_string())
        })
}

fn tls_choice(values: &Parsed) -> Option<bool> {
    if values.flag("tls") {
        Some(true)
    } else if values.flag("plaintext") {
        Some(false)
    } else {
        None
    }
}

fn tls_certs(values: &Parsed) -> TlsCertInput {
    TlsCertInput {
        extra_ca_certs: owned(values.string("ssl-extra-ca-certs")),
        client_cert: owned(values.string("ssl-client-cert")),
        client_key: owned(values.string("ssl-client-key")),
        client_passphrase: owned(values.string("ssl-client-passphrase")),
        insecure: values.flag("insecure").then_some(true),
    }
}

pub(crate) fn selector(rest: &[String]) -> Option<String> {
    (!rest.is_empty()).then(|| rest.join(" "))
}

fn cwd() -> String {
    std::env::current_dir()
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn warn(warning: &str) {
    err(&format!("{}\n", yellow(&format!("warn: {warning}"))));
}

fn runtime() -> Result<tokio::runtime::Runtime, PremanError> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| PremanError::new(e.to_string()))
}

/// `main(argv)`: the exit code of one command, or the error `bin.ts` prints.
pub fn main(argv: &[String]) -> Result<Exit, PremanError> {
    let values = match parse_args(argv) {
        Ok(values) => values,
        Err(cause) => {
            let unfenced = argv.first().is_some_and(|a| a == IMPORT_COMMAND)
                && !argv.iter().any(|a| a == END_OF_FLAGS);
            if unfenced {
                return Err(fence_error());
            }
            return Err(PremanError::new(cause).with_details([USAGE_HINT]));
        }
    };

    if values.flag("version") {
        out(&format!("{VERSION}\n"));
        return Ok(Exit::Ok);
    }
    if values.flag("help")
        && values
            .positionals
            .first()
            .is_some_and(|c| c == FLOW_COMMAND)
    {
        out(&format!("{}\n", crate::flow::help()));
        return Ok(Exit::Ok);
    }
    if values.flag("help")
        && values
            .positionals
            .first()
            .is_some_and(|c| c == MOCK_COMMAND)
    {
        out(&format!("{}\n", crate::mock::help()));
        return Ok(Exit::Ok);
    }
    if values.flag("help") || values.positionals.is_empty() {
        out(&format!("{}\n", help()));
        let bare = values.positionals.is_empty() && !values.flag("help");
        return Ok(if bare { Exit::Cli } else { Exit::Ok });
    }
    if values.flag("tls") && values.flag("plaintext") {
        return Err(PremanError::new(
            "--tls and --plaintext are mutually exclusive",
        ));
    }

    let dir = values.string("dir").map_or_else(cwd, str::to_string);
    let json = values.flag("json");
    let verbose = values.flag("verbose");
    let (command, rest) = values
        .positionals
        .split_first()
        .map_or(("", &[][..]), |(c, r)| (c.as_str(), r));

    match command {
        "list" => {
            out(&format!(
                "{}\n",
                render_list(&describe_workspace(&dir)?, json, verbose)
            ));
            Ok(Exit::Ok)
        }
        "lint" => {
            let report = lint_workspace(&dir)?;
            out(&format!("{}\n", render_lint(&report, json, verbose)));
            let failed = report.errors > 0 || (values.flag("strict") && report.warnings > 0);
            Ok(if failed { Exit::Cli } else { Exit::Ok })
        }
        "env" => env_command(&values, &dir, rest, json),
        "protos" => protos_command(&values, &dir, rest, json),
        "import" => import_command(&values, argv, &dir, rest, json),
        "copy" => {
            let args = CopySelectionArgs {
                dir,
                selector: selector(rest),
                env: environment_choice(&values),
                url: owned(values.string("url")),
                tls: tls_choice(&values),
                tls_certs: tls_certs(&values),
                cert_base_dir: cwd(),
                vars: parse_vars(values.strings("var"))?,
                working_dir: owned(values.string("working-dir")),
                insecure_file_read: values.flag("insecure-file-read"),
                draft: None,
            };
            let copy = copy_selection(&args, Some(&InteractiveSelection), &mut SharedFaker)?;
            if !json {
                copy.warnings.iter().for_each(|w| warn(w));
            }
            out(&format!("{}\n", render_command(&copy.plan, json)));
            Ok(Exit::Ok)
        }
        "migrate" => migrate_command(&values, json),
        "run" => run_command(&values, &dir, rest, json, verbose),
        FLOW_COMMAND => crate::flow::command(&values, &dir, rest, json, verbose),
        MOCK_COMMAND => crate::mock::command(&values, &dir, rest, json),
        "open" => {
            let root = open_in_app(rest.first().map_or(dir.as_str(), String::as_str))?;
            out(&format!("opened {root} in preman\n"));
            Ok(Exit::Ok)
        }
        _ => {
            Err(PremanError::new(format!("unknown command \"{command}\""))
                .with_details([USAGE_HINT]))
        }
    }
}

fn env_command(
    values: &Parsed,
    dir: &str,
    rest: &[String],
    json: bool,
) -> Result<Exit, PremanError> {
    let sub = rest.first().map_or("show", String::as_str);
    match sub {
        "show" => {
            let env = read_environment(dir, values.string("env"))?;
            out(&format!("{}\n", render_environment(&env, json)));
            Ok(Exit::Ok)
        }
        "set" => {
            let (Some(key), Some(_)) = (rest.get(1), rest.get(2)) else {
                return Err(PremanError::new("usage: preman env set <key> <value>"));
            };
            let value = rest[2..].join(" ");
            let write = write_environment_value(dir, values.string("env"), key, &value)?;
            out(&format!("{}\n", render_environment_set(&write, json)));
            Ok(Exit::Ok)
        }
        _ => Err(
            PremanError::new(format!("unknown env subcommand \"{sub}\""))
                .with_details(["expected `show` or `set`"]),
        ),
    }
}

fn protos_command(
    values: &Parsed,
    dir: &str,
    rest: &[String],
    json: bool,
) -> Result<Exit, PremanError> {
    let sub = rest.first().map_or("show", String::as_str);
    match sub {
        "show" if values.flag("check") => {
            let check = check_specs(dir)?;
            out(&format!("{}\n", render_check(&check, json)));
            Ok(if check.fails() { Exit::Cli } else { Exit::Ok })
        }
        "show" => {
            out(&format!("{}\n", render_specs(&describe_specs(dir)?, json)));
            Ok(Exit::Ok)
        }
        "link" => {
            let (Some(name), Some(target)) = (rest.get(1), rest.get(2)) else {
                return Err(PremanError::new(
                    "usage: preman protos link <name> <path-to-checkout>",
                )
                .with_details(["run `preman protos` to see which links are missing"]));
            };
            let link = link_checkout(name, target, values.flag("repoint"))?;
            // The link is written either way; what it is worth is whether the specs through it
            // compile, so that is the count and the exit code (record 087).
            let check = match find_workspace(dir) {
                None => None,
                Some(_) => Some(check_specs(dir)?),
            };
            out(&format!(
                "{}\n",
                render_link_write(&link, check.as_ref(), json)
            ));
            let failed = check.as_ref().is_some_and(|check| {
                check
                    .specs
                    .iter()
                    .any(|s| s.link.as_deref() == Some(link.name.as_str()) && s.failure.is_some())
            });
            Ok(if failed { Exit::Cli } else { Exit::Ok })
        }
        "unlink" => {
            let report = unlink_specs(dir, rest.get(1).map(String::as_str))?;
            out(&format!("{}\n", render_unlink(&report, json)));
            Ok(Exit::Ok)
        }
        _ => Err(
            PremanError::new(format!("unknown protos subcommand \"{sub}\""))
                .with_details(["expected `show`, `link` or `unlink`"]),
        ),
    }
}

fn import_command(
    values: &Parsed,
    argv: &[String],
    dir: &str,
    rest: &[String],
    json: bool,
) -> Result<Exit, PremanError> {
    let declared = rest
        .first()
        .filter(|w| is_import_format(w))
        .map(String::as_str);
    let words = if declared.is_some() { &rest[1..] } else { rest };
    let text = pasted_text(
        values.string("from"),
        words,
        argv.iter().any(|a| a == END_OF_FLAGS),
    )?;
    let destination = resolve_destination(dir, values.string("into"))?;
    let format = match import_format(values.string("format"))? {
        Some(format) => Some(format),
        None => import_format(declared)?,
    };
    let plan = plan_import(&PlanImportArgs {
        root: destination.root.clone(),
        text,
        format,
        parent_dir: Some(destination.dir.clone()),
    })?;
    let written = if values.flag("dry-run") {
        None
    } else {
        Some(apply_import_plan(
            &destination.root,
            &destination.dir,
            &plan,
            values.string("name"),
        )?)
    };
    let report = ImportReport {
        plan: &plan,
        name: values
            .string("name")
            .map_or_else(|| plan.name.clone(), str::to_string),
        destination: destination.path.clone(),
        file: written.map(|file| node_id_for(&destination.root, &file)),
    };
    out(&format!("{}\n", render_import(&report, json)));
    Ok(Exit::Ok)
}

fn migrate_command(values: &Parsed, json: bool) -> Result<Exit, PremanError> {
    let postman_app_data =
        preman_postman::app_data::default_postman_app_data().map_err(PremanError::new)?;
    if values.flag("list") {
        let workspaces = runtime()?.block_on(list_cloud_workspaces(&postman_app_data))?;
        out(&format!("{}\n", render_workspace_list(&workspaces, json)));
        return Ok(Exit::Ok);
    }
    let Some(workspace) = values.string("workspace") else {
        return Err(
            PremanError::new("migrate needs --workspace <id|name>").with_details([
                "run `preman migrate --list` to see what this Postman account can reach",
            ]),
        );
    };
    let Some(target) = values.string("out") else {
        return Err(PremanError::new("migrate needs --out <dir>"));
    };
    let progress = ProgressWriter::stderr();
    let args = MigrateArgs {
        workspace: workspace.to_string(),
        target: target.to_string(),
        dry_run: values.flag("dry-run"),
        on_progress: Some(progress.reporter()),
    };
    let outcome =
        runtime().and_then(|rt| rt.block_on(migrate_cloud_workspace(&postman_app_data, args)));
    progress.clear();
    out(&format!("{}\n", render_migration(&outcome?, json)));
    Ok(Exit::Ok)
}

fn run_command(
    values: &Parsed,
    dir: &str,
    rest: &[String],
    json: bool,
    verbose: bool,
) -> Result<Exit, PremanError> {
    let mut names = values.strings("reporter").to_vec();
    if json {
        names.push(Reporter::Json.name().to_string());
    }
    let reporters = resolve_reporter_targets(
        &names,
        &[
            (Reporter::Json, owned(values.string("reporter-json-export"))),
            (
                Reporter::Junit,
                owned(values.string("reporter-junit-export")),
            ),
        ],
    )?;
    let timeouts = resolve_timeouts(values)?;
    if let Some(warning) = timeouts.warning {
        warn(warning);
    }
    let iteration_count = values
        .string("iteration-count")
        .map(|raw| parse_positive_integer(raw, "--iteration-count"))
        .transpose()?
        .map(|n| u32::try_from(n).unwrap_or(u32::MAX));
    let args = RunSelectionArgs {
        dir: dir.to_string(),
        selector: selector(rest),
        env: environment_choice(values),
        url: owned(values.string("url")),
        tls: tls_choice(values),
        tls_certs: tls_certs(values),
        cert_base_dir: cwd(),
        timeout_ms: timeouts.request_ms,
        run_timeout_ms: timeouts.run_ms,
        script_timeout_ms: timeouts.script_ms,
        iteration_count,
        iteration_data: owned(values.string("iteration-data")),
        delay_request_ms: parse_budget(values.string("delay-request"), "--delay-request")?,
        vars: parse_vars(values.strings("var"))?,
        save: !values.flag("no-save"),
        prefer_descriptor: values.flag("descriptor"),
        proto: owned(values.string("proto")),
        import_paths: values.strings("import-path").to_vec(),
        reflect: values.flag("reflect"),
        bail: values.flag("bail"),
        working_dir: owned(values.string("working-dir")),
        insecure_file_read: values.flag("insecure-file-read"),
        safe_eval: values.flag("safe-eval"),
        draft: None,
        // A stream that never ends still ends a command-line run (decision 8 of plan 037).
        stream_deadline: StreamDeadline::WholeCall,
        // A terminal cannot be asked afterwards, so a SQL write is decided before it runs.
        sql_writes: if values.flag("commit") {
            SqlWrites::Commit
        } else {
            SqlWrites::RollBack
        },
    };
    // The app's history hears the run as the window would; the run itself is unchanged.
    let recording = find_workspace(dir).and_then(|ws| {
        let environment = match &args.env {
            EnvironmentChoice::Named(name) => Some(name.clone()),
            _ => None,
        };
        Recording::open(&ws.root, environment, verbose)
    });
    let history = recording.as_ref().map(Recording::sink);
    // Only a reader of the terminal is shown a stream's messages as they come.
    let sink = if has_human_reporter(&reporters) {
        Some(Arc::new(StreamPrinter::new(history, verbose)) as Arc<dyn RunEventSink>)
    } else {
        history
    };
    let signal = AbortSignal::new();
    cancel_on_interrupt(signal.clone());
    let ports = RunPorts {
        select: Some(&InteractiveSelection),
        sink,
        bodies: recording
            .as_ref()
            .map(|recording| Arc::clone(&recording.bodies)),
        signal: Some(signal),
        // A terminal has nothing to type more messages into: every stream half-closes.
        streams: None,
        // One run asks the server once: a cache across runs has nothing to share.
        reflections: None,
    };
    let run = run_selection(&args, ports);
    if let Some(recording) = recording {
        recording.finish();
    }
    let run = run?;

    if has_human_reporter(&reporters) {
        run.warnings.iter().for_each(|w| warn(w));
    }
    let result = match (&run.group, &run.outcome) {
        (Some(group), _) => RunReport::Group(group),
        (None, Some(outcome)) => RunReport::Single(outcome),
        // INFALLIBLE in practice: runSelection always returns one shape or the other.
        (None, None) => return Ok(run.exit_code),
    };
    let rendered = render_reports(result, &reporters, verbose);
    if !rendered.output.is_empty() {
        out(&format!("{}\n", rendered.output));
    }
    for (path, content) in &rendered.files {
        crate::nodefs::write_file(path, content).map_err(|cause| {
            PremanError::new(format!("could not write reporter output to \"{path}\""))
                .with_details([cause])
        })?;
    }
    if let Some(name) = values.string("save-example") {
        crate::mock::save_response_example(dir, name, run.group.is_some(), run.outcome.as_ref())?;
    }
    Ok(run.exit_code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_integer_text_when_parsed_then_only_canonical_numbers_pass() {
        assert_eq!(canonical_integer(" 42 "), Some(42.0));
        assert_eq!(canonical_integer("042"), None);
        assert_eq!(canonical_integer("+5"), None);
        assert_eq!(canonical_integer("-0"), None);
        assert_eq!(canonical_integer("1e3"), None);
        assert_eq!(canonical_integer("9007199254740993"), None);
        assert_eq!(canonical_integer("100000000000000000000"), Some(1e20));
        assert_eq!(canonical_integer("-5"), Some(-5.0));
    }

    #[test]
    fn given_bad_flags_when_parsed_then_messages_name_the_flag() {
        let error = parse_positive_integer("0", "--timeout")
            .err()
            .unwrap_or_default();
        assert_eq!(
            error.message,
            "invalid --timeout \"0\"; expected a positive integer"
        );
        let error = parse_budget(Some("-1"), "--delay-request")
            .err()
            .unwrap_or_default();
        assert_eq!(
            error.message,
            "invalid --delay-request \"-1\"; expected a non-negative integer"
        );
        let error = parse_vars(&["=x".to_string()]).err().unwrap_or_default();
        assert_eq!(error.message, "invalid --var \"=x\"; expected key=value");
        let vars = parse_vars(&["a=b=c".to_string()]).unwrap_or_default();
        assert_eq!(vars.get("a").map(String::as_str), Some("b=c"));
    }

    #[test]
    fn given_the_template_when_help_is_built_then_every_interpolation_is_filled() {
        crate::color::set_enabled(false);
        let help = help();
        assert!(
            help.starts_with("preman — run Postman-format gRPC and HTTP requests from the CLI")
        );
        assert!(!help.contains("${"));
        assert!(help.contains("(cli, json, junit)"));
        assert!(help.contains("per-call deadline (default: 600000)"));
    }
}
