//! Port of `packages/cli/src/postman.ts`: where Postman Desktop keeps its data on this machine,
//! the directory `migrate` reads the session from when `--postman-app-data` is not given.

const POSTMAN_DIR_NAME: &str = "Postman";
const MACOS_SEGMENTS: [&str; 2] = ["Library", "Application Support"];
const LINUX_SEGMENTS: [&str; 1] = [".config"];
const WINDOWS_SEGMENTS: [&str; 2] = ["AppData", "Roaming"];
const SEP: char = std::path::MAIN_SEPARATOR;

/// Port of `defaultPostmanAppData` (`packages/cli/src/postman.ts:19`).
pub fn default_postman_app_data() -> Result<String, String> {
    let home = homedir();
    let mut segments = vec![home.as_str()];
    if cfg!(target_os = "macos") {
        segments.extend(MACOS_SEGMENTS);
    } else if cfg!(windows) {
        // Electron writes under %APPDATA%, which is this path unless the user moved it.
        let base = std::env::var("APPDATA")
            .unwrap_or_else(|_| join(&[&home, WINDOWS_SEGMENTS[0], WINDOWS_SEGMENTS[1]]));
        return Ok(join(&[&base, POSTMAN_DIR_NAME]));
    } else {
        segments.extend(LINUX_SEGMENTS);
    }
    segments.push(POSTMAN_DIR_NAME);
    Ok(join(&segments))
}

/// Node's `os.homedir()`: libuv takes `HOME` (`USERPROFILE` on Windows) as set, even when empty,
/// and asks the password database only when the variable is absent.
fn homedir() -> String {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var)
        .map(std::path::PathBuf::from)
        .or_else(std::env::home_dir)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Node's `path.join`: joins the non-empty segments, then `path.normalize`s the result.
fn join(segments: &[&str]) -> String {
    let is_sep = |c: char| c == '/' || c == SEP;
    let joined: Vec<&str> = segments.iter().copied().filter(|s| !s.is_empty()).collect();
    let joined = joined.join(&SEP.to_string());
    let absolute = joined.starts_with(is_sep);
    let mut parts: Vec<&str> = Vec::new();
    for part in joined.split(is_sep) {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => drop(parts.pop()),
            ".." if absolute => {}
            other => parts.push(other),
        }
    }
    let mut out = parts.join(&SEP.to_string());
    if out.is_empty() && !absolute {
        out.push('.');
    } else if joined.ends_with(is_sep) && !out.is_empty() {
        out.push(SEP);
    }
    if absolute {
        out.insert(0, SEP);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_segments_when_join_then_normalizes_like_node() {
        assert_eq!(
            join(&["/home/u/", ".config", "Postman"]),
            "/home/u/.config/Postman"
        );
        assert_eq!(join(&["", ".config", "Postman"]), ".config/Postman");
        assert_eq!(join(&["/a/b/..", "c"]), "/a/c");
        assert_eq!(join(&["//x//", "y"]), "/x/y");
        assert_eq!(join(&["../a", "..", "..", "b"]), "../../b");
        assert_eq!(join(&["/..", "b"]), "/b");
        assert_eq!(join(&["", ""]), ".");
        assert_eq!(join(&["/a/"]), "/a/");
    }

    #[test]
    fn given_this_platform_when_default_postman_app_data_then_ends_with_postman() {
        let out = default_postman_app_data().unwrap_or_default();
        assert!(out.ends_with("Postman"));
        if cfg!(target_os = "macos") {
            assert!(out.ends_with("Library/Application Support/Postman"));
        }
    }
}
