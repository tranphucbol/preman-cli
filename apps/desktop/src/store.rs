//! `desktop::store`: the app's own data, one JSON file, `main/store.ts`'s `state.json`.
//!
//! The Electron app's file in the Electron app's place (ADR-004): `<app data>/preman/state.json`,
//! the same shape, written the same way (two-space JSON, no trailing newline, beside and renamed
//! over). So the first launch of this build reads what Electron left — workspaces, open tabs,
//! drafts, window bounds, preferences — and Electron can still read what this build writes.
//!
//! Read once and kept in memory, as `createAppStore` does; every change is written through.
//! Keys this build does not know are kept, not dropped: a preference Electron's Settings pane
//! writes (`sharedProtoRoot`, `autoCheckUpdates`) survives a save here.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use appearance::preferences::Preferences;
use protocol::mcp::McpSettings;
use protocol::mock::{CodeMockSettings, MockSettings};
use protocol::session::{Layout, SessionSnapshot, WorkspaceHandle};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const STATE_FILE: &str = "state.json";
const STATE_VERSION: u64 = 1;
const PARTIAL_EXTENSION: &str = "json.partial";
const JSON_INDENT: &[u8] = b"  ";
/// What `background` was called before the window style existed (Electron's ADR 058).
const LEGACY_BACKGROUND_KEY: &str = "canvas";
const BACKGROUND_KEY: &str = "background";
const BAR_HEIGHT_KEY: &str = "barHeightPx";
const SHARED_PROTO_ROOT_KEY: &str = "sharedProtoRoot";
/// A key Electron's `store.ts` does not know: its layout lives in the page's `localStorage`.
const LAYOUT_KEY: &str = "layout";
/// Nor this one: the MCP server's settings and token (record 092).
const MCP_KEY: &str = "mcp";
const MCP_TOKEN_KEY: &str = "token";
/// A workspace's mock server settings, beside its session (decision 15).
const MOCK_KEY: &str = "mock";
/// Each code mock's settings, by its key (record 126); beside the example mock's, never in its
/// `config.yaml`.
const CODE_MOCKS_KEY: &str = "codeMocks";
/// The errnos `store.ts` reports as a refusal rather than a corrupt file: `EPERM` and `EACCES`.
const REFUSALS: [(i32, &str); 2] = [(1, "EPERM"), (13, "EACCES")];
pub const DEFAULT_WIDTH: f64 = 1440.0;
pub const DEFAULT_HEIGHT: f64 = 900.0;
/// `Number.MAX_SAFE_INTEGER + 1`: below it a whole `f64` is exactly an `i64`.
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_992.0;

/// The window's outer bounds in logical points; `x` and `y` are `null` until it was first closed.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowBounds {
    #[serde(serialize_with = "js_option")]
    pub x: Option<f64>,
    #[serde(serialize_with = "js_option")]
    pub y: Option<f64>,
    #[serde(serialize_with = "js_number")]
    pub width: f64,
    #[serde(serialize_with = "js_number")]
    pub height: f64,
}

/// A number as `JSON.stringify` writes it: a whole one without `.0`, so a file this build wrote
/// reads as the one Electron wrote.
pub fn js(number: f64) -> Value {
    if number.fract() == 0.0 && number.abs() < MAX_SAFE_INTEGER {
        Value::from(number as i64)
    } else {
        Value::from(number)
    }
}

fn js_number<S: serde::Serializer>(number: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    js(*number).serialize(serializer)
}

fn js_option<S: serde::Serializer>(number: &Option<f64>, serializer: S) -> Result<S::Ok, S::Error> {
    number.map(js).serialize(serializer)
}

impl Default for WindowBounds {
    fn default() -> Self {
        Self {
            x: None,
            y: None,
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
        }
    }
}

/// `WorkspaceState`: a registered workspace and the session it restores.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceState {
    pub root: String,
    #[serde(serialize_with = "js_number")]
    pub last_opened_at: f64,
    #[serde(flatten)]
    pub session: SessionSnapshot,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// `AppState`. `preferences` stays JSON: the typed half is `appearance`'s, the rest is Electron's.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppState {
    pub version: u64,
    pub window: WindowBounds,
    pub preferences: Map<String, Value>,
    pub active_root: Option<String>,
    pub workspaces: Vec<WorkspaceState>,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "js_option")]
    pub last_update_check_at: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped_update_version: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            version: STATE_VERSION,
            window: WindowBounds::default(),
            preferences: Map::new(),
            active_root: None,
            workspaces: Vec::new(),
            last_update_check_at: None,
            skipped_update_version: None,
            extra: Map::new(),
        }
    }
}

