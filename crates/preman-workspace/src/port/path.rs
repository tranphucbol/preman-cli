//! `node:path` on posix, as the workspace code calls it: the same strings for the same inputs,
//! `..` segments, trailing slashes and empty arguments included. Every path preman prints goes
//! through one of these, so an approximation would show up in error messages and node ids.

/// `path.sep` on the hosts the port is built for.
pub const SEP: &str = "/";

/// `process.cwd()`.
pub fn cwd() -> String {
    std::env::current_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| SEP.into())
}

/// Node's `normalizeString`: resolves `.` and `..` segments, drops empty ones.
fn normalize_segments(path: &str, allow_above_root: bool) -> String {
    let mut out: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if out.last().is_some_and(|last| *last != "..") {
                    out.pop();
                } else if allow_above_root {
                    out.push("..");
                }
            }
            other => out.push(other),
        }
    }
    out.join(SEP)
}

pub fn is_absolute(path: &str) -> bool {
    path.starts_with('/')
}

/// `path.resolve(...parts)`.
pub fn resolve(parts: &[&str]) -> String {
    let mut resolved = String::new();
    let mut absolute = false;
    for part in parts.iter().rev() {
        if part.is_empty() {
            continue;
        }
        resolved = format!("{part}/{resolved}");
        if is_absolute(part) {
            absolute = true;
            break;
        }
    }
    if !absolute {
        let cwd = cwd();
        absolute = is_absolute(&cwd);
        resolved = format!("{cwd}/{resolved}");
    }
    let normalized = normalize_segments(&resolved, !absolute);
    if absolute {
        format!("/{normalized}")
    } else if normalized.is_empty() {
        ".".into()
    } else {
        normalized
    }
}

/// `path.resolve(path)`.
pub fn resolve1(path: &str) -> String {
    resolve(&[path])
}

/// `path.normalize(path)`.
pub fn normalize(path: &str) -> String {
    if path.is_empty() {
        return ".".into();
    }
    let absolute = is_absolute(path);
    let trailing = path.ends_with('/');
    let mut out = normalize_segments(path, !absolute);
    if out.is_empty() {
        if absolute {
            return SEP.into();
        }
        return if trailing { "./".into() } else { ".".into() };
    }
    if trailing {
        out.push('/');
    }
    if absolute { format!("/{out}") } else { out }
}

/// `path.join(...parts)`.
pub fn join(parts: &[&str]) -> String {
    let joined = parts
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(SEP);
    if joined.is_empty() {
        ".".into()
    } else {
        normalize(&joined)
    }
}

/// `path.relative(from, to)`.
pub fn relative(from: &str, to: &str) -> String {
    if from == to {
        return String::new();
    }
    let from = resolve1(from);
    let to = resolve1(to);
    if from == to {
        return String::new();
    }
    let (f, t) = (&from.as_bytes()[1..], &to.as_bytes()[1..]);
    let length = f.len().min(t.len());
    let mut last_common_sep: isize = -1;
    let mut i = 0;
    while i < length {
        if f[i] != t[i] {
            break;
        }
        if f[i] == b'/' {
            last_common_sep = i as isize;
        }
        i += 1;
    }
    if i == length {
        if t.len() > length {
            if t[i] == b'/' {
                return to[1 + i + 1..].to_string();
            }
            if i == 0 {
                return to[1..].to_string();
            }
        } else if f.len() > length {
            if f[i] == b'/' {
                last_common_sep = i as isize;
            } else if i == 0 {
                last_common_sep = 0;
            }
        }
    }
    let mut out = String::new();
    let start = (last_common_sep + 1) as usize;
    for j in start..=f.len() {
        if j == f.len() || f[j] == b'/' {
            out.push_str(if out.is_empty() { ".." } else { "/.." });
        }
    }
    format!("{out}{}", &to[(1 + last_common_sep) as usize..])
}

