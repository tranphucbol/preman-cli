//! `render/migrate.ts`: a migration's progress line, its workspace list and its report.

use std::time::Duration;

use preman_api::migrate::{CloudWorkspaceView, MigrationOutcome};
use preman_postman::progress::{MigrationPhase, MigrationProgress};

use super::to_json;
use crate::color::{cyan, dim, yellow};
use crate::text::{js_sorted, pad_end, pad_start};

const KIND_LABELS: [(&str, &str, &str); 5] = [
    ("collection", "collection", "collections"),
    ("folder", "folder", "folders"),
    ("environment", "environment", "environments"),
    ("grpc-request", "gRPC request", "gRPC requests"),
    ("http-request", "HTTP request", "HTTP requests"),
];
const HEADLINE_KINDS: [&str; 3] = ["collection", "folder", "environment"];
const REQUEST_KINDS: [&str; 2] = ["grpc-request", "http-request"];
const GRPC_KIND: &str = "grpc-request";
/// The cloud hands over a path to the .proto, not the file, and a descriptor cut short (ADR 033),
/// so a migrated gRPC request sends only where that path is on this machine; this says what to do
/// where it is not, rather than leaving it to the help text (record 089).
const GRPC_GUIDANCE: [&str; 3] = [
    "gRPC requests read the .proto Postman recorded; the cloud's descriptor is usually cut short.",
    "Where that file is not here, try one with `preman run <request> --proto <file> [--import-path <dir>]`,",
    "then pick the method in the app to keep it; `preman protos --check` compiles what is declared.",
];

/// `PHASE_WIDTH`: the longest label, so the bar beside it does not jitter.
const PHASE_WIDTH: usize = 20;
const BAR_WIDTH: usize = 20;
const BAR_FILLED: &str = "█";
const BAR_EMPTY: &str = "░";
const PERCENT: usize = 100;
const PERCENT_WIDTH: usize = 4;
/// Below this there is no room for a bar, so the line is counts alone.
const MIN_COLUMNS: usize = 60;
const MILLIS_PER_SECOND: u128 = 1000;
const RATE_LIMITED_NOTE: &str = "Postman is rate limiting, retrying in";

fn phase_label(phase: MigrationPhase) -> &'static str {
    match phase {
        MigrationPhase::Connecting => "connecting",
        MigrationPhase::ReadingWorkspace => "reading workspace",
        MigrationPhase::ReadingCollections => "reading collections",
        MigrationPhase::ReadingEnvironments => "reading environments",
        MigrationPhase::Converting => "converting",
        MigrationPhase::Writing => "writing files",
    }
}

fn plural(count: usize, singular: &str, plural: &str) -> String {
    format!("{count} {}", if count == 1 { singular } else { plural })
}

fn labelled(kind: &str, count: usize) -> String {
    match KIND_LABELS.iter().find(|(k, _, _)| *k == kind) {
        Some((_, one, many)) => plural(count, one, many),
        None => plural(count, kind, kind),
    }
}

/// Floor, not round: a full bar never sits beside a percentage that is not 100. In floats, as JS
/// divides, so a quotient that lands a hair under a whole number floors the same way.
fn filled(done: usize, total: usize, width: usize) -> usize {
    if total == 0 {
        return width;
    }
    let share = (done as f64 / total as f64) * width as f64;
    // INFALLIBLE: done never exceeds total, so the share is within 0..=width.
    share.floor() as usize
}

/// One line of progress, for a terminal `columns` wide, saying so while Postman's rate limit
/// holds the reads back.
pub fn render_progress(progress: &MigrationProgress, columns: usize) -> String {
    let line = progress_line(progress, columns);
    match progress.rate_limited {
        Some(wait) => format!("{line}  {}", yellow(&rate_limit_note(wait))),
        None => line,
    }
}

/// The wait rounded up to whole seconds, so it never says a retry is sooner than it is.
fn rate_limit_note(wait: Duration) -> String {
    let seconds = wait.as_millis().div_ceil(MILLIS_PER_SECOND).max(1);
    format!("{RATE_LIMITED_NOTE} {seconds}s")
}

fn progress_line(progress: &MigrationProgress, columns: usize) -> String {
    let label = pad_end(phase_label(progress.phase), PHASE_WIDTH);
    let reads = dim(&plural(progress.calls, "read", "reads"));
    let Some(total) = progress.total else {
        return format!("  {label}  {reads}");
    };
    let counts = format!("{}/{total}", progress.done);
    if columns < MIN_COLUMNS {
        return format!("  {label}  {counts}  {reads}");
    }
    let cells = filled(progress.done, total, BAR_WIDTH).min(BAR_WIDTH);
    let bar = format!(
        "{}{}",
        BAR_FILLED.repeat(cells),
        BAR_EMPTY.repeat(BAR_WIDTH - cells)
    );
    let percent = pad_start(
        &format!("{}%", filled(progress.done, total, PERCENT)),
        PERCENT_WIDTH,
    );
    format!("  {label}  {} {percent}  {counts}  {reads}", cyan(&bar))
}

