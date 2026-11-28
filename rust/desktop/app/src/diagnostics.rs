//! `main/diagnostics.ts`: the one log file and the engine's output tail (repo ADRs 035, 036).
//!
//! The shell is the log's only writer. An engine process tags each line it writes to stderr with
//! the level it meant (`<preman:warn>…`), the shell reads the tag off and writes the line at that
//! level with the engine's name in front. Every line also goes to the shell's own stderr.

use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

pub const LOG_FILE: &str = "preman.log";
const LOG_ROTATED: &str = "preman.log.1";
const LOG_MAX_BYTES: u64 = 2 * 1024 * 1024;
/// How much of an engine's output a failure report carries, and how long one line may be.
pub const HOST_OUTPUT_LINES: usize = 200;
pub const HOST_OUTPUT_LINE_LIMIT: usize = 4 * 1024;
const LEVEL_WIDTH: usize = 5;
const LOG_TAG_OPEN: &str = "<preman:";
const LOG_TAG_CLOSE: &str = ">";
/// Where the log lives on macOS, under the home directory, as Electron's `app.getPath("logs")`.
#[cfg(target_os = "macos")]
const MACOS_LOGS: [&str; 2] = ["Library", "Logs"];
/// Elsewhere Electron's `logs` is `userData/logs`.
const LOGS_DIR: &str = "logs";

/// `LOG_LEVELS`: `info` is the app working, `warn` something wrong while it carried on, `error`
/// an operation that failed, `fatal` a process that is not coming back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Info,
    Warn,
    Error,
    Fatal,
}

const LEVELS: [Level; 4] = [Level::Info, Level::Warn, Level::Error, Level::Fatal];

impl Level {
    pub fn name(self) -> &'static str {
        match self {
            Level::Info => "info",
            Level::Warn => "warn",
            Level::Error => "error",
            Level::Fatal => "fatal",
        }
    }

    fn column(self) -> String {
        format!("{:<LEVEL_WIDTH$}", self.name().to_uppercase())
    }

    fn named(name: &str) -> Option<Level> {
        LEVELS.into_iter().find(|level| level.name() == name)
    }

    fn from_column(column: &str) -> Option<Level> {
        LEVELS
            .into_iter()
            .find(|level| level.name().to_uppercase() == column.trim_end())
    }
}

/// `tagLine`: how an engine marks a line for the shell.
pub fn tag_line(level: Level, line: &str) -> String {
    format!("{LOG_TAG_OPEN}{}{LOG_TAG_CLOSE}{line}", level.name())
}

/// `readTaggedLine`: the level an engine meant and what it said. Anything not exactly a known
/// level between the delimiters is left alone, tag and all, at `info`.
pub fn read_tagged_line(line: &str) -> (Level, &str) {
    let Some(rest) = line.strip_prefix(LOG_TAG_OPEN) else {
        return (Level::Info, line);
    };
    let Some(close) = rest.find(LOG_TAG_CLOSE) else {
        return (Level::Info, line);
    };
    match Level::named(&rest[..close]) {
        Some(level) => (level, &rest[close + LOG_TAG_CLOSE.len()..]),
        None => (Level::Info, line),
    }
}

/// `Date.prototype.toISOString` for a time in milliseconds since the epoch.
pub fn iso_time(ms: u128) -> String {
    let millis = ms % 1000;
    let seconds = ms / 1000;
    let (days, of_day) = ((seconds / 86_400) as i64, seconds % 86_400);
    // Howard Hinnant's days-to-civil, for the proleptic Gregorian calendar.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{millis:03}Z",
        of_day / 3600,
        of_day / 60 % 60,
        of_day % 60
    )
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis())
}

/// `logs` for a profile: Electron's place for the real one, `<profile>/logs` for a throwaway one.
pub fn log_directory(profile: &Path, throwaway: bool, home: Option<&Path>) -> PathBuf {
    #[cfg(target_os = "macos")]
    if !throwaway && let Some(home) = home {
        return MACOS_LOGS
            .iter()
            .fold(home.to_path_buf(), |dir, part| dir.join(part))
            .join(crate::store::APP_DIR);
    }
    let _ = (throwaway, home);
    profile.join(LOGS_DIR)
}

/// One line read back from the log: `parseLog`'s `LogRecord`, with the time as written.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LogRecord {
    pub at: String,
    pub level: Level,
    pub text: String,
}

/// `parseLog`: records by their stamp and level column; a line with neither continues the one
/// before, and one before any record is dropped. The last `limit`.
pub fn parse_log(contents: &str, limit: usize) -> Vec<LogRecord> {
    let mut records: Vec<LogRecord> = Vec::new();
    for raw in contents.split('\n').map(|line| line.strip_suffix('\r').unwrap_or(line)) {
        if raw.is_empty() {
            continue;
        }
        let parsed = raw.split_once(' ').and_then(|(stamp, rest)| {
            let column = rest.get(..LEVEL_WIDTH).unwrap_or(rest);
            let level = Level::from_column(column)?;
            stamped(stamp)?;
            let text = rest.get(LEVEL_WIDTH + 1..).unwrap_or_default();
            Some(LogRecord {
                at: stamp.to_owned(),
                level,
                text: text.to_owned(),
            })
        });
        match parsed {
            Some(record) => records.push(record),
            None => {
                if let Some(previous) = records.last_mut() {
                    previous.text.push('\n');
                    previous.text.push_str(raw);
                }
            }
        }
    }
    let skip = records.len().saturating_sub(limit);
    records.split_off(skip)
}

/// Whether `stamp` reads as the ISO time `write` puts first.
fn stamped(stamp: &str) -> Option<()> {
    let bytes = stamp.as_bytes();
    let shape = bytes.len() >= 20
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[10] == b'T'
        && bytes[13] == b':'
        && stamp.ends_with('Z');
    shape.then_some(())
}