const KNOWN_KEYS: [&str; 7] = [
    "version",
    "window",
    "preferences",
    "activeRoot",
    "workspaces",
    "lastUpdateCheckAt",
    "skippedUpdateVersion",
];

/// `reconcile`: what is there, with the rest filled in. A hand-edited or half-written file costs
/// the user their layout, never their ability to start the app.
pub fn reconcile(raw: Value) -> AppState {
    let Value::Object(mut stored) = raw else {
        return AppState::default();
    };
    if stored.get("version").and_then(Value::as_u64) != Some(STATE_VERSION) {
        return AppState::default();
    }
    let mut state = AppState::default();
    if let Some(Value::Object(window)) = stored.get("window") {
        let number = |key: &str| window.get(key).and_then(Value::as_f64);
        let nullable = |key: &str, default: Option<f64>| match window.get(key) {
            Some(Value::Null) => None,
            Some(value) => value.as_f64().or(default),
            None => default,
        };
        state.window = WindowBounds {
            x: nullable("x", None),
            y: nullable("y", None),
            width: number("width").unwrap_or(DEFAULT_WIDTH),
            height: number("height").unwrap_or(DEFAULT_HEIGHT),
        };
    }
    if let Some(Value::Object(mut preferences)) = stored.remove("preferences") {
        if let Some(legacy) = preferences.remove(LEGACY_BACKGROUND_KEY)
            && legacy.is_string()
            && !preferences.contains_key(BACKGROUND_KEY)
        {
            preferences.insert(BACKGROUND_KEY.to_owned(), legacy);
        }
        state.preferences = preferences;
    }
    state.active_root = stored.get("activeRoot").and_then(Value::as_str).map(str::to_owned);
    if let Some(Value::Array(workspaces)) = stored.remove("workspaces") {
        state.workspaces = workspaces
            .into_iter()
            .filter_map(|workspace| serde_json::from_value(workspace).ok())
            .collect();
    }
    state.last_update_check_at = stored.get("lastUpdateCheckAt").and_then(Value::as_f64);
    state.skipped_update_version = stored
        .get("skippedUpdateVersion")
        .and_then(Value::as_str)
        .map(str::to_owned);
    for key in KNOWN_KEYS {
        stored.remove(key);
    }
    state.extra = stored;
    state
}

/// The `mcp` object, made when it is missing or is not an object.
fn mcp_entry(state: &mut AppState) -> &mut Map<String, Value> {
    let entry = state
        .extra
        .entry(MCP_KEY.to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    if !entry.is_object() {
        *entry = Value::Object(Map::new());
    }
    match entry {
        Value::Object(fields) => fields,
        _ => unreachable!("replaced by an object above"),
    }
}

/// The MCP settings and token in the profile at `dir`, read without opening a [`Store`]: the
/// stdio bridge runs beside the app, which owns the file, so it never writes or migrates it.
pub fn read_mcp(dir: &Path) -> Option<(McpSettings, String)> {
    let text = std::fs::read_to_string(dir.join(STATE_FILE)).ok()?;
    let state: Value = serde_json::from_str(&text).ok()?;
    let mcp = state.get(MCP_KEY)?;
    let token = mcp.get(MCP_TOKEN_KEY)?.as_str().filter(|token| !token.is_empty())?;
    let settings = serde_json::from_value(mcp.clone()).ok()?;
    Some((settings, token.to_owned()))
}

/// Milliseconds since the epoch, `Date.now()`.
pub fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_millis() as f64)
}

fn basename(root: &str) -> String {
    Path::new(root)
        .file_name()
        .map_or_else(|| root.to_owned(), |name| name.to_string_lossy().into_owned())
}

/// The errno name of a refusal, or `None` for any other failure.
fn refusal(error: &io::Error) -> Option<&'static str> {
    let code = error.raw_os_error()?;
    REFUSALS.iter().find(|(errno, _)| *errno == code).map(|(_, name)| *name)
}

/// Told the file and errno name when the app data cannot be read or written.
type OnRefused = Box<dyn Fn(&Path, &str) + Send + Sync>;

pub struct Store {
    file: PathBuf,
    state: Mutex<AppState>,
    on_refused: OnRefused,
}

