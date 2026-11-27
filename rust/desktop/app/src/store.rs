//! `desktop::store`: the app's own data, one JSON file, today holding only the preferences.
//!
//! The file has the Electron app's shape (`{"preferences": {...}}` in `state.json`), and keys this
//! shell does not know are kept, not dropped: a field another build wrote survives a save here.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use appearance::preferences::Preferences;
use serde_json::{Map, Value};

pub const STATE_FILE: &str = "state.json";
const PREFERENCES_KEY: &str = "preferences";
/// A throwaway profile for a test run, in place of the platform's app data directory: the
/// WebdriverIO suite's equivalent of the Electron harness's `--user-data-dir`.
pub const PROFILE_ENV: &str = "PREMAN_PROFILE_DIR";

pub struct Store {
    file: PathBuf,
}

impl Store {
    pub fn new(dir: &Path) -> Store {
        Store {
            file: dir.join(STATE_FILE),
        }
    }

    fn read(&self) -> Map<String, Value> {
        fs::read(&self.file)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|value| match value {
                Value::Object(map) => Some(map),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// The stored preferences over the defaults. A missing or unreadable file is a first launch.
    pub fn preferences(&self) -> Preferences {
        self.read()
            .remove(PREFERENCES_KEY)
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default()
    }

    /// Merged into what is stored, then written beside and renamed over, so a crash mid-write
    /// leaves the previous file rather than half of this one.
    pub fn save_preferences(&self, preferences: &Preferences) -> io::Result<()> {
        let mut state = self.read();
        let mut stored = match state.remove(PREFERENCES_KEY) {
            Some(Value::Object(map)) => map,
            _ => Map::new(),
        };
        if let Value::Object(fields) = serde_json::to_value(preferences)? {
            stored.extend(fields);
        }
        state.insert(PREFERENCES_KEY.to_owned(), Value::Object(stored));
        if let Some(dir) = self.file.parent() {
            fs::create_dir_all(dir)?;
        }
        let partial = self.file.with_extension("json.partial");
        fs::write(&partial, serde_json::to_vec_pretty(&Value::Object(state))?)?;
        fs::rename(partial, &self.file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use appearance::density::Density;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("preman-store-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn given_no_file_when_read_then_defaults() {
        let store = Store::new(&scratch("empty"));
        assert_eq!(store.preferences(), Preferences::default());
    }

    #[test]
    fn given_unknown_keys_when_saved_then_kept() -> io::Result<()> {
        let dir = scratch("keep");
        fs::create_dir_all(&dir)?;
        fs::write(
            dir.join(STATE_FILE),
            r#"{"version":1,"workspaces":["/w"],"preferences":{"themeId":"nord-dark","autoCheckUpdates":false}}"#,
        )?;
        let store = Store::new(&dir);
        let mut preferences = store.preferences();
        assert_eq!(preferences.theme_id, "nord-dark");
        preferences.density = Density::Comfortable;
        store.save_preferences(&preferences)?;
        let written: Value = serde_json::from_slice(&fs::read(dir.join(STATE_FILE))?)?;
        assert_eq!(written["workspaces"][0], "/w");
        assert_eq!(written["preferences"]["autoCheckUpdates"], false);
        assert_eq!(written["preferences"]["density"], "comfortable");
        assert_eq!(store.preferences(), preferences);
        fs::remove_dir_all(dir)
    }
}
