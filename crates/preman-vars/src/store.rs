//! Port of `packages/core/src/vars/store.ts`: the layered variable storage.

use indexmap::{IndexMap, IndexSet};

/// One layer of variables (`Scope`), ordered from lowest to highest precedence as `SCOPES` is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Scope {
    Globals,
    Collection,
    Data,
    Environment,
    Local,
}

impl Scope {
    /// `SCOPES`: lowest precedence first.
    pub const ALL: [Scope; 5] = [
        Scope::Globals,
        Scope::Collection,
        Scope::Data,
        Scope::Environment,
        Scope::Local,
    ];

    /// The name the TypeScript and the workspace files use.
    pub fn name(self) -> &'static str {
        match self {
            Scope::Globals => "globals",
            Scope::Collection => "collection",
            Scope::Data => "data",
            Scope::Environment => "environment",
            Scope::Local => "local",
        }
    }

    pub fn parse(name: &str) -> Option<Scope> {
        Scope::ALL.into_iter().find(|scope| scope.name() == name)
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// Layered variable storage mirroring Postman's precedence:
/// local (CLI `--var`) > environment > data > collection > globals.
///
/// Mutations made by scripts are tracked per scope so the runner knows exactly which keys to
/// persist back to the environment file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VariableStore {
    scopes: [IndexMap<String, String>; 5],
    dirty: [IndexSet<String>; 5],
}

impl VariableStore {
    /// `new VariableStore()`: every scope empty.
    pub fn new() -> Self {
        Self::default()
    }

    /// Seeds `scope` with `entries` in the order given, as the constructor seeds each scope from
    /// `Object.entries` of its record. Seeding is not a change.
    pub fn with_scope<K: Into<String>, V: Into<String>>(
        mut self,
        scope: Scope,
        entries: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        let map = &mut self.scopes[scope.index()];
        for (key, value) in entries {
            map.insert(key.into(), value.into());
        }
        self
    }

    /// Resolve `key` across all scopes, highest precedence first.
    pub fn get(&self, key: &str) -> Option<&str> {
        Scope::ALL
            .iter()
            .rev()
            .find_map(|scope| self.get_in(*scope, key))
    }

    pub fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    pub fn get_in(&self, scope: Scope, key: &str) -> Option<&str> {
        self.scopes[scope.index()].get(key).map(String::as_str)
    }

    /// Stores `value`, already normalised to a string (the bridge's `set` normalises a JS value
    /// first). Writing the value a key already holds is not a change.
    pub fn set(&mut self, scope: Scope, key: &str, value: impl Into<String>) {
        let value = value.into();
        let map = &mut self.scopes[scope.index()];
        if map.get(key) == Some(&value) {
            return;
        }
        // A JS `Map` keeps a key's place when it is overwritten, and puts a deleted one last.
        map.insert(key.to_owned(), value);
        self.dirty[scope.index()].insert(key.to_owned());
    }

    pub fn unset(&mut self, scope: Scope, key: &str) {
        if self.scopes[scope.index()].shift_remove(key).is_none() {
            return;
        }
        // Deletion still counts as a change; persisted as an empty value.
        self.dirty[scope.index()].insert(key.to_owned());
    }

    /// `Object.fromEntries` of the scope: what a JS object holds, in its key order.
    pub fn snapshot(&self, scope: Scope) -> IndexMap<String, String> {
        js_object(
            self.scopes[scope.index()]
                .iter()
                .map(|(key, value)| (key.clone(), value.clone())),
        )
    }

    /// Keys changed in `scope` since construction, with their current values.
    pub fn changes(&self, scope: Scope) -> IndexMap<String, String> {
        js_object(self.dirty[scope.index()].iter().map(|key| {
            let value = self.get_in(scope, key).unwrap_or_default().to_owned();
            (key.clone(), value)
        }))
    }

    pub fn has_changes(&self, scope: Scope) -> bool {
        !self.dirty[scope.index()].is_empty()
    }
}

/// A JS object built from `entries`: array-index keys first in ascending order, then the rest
/// in insertion order; a later entry for a key overwrites it in place.
pub fn js_object(entries: impl IntoIterator<Item = (String, String)>) -> IndexMap<String, String> {
    let mut object: IndexMap<String, String> = entries.into_iter().collect();
    object.sort_by_cached_key(|key, _| array_index(key).map_or((1, 0), |index| (0, index)));
    object
}

/// The key as an array index: a canonical decimal below 2^32 - 1.
pub fn array_index(key: &str) -> Option<u32> {
    key.parse::<u32>()
        .ok()
        .filter(|index| *index != u32::MAX && index.to_string() == key)
}
