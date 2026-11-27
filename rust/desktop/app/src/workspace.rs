//! The workspace the page shows, until there is an engine to open one: a sample catalog picked by
//! `PREMAN_SAMPLE_CATALOG`, and a stub that logs what the page asks an engine to do.
//!
//! Without the variable the window opens with no workspace, as Electron's does on first launch.

use std::collections::BTreeMap;
use std::sync::Mutex;

use protocol::{Catalog, GitFileStatus, GitStatus, Intent, sample};

/// `ws`, `http-ws`, `big` or `big:N`; see `protocol::sample::named`.
pub const SAMPLE_ENV: &str = "PREMAN_SAMPLE_CATALOG";
/// The page's `bridge::CATALOG_EVENT`. Only the e2e sample switch pushes one until the engine does.
#[cfg_attr(not(feature = "e2e"), expect(dead_code, reason = "pushed only by e2e_load_sample"))]
pub const CATALOG_EVENT: &str = "catalog";
const INTENT_LABEL: &str = "preman intent: ";

/// Files the `ws` sample reports as changed, so its rows carry the git marks Electron draws.
const SAMPLE_GIT: [(&str, GitFileStatus); 2] = [
    ("postman/collections/payment/Echo.request.yaml", GitFileStatus::Modified),
    (
        "postman/collections/payment/nested/Deep Echo.request.yaml",
        GitFileStatus::Untracked,
    ),
];

pub struct Workspace {
    /// The catalog's JSON, serialized once: every `catalog` call answers with the same bytes.
    catalog: Mutex<Option<Vec<u8>>>,
    /// The same catalog, for the stub engine to find nodes and documents in.
    parsed: Mutex<Option<Catalog>>,
    git: Mutex<Option<GitStatus>>,
    intents: Mutex<Vec<Intent>>,
}

impl Workspace {
    pub fn from_env() -> Self {
        let name = std::env::var(SAMPLE_ENV).ok();
        let workspace = Self {
            catalog: Mutex::new(None),
            parsed: Mutex::new(None),
            git: Mutex::new(None),
            intents: Mutex::new(Vec::new()),
        };
        if let Some(name) = name.filter(|name| !name.is_empty())
            && let Err(error) = workspace.load(&name)
        {
            eprintln!("preman: {error}");
        }
        workspace
    }

    /// Replaces the catalog with the sample `name`, and returns its JSON; an empty name closes it.
    pub fn load(&self, name: &str) -> Result<Option<String>, String> {
        let catalog = match name {
            "" => None,
            _ => Some(sample::named(name).ok_or_else(|| format!("{SAMPLE_ENV}: no sample named {name:?}"))?),
        };
        let json = catalog
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|error| error.to_string())?;
        *lock(&self.git) = catalog.as_ref().filter(|_| name == "ws").map(|_| sample_git());
        *lock(&self.catalog) = json.clone().map(String::into_bytes);
        *lock(&self.parsed) = catalog;
        Ok(json)
    }

    /// The JSON of the catalog, or of `null` when no workspace is open.
    pub fn catalog_bytes(&self) -> Vec<u8> {
        lock(&self.catalog).clone().unwrap_or_else(|| b"null".to_vec())
    }

    /// `f` over the open catalog, without copying five thousand nodes for one lookup.
    pub fn with_catalog<R>(&self, f: impl FnOnce(Option<&Catalog>) -> R) -> R {
        f(lock(&self.parsed).as_ref())
    }

    pub fn git_status(&self) -> Option<GitStatus> {
        lock(&self.git).clone()
    }

    /// The stub engine: says what it was asked on stderr, and remembers it for the e2e suite.
    pub fn record(&self, intent: Intent) {
        match serde_json::to_string(&intent) {
            Ok(json) => eprintln!("{INTENT_LABEL}{json}"),
            Err(error) => eprintln!("{INTENT_LABEL}{intent:?} ({error})"),
        }
        lock(&self.intents).push(intent);
    }

    #[cfg(feature = "e2e")]
    pub fn intents(&self) -> Vec<Intent> {
        lock(&self.intents).clone()
    }
}

fn sample_git() -> GitStatus {
    let files = SAMPLE_GIT
        .iter()
        .map(|(path, status)| ((*path).to_owned(), *status))
        .collect::<BTreeMap<_, _>>();
    GitStatus {
        repository: true,
        branch: Some("main".to_owned()),
        files,
        warning: None,
    }
}

/// A poisoned lock still holds a whole value: every writer replaces it in one assignment.
pub fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_no_sample_when_catalog_is_read_then_it_is_null() {
        let workspace = Workspace {
            catalog: Mutex::new(None),
            parsed: Mutex::new(None),
            git: Mutex::new(None),
            intents: Mutex::new(Vec::new()),
        };
        assert_eq!(workspace.catalog_bytes(), b"null");
        assert_eq!(workspace.git_status(), None);
    }

    #[test]
    fn given_the_ws_sample_when_loaded_then_its_json_and_git_marks_are_served() {
        let workspace = Workspace::from_env();
        let json = workspace.load("ws").unwrap().unwrap();
        assert_eq!(workspace.catalog_bytes(), json.as_bytes());
        let git = workspace.git_status().unwrap();
        assert_eq!(git.files.len(), SAMPLE_GIT.len());
    }

    #[test]
    fn given_an_unknown_sample_when_loaded_then_it_says_so() {
        let workspace = Workspace::from_env();
        assert!(workspace.load("nope").unwrap_err().contains("nope"));
    }
}