/// `path.dirname(path)`.
pub fn dirname(path: &str) -> String {
    if path.is_empty() {
        return ".".into();
    }
    let bytes = path.as_bytes();
    let has_root = bytes[0] == b'/';
    let mut end = None;
    let mut matched_slash = true;
    for i in (1..bytes.len()).rev() {
        if bytes[i] == b'/' {
            if !matched_slash {
                end = Some(i);
                break;
            }
        } else {
            matched_slash = false;
        }
    }
    match end {
        None => (if has_root { "/" } else { "." }).into(),
        Some(1) if has_root => "//".into(),
        Some(end) => path[..end].to_string(),
    }
}

/// `path.basename(path)`.
pub fn basename(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }
    trimmed.rsplit('/').next().unwrap_or(trimmed).to_string()
}

/// `path.extname(path)`.
pub fn extname(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut start_dot: Option<usize> = None;
    let mut start_part = 0;
    let mut end: Option<usize> = None;
    let mut matched_slash = true;
    let mut pre_dot_state = 0;
    for i in (0..bytes.len()).rev() {
        let code = bytes[i];
        if code == b'/' {
            if !matched_slash {
                start_part = i + 1;
                break;
            }
            continue;
        }
        if end.is_none() {
            matched_slash = false;
            end = Some(i + 1);
        }
        if code == b'.' {
            if start_dot.is_none() {
                start_dot = Some(i);
            } else if pre_dot_state != 1 {
                pre_dot_state = 1;
            }
        } else if start_dot.is_some() {
            pre_dot_state = -1;
        }
    }
    match (start_dot, end) {
        (Some(dot), Some(end))
            if pre_dot_state != 0
                && !(pre_dot_state == 1 && dot + 1 == end && dot == start_part + 1) =>
        {
            path[dot..end].to_string()
        }
        _ => String::new(),
    }
}

/// `path.parse(path).root` on posix.
pub fn root_of(path: &str) -> &'static str {
    if is_absolute(path) { SEP } else { "" }
}

/// `relative(dir, path)` names something inside `dir` (and not `dir` itself): the test the
/// workspace code spells `rel === "" || rel.startsWith("..") || isAbsolute(rel)`, negated.
pub fn inside(rel: &str) -> bool {
    !(rel.is_empty() || rel.starts_with("..") || is_absolute(rel))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_node_posix_path() {
        assert_eq!(join(&["/a/b", "../c", "", "d/"]), "/a/c/d/");
        assert_eq!(join(&["", ""]), ".");
        assert_eq!(join(&["a", ".."]), ".");
        assert_eq!(join(&["..", "a"]), "../a");
        assert_eq!(normalize("//a//b/./"), "/a/b/");
        assert_eq!(normalize("/.."), "/");
        assert_eq!(resolve(&["/a", "b", "/c", "d"]), "/c/d");
        assert_eq!(resolve(&["/a/b", "../../.."]), "/");
        assert_eq!(relative("/a/b/c", "/a/d"), "../../d");
        assert_eq!(relative("/a/b", "/a/b/c/d"), "c/d");
        assert_eq!(relative("/", "/a"), "a");
        assert_eq!(relative("/a", "/"), "..");
        assert_eq!(relative("/a/bc", "/a/b"), "../b");
        assert_eq!(relative("/a/b", "/a/bc"), "../bc");
        assert_eq!(relative("/a", "/a"), "");
        assert_eq!(relative("/a", "/b"), "../b");
        assert_eq!(relative("/a/b", "/"), "../..");
        assert_eq!(dirname("/a/b/"), "/a");
        assert_eq!(dirname("/a"), "/");
        assert_eq!(dirname("//a"), "//");
        assert_eq!(dirname("a"), ".");
        assert_eq!(basename("/a/b.proto/"), "b.proto");
        assert_eq!(basename("/"), "");
        assert_eq!(extname("/a/b.PROTO"), ".PROTO");
        assert_eq!(extname("/a/.proto"), "");
        assert_eq!(extname("/a/b."), ".");
        assert_eq!(extname("/a/b..proto"), ".proto");
    }
}