impl Store {
    /// Reads `dir/state.json` once. A missing or corrupt file is a first launch; one the system
    /// refused is told to `on_refused` with its errno, and also starts empty.
    pub fn open(dir: &Path, on_refused: impl Fn(&Path, &str) + Send + Sync + 'static) -> Store {
        let file = dir.join(STATE_FILE);
        let state = match fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes).map(reconcile).unwrap_or_default(),
            Err(error) => {
                if let Some(code) = refusal(&error) {
                    on_refused(&file, code);
                }
                AppState::default()
            }
        };
        Store {
            file,
            state: Mutex::new(state),
            on_refused: Box::new(on_refused),
        }
    }

    fn lock(&self) -> MutexGuard<'_, AppState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn read(&self) -> AppState {
        self.lock().clone()
    }

    fn persist(&self, state: &AppState) -> io::Result<()> {
        let result = self.write(state);
        if let Err(error) = &result
            && let Some(code) = refusal(error)
        {
            (self.on_refused)(&self.file, code);
        }
        result
    }

    fn write(&self, state: &AppState) -> io::Result<()> {
        if let Some(dir) = self.file.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut bytes = Vec::new();
        let formatter = serde_json::ser::PrettyFormatter::with_indent(JSON_INDENT);
        let mut serializer = serde_json::Serializer::with_formatter(&mut bytes, formatter);
        state.serialize(&mut serializer)?;
        let partial = self.file.with_extension(PARTIAL_EXTENSION);
        fs::write(&partial, bytes)?;
        fs::rename(partial, &self.file)
    }

    /// Changes the state and writes it through.
    pub fn update<T>(&self, mutate: impl FnOnce(&mut AppState) -> T) -> io::Result<T> {
        let mut state = self.lock();
        let answer = mutate(&mut state);
        self.persist(&state)?;
        Ok(answer)
    }

    /// The stored preferences over the defaults.
    pub fn preferences(&self) -> Preferences {
        serde_json::from_value(Value::Object(self.lock().preferences.clone())).unwrap_or_default()
    }

    /// The shared proto root Electron's Settings pane chose, if any.
    pub fn shared_proto_root(&self) -> Option<String> {
        self.lock()
            .preferences
            .get(SHARED_PROTO_ROOT_KEY)
            .and_then(Value::as_str)
            .filter(|root| !root.is_empty())
            .map(str::to_owned)
    }

    /// `sharedProtoRoot` as Electron's Settings pane writes it: the path, or `null` for the default.
    pub fn save_shared_proto_root(&self, root: Option<&str>) -> io::Result<()> {
        self.update(|state| {
            state
                .preferences
                .insert(SHARED_PROTO_ROOT_KEY.to_owned(), root.map_or(Value::Null, Value::from));
        })
    }

    /// Merged into what is stored. `background` and `barHeightPx` are written beside them, as the
    /// Electron renderer writes them, so an Electron build opened on this file opens on the right
    /// colour.
    pub fn save_preferences(&self, preferences: &Preferences) -> io::Result<()> {
        let fields = serde_json::to_value(preferences)?;
        self.update(|state| {
            if let Value::Object(fields) = fields {
                state.preferences.extend(fields);
            }
            state
                .preferences
                .insert(BACKGROUND_KEY.to_owned(), Value::from(preferences.window_background()));
            state
                .preferences
                .insert(BAR_HEIGHT_KEY.to_owned(), js(preferences.bar_height_px()));
        })
    }

    /// Where the dividers were left; the defaults when nothing was, or what was is unreadable.
    pub fn layout(&self) -> Layout {
        self.lock()
            .extra
            .get(LAYOUT_KEY)
            .cloned()
            .and_then(|layout| serde_json::from_value(layout).ok())
            .unwrap_or_default()
    }

    pub fn save_layout(&self, layout: &Layout) -> io::Result<()> {
        let layout = serde_json::to_value(layout)?;
        self.update(|state| {
            state.extra.insert(LAYOUT_KEY.to_owned(), layout);
        })
    }

    /// The MCP server's settings (record 092); the defaults — off — when none were saved.
    pub fn mcp_settings(&self) -> McpSettings {
        self.lock()
            .extra
            .get(MCP_KEY)
            .cloned()
            .and_then(|mcp| serde_json::from_value(mcp).ok())
            .unwrap_or_default()
    }

    /// Kept beside the token in one object, so saving one never drops the other.
    pub fn save_mcp_settings(&self, settings: &McpSettings) -> io::Result<()> {
        let Value::Object(fields) = serde_json::to_value(settings)? else {
            return Ok(());
        };
        self.update(|state| mcp_entry(state).extend(fields))
    }

    /// The bearer token an agent presents, or `None` before one was first made.
    pub fn mcp_token(&self) -> Option<String> {
        self.lock()
            .extra
            .get(MCP_KEY)
            .and_then(|mcp| mcp.get(MCP_TOKEN_KEY))
            .and_then(Value::as_str)
            .filter(|token| !token.is_empty())
            .map(str::to_owned)
    }

    pub fn save_mcp_token(&self, token: &str) -> io::Result<()> {
        self.update(|state| {
            mcp_entry(state).insert(MCP_TOKEN_KEY.to_owned(), Value::from(token));
        })
    }

    /// The mock settings `root` last listened with, its port included (decision 12).
    pub fn mock_settings(&self, root: &str) -> Option<MockSettings> {
        self.lock()
            .workspaces
            .iter()
            .find(|workspace| workspace.root == root)
            .and_then(|workspace| workspace.extra.get(MOCK_KEY).cloned())
            .and_then(|mock| serde_json::from_value(mock).ok())
    }

    pub fn save_mock_settings(&self, root: &str, settings: &MockSettings) -> io::Result<()> {
        let Ok(value) = serde_json::to_value(settings) else {
            return Ok(());
        };
        self.update(|state| {
            Self::find_or_create(state, root)
                .0
                .extra
                .insert(MOCK_KEY.to_owned(), value);
        })
    }

    pub fn code_mock_settings(&self, root: &str, mock: &str) -> Option<CodeMockSettings> {
        self.lock()
            .workspaces
            .iter()
            .find(|workspace| workspace.root == root)
            .and_then(|workspace| workspace.extra.get(CODE_MOCKS_KEY)?.get(mock).cloned())
            .and_then(|settings| serde_json::from_value(settings).ok())
    }

    pub fn save_code_mock_settings(&self, root: &str, mock: &str, settings: &CodeMockSettings) -> io::Result<()> {
        let Ok(value) = serde_json::to_value(settings) else {
            return Ok(());
        };
        self.update(|state| {
            let extra = &mut Self::find_or_create(state, root).0.extra;
            let mocks = extra
                .entry(CODE_MOCKS_KEY.to_owned())
                .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
            if !mocks.is_object() {
                *mocks = serde_json::Value::Object(serde_json::Map::new());
            }
            if let Some(mocks) = mocks.as_object_mut() {
                mocks.insert(mock.to_owned(), value);
            }
        })
    }

    pub fn save_window(&self, bounds: WindowBounds) -> io::Result<()> {
        self.update(|state| state.window = bounds)
    }

    /// `findOrCreate`: the workspace `root`, registered (and written) when it is new.
    fn find_or_create<'a>(state: &'a mut AppState, root: &str) -> (&'a mut WorkspaceState, bool) {
        match state.workspaces.iter().position(|workspace| workspace.root == root) {
            Some(index) => (&mut state.workspaces[index], false),
            None => {
                state.workspaces.push(WorkspaceState {
                    root: root.to_owned(),
                    last_opened_at: now_ms(),
                    session: SessionSnapshot::default(),
                    extra: Map::new(),
                });
                let last = state.workspaces.len() - 1;
                (&mut state.workspaces[last], true)
            }
        }
    }

    /// `openWorkspace`'s bookkeeping: `root` becomes the one reopened, opened now.
    pub fn opened(&self, root: &str) -> io::Result<()> {
        self.update(|state| {
            state.active_root = Some(root.to_owned());
            Self::find_or_create(state, root).0.last_opened_at = now_ms();
        })
    }

    pub fn session_for(&self, root: &str) -> io::Result<SessionSnapshot> {
        let mut state = self.lock();
        let (workspace, created) = Self::find_or_create(&mut state, root);
        let session = workspace.session.clone();
        if created {
            self.persist(&state)?;
        }
        Ok(session)
    }

    /// The environment the window last chose for `root`, without registering it: `None` when
    /// nobody chose, `Some(None)` when "no environment" was.
    pub fn active_environment(&self, root: &str) -> Option<Option<String>> {
        self.lock()
            .workspaces
            .iter()
            .find(|workspace| workspace.root == root)
            .and_then(|workspace| workspace.session.active_environment.clone())
    }

    pub fn save_session(&self, root: &str, snapshot: SessionSnapshot) -> io::Result<()> {
        self.update(|state| Self::find_or_create(state, root).0.session = snapshot)
    }

    /// The registered workspaces, newest first.
    pub fn handles(&self) -> Vec<WorkspaceHandle> {
        let mut workspaces: Vec<WorkspaceHandle> = self
            .lock()
            .workspaces
            .iter()
            .map(|workspace| WorkspaceHandle {
                root: workspace.root.clone(),
                name: basename(&workspace.root),
                last_opened_at: workspace.last_opened_at,
            })
            .collect();
        workspaces.sort_by(|a, b| b.last_opened_at.total_cmp(&a.last_opened_at));
        workspaces
    }

    /// `forgetWorkspace`: off the list, and no longer the one reopened.
    pub fn forget(&self, root: &str) -> io::Result<()> {
        self.update(|state| {
            state.workspaces.retain(|workspace| workspace.root != root);
            if state.active_root.as_deref() == Some(root) {
                state.active_root = None;
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use appearance::density::Density;
    use protocol::SessionTab;

    /// A state file the Electron app wrote, copied from a real profile
    /// (`~/Library/Application Support/preman/state.json`, Electron 43.4.1) with its paths, node
    /// ids and draft text renamed and its lists shortened.
    const ELECTRON_PROFILE: &str = include_str!("../tests/fixtures/electron-state.json");

    fn scratch() -> io::Result<tempfile::TempDir> {
        tempfile::tempdir()
    }

    fn open(dir: &Path) -> Store {
        Store::open(dir, |_, _| {})
    }

    #[test]
    fn given_no_file_when_read_then_defaults() -> io::Result<()> {
        let dir = scratch()?;
        let store = open(dir.path());
        assert_eq!(store.preferences(), Preferences::default());
        assert_eq!(store.read(), AppState::default());
        Ok(())
    }

    #[test]
    fn given_another_version_or_garbage_when_read_then_empty() -> io::Result<()> {
        for contents in [r#"{"version":2,"activeRoot":"/w"}"#, "[1]", "{not json"] {
            let dir = scratch()?;
            fs::write(dir.path().join(STATE_FILE), contents)?;
            assert_eq!(open(dir.path()).read(), AppState::default(), "{contents}");
        }
        Ok(())
    }

    #[test]
    fn given_unknown_keys_when_saved_then_kept() -> io::Result<()> {
        let dir = scratch()?;
        fs::write(
            dir.path().join(STATE_FILE),
            r#"{"version":1,"later":true,"preferences":{"themeId":"nord-dark","autoCheckUpdates":false}}"#,
        )?;
        let store = open(dir.path());
        let mut preferences = store.preferences();
        assert_eq!(preferences.theme_id, "nord-dark");
        preferences.density = Density::Comfortable;
        store.save_preferences(&preferences)?;
        let written: Value = serde_json::from_slice(&fs::read(dir.path().join(STATE_FILE))?)?;
        assert_eq!(written["later"], true);
        assert_eq!(written["preferences"]["autoCheckUpdates"], false);
        assert_eq!(written["preferences"]["density"], "comfortable");
        assert_eq!(written["preferences"]["barHeightPx"], 44);
        assert_eq!(open(dir.path()).preferences(), preferences);
        Ok(())
    }

    #[test]
    fn given_an_electron_profile_when_read_then_everything_is_there() -> io::Result<()> {
        let dir = scratch()?;
        fs::write(dir.path().join(STATE_FILE), ELECTRON_PROFILE)?;
        let store = open(dir.path());
        let state = store.read();
        assert_eq!(
            state.window,
            WindowBounds {
                x: Some(153.0),
                y: Some(110.0),
                width: 1447.0,
                height: 900.0
            }
        );
        assert_eq!(state.active_root.as_deref(), Some("/Users/someone/work/payments"));
        assert_eq!(store.preferences().theme_id, "catppuccin-dark");
        assert_eq!(
            store.shared_proto_root().as_deref(),
            Some("/Users/someone/.preman/protos")
        );
        let handles = store.handles();
        assert_eq!(
            handles.iter().map(|handle| handle.name.as_str()).collect::<Vec<_>>(),
            ["preman-ws", "payments"]
        );
        let session = store.session_for("/Users/someone/work/payments")?;
        assert_eq!(session.active_environment, Some(Some("LOCAL".to_owned())));
        assert_eq!(session.tabs.len(), 2);
        assert_eq!(session.tabs[1].sub_tab.as_deref(), Some("body"));
        assert_eq!(session.drafts.len(), 1);
        assert_eq!(session.drafts[0].edits[0]["path"][0], "body");
        assert_eq!(session.drafts[0].text, None);
        assert_eq!(state.last_update_check_at, Some(1_795_849_168_818.0));
        Ok(())
    }

    #[test]
    fn given_an_electron_profile_when_written_unchanged_then_it_reads_the_same() -> io::Result<()> {
        let dir = scratch()?;
        fs::write(dir.path().join(STATE_FILE), ELECTRON_PROFILE)?;
        let store = open(dir.path());
        store.update(|_| ())?;
        let before: Value = serde_json::from_str(ELECTRON_PROFILE)?;
        let after: Value = serde_json::from_slice(&fs::read(dir.path().join(STATE_FILE))?)?;
        assert_eq!(before, after);
        let text = fs::read_to_string(dir.path().join(STATE_FILE))?;
        assert!(text.starts_with("{\n  \"version\": 1,\n  \"window\": {"), "{text}");
        assert!(!text.ends_with('\n'));
        Ok(())
    }

    #[test]
    fn given_a_legacy_canvas_when_read_then_it_is_the_background() {
        let state = reconcile(serde_json::json!({"version": 1, "preferences": {"canvas": "#fff"}}));
        assert_eq!(state.preferences.get("background"), Some(&Value::from("#fff")));
        assert!(!state.preferences.contains_key("canvas"));
    }

    #[test]
    fn given_a_session_when_saved_then_it_reads_back_and_reorders_the_list() -> io::Result<()> {
        let dir = scratch()?;
        let store = open(dir.path());
        store.opened("/a")?;
        // Both opens in one millisecond tie, in Electron's Date.now() order too.
        std::thread::sleep(std::time::Duration::from_millis(2));
        store.opened("/b")?;
        let snapshot = SessionSnapshot {
            active_environment: Some(None),
            active_node_id: Some("n".to_owned()),
            collapsed_ids: vec!["g".to_owned()],
            tabs: vec![SessionTab {
                node_id: "n".to_owned(),
                sub_tab: None,
            }],
            drafts: Vec::new(),
        };
        store.save_session("/a", snapshot.clone())?;
        assert_eq!(open(dir.path()).session_for("/a")?, snapshot);
        assert_eq!(store.handles()[0].root, "/b");
        assert_eq!(store.read().active_root.as_deref(), Some("/b"));
        store.forget("/b")?;
        assert_eq!(store.read().active_root, None);
        assert_eq!(store.handles().len(), 1);
        Ok(())
    }

    #[test]
    fn given_mock_settings_when_saved_then_read_back_and_the_session_kept() -> io::Result<()> {
        let dir = scratch()?;
        let store = open(dir.path());
        store.opened("/ws")?;
        let settings = MockSettings {
            port: Some(4010),
            ..MockSettings::default()
        };
        store.save_mock_settings("/ws", &settings)?;
        let reopened = open(dir.path());
        assert_eq!(reopened.mock_settings("/ws"), Some(settings));
        assert_eq!(reopened.mock_settings("/elsewhere"), None);
        assert_eq!(reopened.read().active_root.as_deref(), Some("/ws"));
        Ok(())
    }

    #[test]
    fn given_code_mock_settings_when_saved_then_each_mock_keeps_its_own() -> io::Result<()> {
        let dir = scratch()?;
        let store = open(dir.path());
        store.opened("/ws")?;
        let cart = CodeMockSettings {
            port: Some(4600),
            scenario: Some("slow".to_owned()),
            ..CodeMockSettings::default()
        };
        store.save_code_mock_settings("/ws", "cart", &cart)?;
        store.save_code_mock_settings("/ws", "pay", &CodeMockSettings::default())?;
        store.save_mock_settings("/ws", &MockSettings::default())?;
        let reopened = open(dir.path());
        assert_eq!(reopened.code_mock_settings("/ws", "cart"), Some(cart));
        assert_eq!(
            reopened.code_mock_settings("/ws", "pay"),
            Some(CodeMockSettings::default())
        );
        assert_eq!(reopened.code_mock_settings("/ws", "gone"), None);
        Ok(())
    }
}
