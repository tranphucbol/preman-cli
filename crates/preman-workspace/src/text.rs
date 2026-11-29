//! The JS string operations the workspace code leans on, where Rust's own differ.

use std::cmp::Ordering;
use std::io::ErrorKind;
use std::sync::LazyLock;

use icu_collator::options::CollatorOptions;
use icu_collator::{Collator, CollatorBorrowed};

/// JS `trim` and regex `\s` whitespace: Rust's, less U+0085, plus U+FEFF.
pub fn is_js_space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

/// `String.prototype.trim`.
pub fn trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

static COLLATOR: LazyLock<Option<CollatorBorrowed<'static>>> =
    LazyLock::new(|| Collator::try_new(Default::default(), CollatorOptions::default()).ok());

/// `a.localeCompare(b)` under the root locale, as Node's ICU answers it.
pub fn locale_compare(a: &str, b: &str) -> Ordering {
    match &*COLLATOR {
        Some(collator) => collator.compare(a, b),
        None => a.encode_utf16().cmp(b.encode_utf16()),
    }
}

/// `Array.prototype.sort()` without a comparator: UTF-16 code unit order.
pub fn code_unit_compare(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// A JS string's `length`.
pub fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// The message of the error Node's `fs` throws for `path`, for the errors a workspace read meets.
/// Wrapped into preman's own messages; the library half may differ (ADR-003).
pub fn io_message(err: &std::io::Error, syscall: &str, path: &str) -> String {
    let (code, text) = match err.kind() {
        ErrorKind::NotFound => ("ENOENT", "no such file or directory"),
        ErrorKind::PermissionDenied => ("EACCES", "permission denied"),
        ErrorKind::NotADirectory => ("ENOTDIR", "not a directory"),
        ErrorKind::InvalidFilename => ("ENAMETOOLONG", "name too long"),
        ErrorKind::AlreadyExists => ("EEXIST", "file already exists"),
        // A read names no path; a rename onto a directory names both.
        ErrorKind::IsADirectory if syscall == "read" => {
            return format!("EISDIR: illegal operation on a directory, {syscall}");
        }
        ErrorKind::IsADirectory => ("EISDIR", "illegal operation on a directory"),
        _ => return err.to_string(),
    };
    format!("{code}: {text}, {syscall} '{path}'")
}

/// `readFileSync(path, "utf8")`: invalid UTF-8 becomes U+FFFD, a leading BOM is kept (the YAML
/// reader drops it).
pub fn read_utf8(path: &str) -> Result<String, String> {
    std::fs::read(path)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .map_err(|e| {
            let syscall = if e.kind() == ErrorKind::IsADirectory {
                "read"
            } else {
                "open"
            };
            io_message(&e, syscall, path)
        })
}

/// `existsSync`: follows links, and is false for anything it cannot stat.
pub fn exists(path: &str) -> bool {
    !path.contains('\0') && std::path::Path::new(path).exists()
}
