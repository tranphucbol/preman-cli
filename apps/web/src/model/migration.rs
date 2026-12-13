//! The migration dialog's words and numbers: `model/migration.ts` and `MigratePane.tsx`'s report
//! lines.

use protocol::MigrationProgress;

const PRECISION: f64 = 100.0;
const DETAIL_SEPARATOR: &str = " · ";
const READS_LABEL: &str = "reads";
const MILLIS_PER_SECOND: u64 = 1000;
const RATE_LIMITED: &str = "Postman is limiting how fast this workspace can be read.";

const PHASE_MESSAGES: [(&str, &str); 6] = [
    ("connecting", "Asking Postman Desktop for a token…"),
    ("reading-workspace", "Reading the workspace…"),
    ("reading-collections", "Reading collections…"),
    ("reading-environments", "Reading environments…"),
    ("converting", "Converting to workspace files…"),
    ("writing", "Writing files…"),
];

/// What contains things first, then the things themselves.
const KIND_LABELS: [(&str, &str, &str); 5] = [
    ("collection", "collection", "collections"),
    ("folder", "folder", "folders"),
    ("environment", "environment", "environments"),
    ("grpc-request", "gRPC request", "gRPC requests"),
    ("http-request", "HTTP request", "HTTP requests"),
];

/// `barScale`: the fill, floored to whole percents so it never claims more than was done.
#[expect(clippy::cast_precision_loss, reason = "counts are far below 2^53")]
pub fn bar_scale(done: u64, total: Option<u64>) -> f64 {
    match total {
        Some(total) if total > 0 => ((done as f64 / total as f64 * PRECISION).floor() / PRECISION).min(1.0),
        _ => 1.0,
    }
}

pub fn phase_message<'a>(phase: &str, fallback: &'a str) -> &'a str {
    PHASE_MESSAGES
        .iter()
        .find(|(known, _)| *known == phase)
        .map_or(fallback, |(_, message)| message)
}

/// `progressDetail`: `12 of 41 · 327 reads`, or only the reads before the total is known.
pub fn progress_detail(progress: &MigrationProgress) -> String {
    let reads = format!("{} {READS_LABEL}", progress.calls);
    match progress.total {
        Some(total) => format!("{} of {total}{DETAIL_SEPARATOR}{reads}", progress.done),
        None => reads,
    }
}

/// While Postman's rate limit holds the reads back, what the dialog says about it: the wait
/// rounded up to whole seconds, so it never says a retry is sooner than it is.
pub fn rate_limit_notice(progress: &MigrationProgress) -> Option<String> {
    let waiting = progress.rate_limited_ms?;
    let seconds = waiting.div_ceil(MILLIS_PER_SECOND).max(1);
    Some(format!("{RATE_LIMITED} Trying again in {seconds} s."))
}

fn label(kind: &str, count: u64) -> String {
    match KIND_LABELS.iter().find(|(known, ..)| *known == kind) {
        Some((_, one, many)) => format!("{count} {}", if count == 1 { one } else { many }),
        None => format!("{count} {kind}"),
    }
}

/// `countLines`: the counted kinds in report order, then any kind this file does not know; a
/// zero is left out.
pub fn count_lines(counts: &serde_json::Map<String, serde_json::Value>) -> Vec<String> {
    let count = |kind: &str| counts.get(kind).and_then(serde_json::Value::as_u64).unwrap_or(0);
    let known = KIND_LABELS
        .iter()
        .map(|(kind, ..)| *kind)
        .filter(|kind| count(kind) > 0);
    let rest = counts
        .keys()
        .map(String::as_str)
        .filter(|kind| !KIND_LABELS.iter().any(|(known, ..)| known == kind) && count(kind) > 0);
    known.chain(rest).map(|kind| label(kind, count(kind))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_progress_when_scaled_then_the_bar_floors_and_caps() {
        assert!((bar_scale(1, Some(3)) - 0.33).abs() < 1e-9);
        assert!((bar_scale(5, Some(3)) - 1.0).abs() < 1e-9);
        assert!((bar_scale(0, None) - 1.0).abs() < 1e-9);
        assert!((bar_scale(0, Some(0)) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn given_progress_when_described_then_the_typescript_copy_comes_back() {
        let progress = |total| MigrationProgress {
            phase: "reading-collections".to_owned(),
            done: 12,
            total,
            calls: 327,
            rate_limited_ms: None,
        };
        assert_eq!(progress_detail(&progress(Some(41))), "12 of 41 · 327 reads");
        assert_eq!(progress_detail(&progress(None)), "327 reads");
        assert_eq!(phase_message("writing", "x"), "Writing files…");
        assert_eq!(phase_message("unheard-of", "x"), "x");
    }

    #[test]
    fn given_a_rate_limited_read_when_described_then_the_wait_rounds_up_to_seconds() {
        let progress = |rate_limited_ms| MigrationProgress {
            phase: "reading-collections".to_owned(),
            done: 12,
            total: Some(41),
            calls: 327,
            rate_limited_ms,
        };
        assert_eq!(rate_limit_notice(&progress(None)), None);
        let said = |ms| rate_limit_notice(&progress(Some(ms))).unwrap_or_default();
        assert_eq!(
            said(4_001),
            "Postman is limiting how fast this workspace can be read. Trying again in 5 s."
        );
        assert!(said(8_000).ends_with("in 8 s."));
        assert!(said(0).ends_with("in 1 s."));
    }

    #[test]
    fn given_counts_when_listed_then_known_kinds_lead_and_zeros_drop() {
        let counts = serde_json::json!({"http-request": 3, "mystery": 2, "collection": 1, "folder": 0});
        let counts = counts.as_object().cloned().unwrap_or_default();
        assert_eq!(
            count_lines(&counts),
            vec!["1 collection", "3 HTTP requests", "2 mystery"]
        );
    }
}