pub struct Diagnostics {
    directory: PathBuf,
    log_file: PathBuf,
}

impl Diagnostics {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            log_file: directory.join(LOG_FILE),
            directory,
        }
    }

    pub fn log_file(&self) -> &Path {
        &self.log_file
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// Stamped, to stderr, and appended to the file; a log that cannot be written never takes the
    /// app down with it.
    pub fn write(&self, level: Level, line: &str) {
        let stamped = format!("{} {} {line}\n", iso_time(now_ms()), level.column());
        eprint!("{stamped}");
        let _ = self.append(&stamped);
    }

    fn append(&self, stamped: &str) -> std::io::Result<()> {
        fs::create_dir_all(&self.directory)?;
        if fs::metadata(&self.log_file).is_ok_and(|meta| meta.len() >= LOG_MAX_BYTES) {
            let rotated = self.directory.join(LOG_ROTATED);
            let _ = fs::remove_file(&rotated);
            fs::rename(&self.log_file, rotated)?;
        }
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log_file)?
            .write_all(stamped.as_bytes())
    }

    pub fn read_tail(&self, limit: usize) -> Vec<LogRecord> {
        fs::read_to_string(&self.log_file)
            .map(|contents| parse_log(&contents, limit))
            .unwrap_or_default()
    }
}

/// `OutputTail`: an engine's last lines, whole lines only, each cut at the limit.
#[derive(Default)]
pub struct OutputTail {
    kept: VecDeque<String>,
    held: String,
}

impl OutputTail {
    fn keep(&mut self, line: &str) -> String {
        let truncated: String = line.chars().take(HOST_OUTPUT_LINE_LIMIT).collect();
        self.kept.push_back(truncated.clone());
        while self.kept.len() > HOST_OUTPUT_LINES {
            self.kept.pop_front();
        }
        truncated
    }

    /// The whole lines `chunk` completes; a partial last line waits for the next chunk.
    pub fn push(&mut self, chunk: &str) -> Vec<String> {
        let joined = std::mem::take(&mut self.held) + chunk;
        let mut parts: Vec<&str> = joined.split('\n').collect();
        self.held = parts.pop().unwrap_or_default().to_owned();
        parts
            .into_iter()
            .map(|part| part.strip_suffix('\r').unwrap_or(part).to_owned())
            .map(|line| self.keep(&line))
            .collect()
    }

    /// The last line of a process that died mid-write.
    pub fn flush(&mut self) -> Option<String> {
        if self.held.is_empty() {
            return None;
        }
        let held = std::mem::take(&mut self.held);
        Some(self.keep(&held))
    }

    pub fn lines(&self) -> Vec<String> {
        self.kept.iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_epoch_milliseconds_when_formatted_then_iso() {
        assert_eq!(iso_time(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_time(1_795_849_168_818), "2026-11-28T06:59:28.818Z");
        assert_eq!(iso_time(951_782_400_123), "2000-02-29T00:00:00.123Z");
    }

    #[test]
    fn given_tagged_lines_when_read_then_level_and_message() {
        assert_eq!(read_tagged_line("<preman:warn>slow"), (Level::Warn, "slow"));
        assert_eq!(read_tagged_line("<preman:loud>x"), (Level::Info, "<preman:loud>x"));
        assert_eq!(read_tagged_line("<preman:warn"), (Level::Info, "<preman:warn"));
        assert_eq!(read_tagged_line("plain"), (Level::Info, "plain"));
        assert_eq!(tag_line(Level::Fatal, "gone"), "<preman:fatal>gone");
    }

    #[test]
    fn given_written_lines_when_read_back_then_records_with_continuations() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let diagnostics = Diagnostics::new(dir.path().to_path_buf());
        diagnostics.write(Level::Info, "first");
        diagnostics.write(Level::Error, "failed\n  at frame");
        let records = diagnostics.read_tail(10);
        assert_eq!(records.len(), 2);
        assert_eq!(records[1].level, Level::Error);
        assert_eq!(records[1].text, "failed\n  at frame");
        let contents = fs::read_to_string(diagnostics.log_file())?;
        assert!(
            contents
                .lines()
                .next()
                .is_some_and(|line| line.ends_with("Z INFO  first"))
        );
        assert_eq!(diagnostics.read_tail(1).len(), 1);
        Ok(())
    }

    #[test]
    fn given_an_electron_log_when_parsed_then_it_reads() {
        let log = "orphan\n2026-11-28T07:13:39.692Z INFO  preman starting: 43.4.1\n\
                   2026-11-28T07:13:39.706Z WARN  preman-engine-ws: engine host restarted\nstack\n";
        let records = parse_log(log, 500);
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].text, "preman starting: 43.4.1");
        assert_eq!(records[1].text, "preman-engine-ws: engine host restarted\nstack");
    }

    #[test]
    fn given_chunks_when_pushed_then_whole_lines_kept_and_bounded() {
        let mut tail = OutputTail::default();
        assert_eq!(tail.push("a\r\nb"), ["a"]);
        assert_eq!(tail.push("c\n"), ["bc"]);
        assert_eq!(tail.push("partial"), Vec::<String>::new());
        assert_eq!(tail.flush().as_deref(), Some("partial"));
        for index in 0..HOST_OUTPUT_LINES + 5 {
            tail.push(&format!("{index}\n"));
        }
        assert_eq!(tail.lines().len(), HOST_OUTPUT_LINES);
        assert_eq!(tail.push(&"x".repeat(5000)).len(), 0);
        assert_eq!(tail.push("\n")[0].len(), HOST_OUTPUT_LINE_LIMIT);
    }
}