pub fn render_workspace_list(workspaces: &[CloudWorkspaceView], json: bool) -> String {
    if json {
        return to_json(workspaces);
    }
    if workspaces.is_empty() {
        return yellow("no cloud workspaces are visible to this Postman account");
    }
    workspaces
        .iter()
        .map(|w| format!("  {} {}", cyan(&w.name), dim(&w.id)))
        .collect::<Vec<_>>()
        .join("\n")
}

fn skipped_lines(outcome: &MigrationOutcome) -> Vec<String> {
    if outcome.skipped.is_empty() {
        return Vec::new();
    }
    let mut unique: Vec<String> = Vec::new();
    for item in &outcome.skipped {
        if !unique.contains(&item.kind) {
            unique.push(item.kind.clone());
        }
    }
    let kinds: Vec<&str> = js_sorted(&unique).into_iter().map(String::as_str).collect();
    std::iter::once(format!(
        "  {} {}",
        yellow(&format!("{} skipped", outcome.skipped.len())),
        dim(&format!("({})", kinds.join(", ")))
    ))
    .chain(
        outcome
            .skipped
            .iter()
            .map(|item| format!("      {}", dim(&item.path))),
    )
    .collect()
}

pub fn render_migration(outcome: &MigrationOutcome, json: bool) -> String {
    if json {
        return to_json(outcome);
    }
    let count = |kind: &str| outcome.counts.get(kind).copied().unwrap_or(0);
    let headline: Vec<String> = HEADLINE_KINDS
        .iter()
        .filter(|k| count(k) > 0)
        .map(|k| labelled(k, count(k)))
        .collect();
    let verb = if outcome.dry_run {
        "Would migrate"
    } else {
        "Migrated"
    };
    let what = if headline.is_empty() {
        "nothing".to_string()
    } else {
        headline.join(", ")
    };
    let mut lines = vec![format!("{verb} {what} into {}", outcome.root)];
    lines.extend(
        REQUEST_KINDS
            .iter()
            .filter(|k| count(k) > 0)
            .map(|k| format!("  {}", labelled(k, count(k)))),
    );
    lines.extend(skipped_lines(outcome));
    if count(GRPC_KIND) > 0 {
        lines.push(String::new());
        lines.extend(GRPC_GUIDANCE.iter().map(|line| format!("  {}", dim(line))));
    }
    if outcome.dry_run {
        lines.push(String::new());
        lines.extend(outcome.files.iter().map(|f| format!("  {}", dim(f))));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progress(total: Option<usize>, done: usize) -> MigrationProgress {
        MigrationProgress {
            phase: MigrationPhase::ReadingCollections,
            done,
            total,
            calls: 1,
            rate_limited: None,
        }
    }

    #[test]
    fn given_a_rate_limited_read_when_rendered_then_the_line_says_when_it_retries() {
        crate::color::set_enabled(false);
        let limited = MigrationProgress {
            rate_limited: Some(Duration::from_millis(1_500)),
            ..progress(Some(4), 1)
        };
        assert_eq!(
            render_progress(&limited, 40),
            "  reading collections   1/4  1 read  Postman is rate limiting, retrying in 2s"
        );
    }

    #[test]
    fn given_progress_when_rendered_then_bar_and_counts_follow_the_width() {
        crate::color::set_enabled(false);
        assert_eq!(
            render_progress(&progress(None, 0), 80),
            "  reading collections   1 read"
        );
        assert_eq!(
            render_progress(&progress(Some(4), 1), 40),
            "  reading collections   1/4  1 read"
        );
        assert_eq!(
            render_progress(&progress(Some(4), 1), 80),
            "  reading collections   █████░░░░░░░░░░░░░░░  25%  1/4  1 read"
        );
        assert!(render_progress(&progress(Some(0), 0), 80).contains("████████████████████ 100%"));
    }

    fn migrated(kinds: &[(&str, usize)]) -> MigrationOutcome {
        MigrationOutcome {
            root: "/tmp/out".to_owned(),
            workspace_id: "ws-1".to_owned(),
            workspace_name: "Payments".to_owned(),
            dry_run: false,
            counts: kinds.iter().map(|(k, n)| ((*k).to_owned(), *n)).collect(),
            skipped: Vec::new(),
            files: Vec::new(),
        }
    }

    #[test]
    fn given_migrated_grpc_requests_when_reported_then_the_way_to_a_proto_is_named() {
        crate::color::set_enabled(false);

        let grpc = render_migration(&migrated(&[("collection", 1), ("grpc-request", 2)]), false);
        let http = render_migration(&migrated(&[("collection", 1), ("http-request", 2)]), false);

        assert!(grpc.contains("--proto <file>"), "{grpc}");
        assert!(grpc.contains("preman protos --check"), "{grpc}");
        assert!(!http.contains("--proto"), "{http}");
    }

    #[test]
    fn given_migrated_grpc_requests_when_reported_then_the_recorded_proto_is_what_they_read() {
        crate::color::set_enabled(false);

        let grpc = render_migration(&migrated(&[("collection", 1), ("grpc-request", 2)]), false);

        assert!(grpc.contains("the .proto Postman recorded"), "{grpc}");
        assert!(
            !grpc.contains("run from their embedded descriptor"),
            "{grpc}"
        );
    }
}
