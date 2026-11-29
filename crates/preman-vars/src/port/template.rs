//! Port of `packages/core/src/vars/template.ts`: one authored string, resolved twice.
//!
//! Resolved once before the pre-request scripts, because that is what `pm.request` shows them,
//! and again after, because that is what goes on the wire. A field a script assigned is taken
//! verbatim; a field it only read is resolved again from the file (repo decision 039).

use core_errors_rs::PremanError;
use indexmap::{IndexMap, IndexSet};

use super::interpolate::{DynamicSamples, DynamicSource, interpolate, interpolate_strict};
use super::store::VariableStore;

/// `TemplateOptions`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TemplateOptions {
    /// Fail on the first resolution too: for a url that has to resolve to a host and a method
    /// path that has to name a method, which are consumed before the second resolution.
    pub strict: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    source: String,
    label: String,
    /// Carried between the two resolutions so the body a script signed is the body that is sent.
    samples: DynamicSamples,
    resolved: String,
}

impl Template {
    pub fn new(
        source: &str,
        store: &VariableStore,
        label: &str,
        options: TemplateOptions,
        dynamic: &mut dyn DynamicSource,
    ) -> Result<Self, PremanError> {
        let mut samples = DynamicSamples::new();
        let resolved = if options.strict {
            interpolate_strict(source, store, label, &mut samples, dynamic)?
        } else {
            interpolate(source, store, &mut samples, dynamic)?.text
        };
        Ok(Self {
            source: source.to_owned(),
            label: label.to_owned(),
            samples,
            resolved,
        })
    }

    /// What the pre-request scripts were handed.
    pub fn resolved(&self) -> &str {
        &self.resolved
    }

    /// What goes on the wire, resolved strictly either way. `current` is what the request holds
    /// now: if it is what the scripts were handed, the file's own text is resolved again; if not,
    /// the scripts wrote it, and only the tokens it carries are resolved.
    pub fn send(
        &mut self,
        current: &str,
        store: &VariableStore,
        dynamic: &mut dyn DynamicSource,
    ) -> Result<String, PremanError> {
        if current == self.resolved {
            return self.resend(store, dynamic);
        }
        // Its own samples: a `{{$guid}}` a script typed is a guid a script asked for.
        interpolate_strict(
            current,
            store,
            &self.label,
            &mut DynamicSamples::new(),
            dynamic,
        )
    }

    /// [`Template::send`] for a caller that already knows the scripts left this one alone.
    pub fn resend(
        &mut self,
        store: &VariableStore,
        dynamic: &mut dyn DynamicSource,
    ) -> Result<String, PremanError> {
        interpolate_strict(&self.source, store, &self.label, &mut self.samples, dynamic)
    }
}

/// A header, metadata or query entry (`Entry`). `disabled` keeps the difference between absent and
/// `false`, as spreading the TypeScript object does.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Entry {
    pub key: String,
    pub value: String,
    pub disabled: Option<bool>,
}

impl Entry {
    fn is_disabled(&self) -> bool {
        self.disabled == Some(true)
    }
}

/// The subset of a `PropertyList` a second resolution needs (`EntryList`).
pub trait EntryList {
    fn all(&self) -> Vec<Entry>;
    fn upsert(&mut self, entry: Entry);
}

/// `ResolvedList`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ResolvedList {
    /// Every entry with its value resolved, in authored order.
    pub entries: Vec<Entry>,
    /// The template behind each entry, by lower-cased key, only for keys the file uses once: a
    /// duplicated key cannot be matched back to whichever of its templates a script's entry
    /// came from.
    pub templates: IndexMap<String, Template>,
}

/// Resolve a header, metadata or query list, keeping what it takes to resolve it again.
pub fn resolve_list(
    entries: &[Entry],
    store: &VariableStore,
    label: impl Fn(&str) -> String,
    dynamic: &mut dyn DynamicSource,
) -> Result<ResolvedList, PremanError> {
    let mut seen = IndexSet::new();
    let mut duplicated = IndexSet::new();
    for entry in entries {
        let lower = entry.key.to_lowercase();
        if !seen.insert(lower.clone()) {
            duplicated.insert(lower);
        }
    }

    let mut templates = IndexMap::new();
    let mut resolved = Vec::with_capacity(entries.len());
    for entry in entries {
        // A disabled entry is passed through untouched, which is also why it gets no template.
        if entry.is_disabled() {
            resolved.push(entry.clone());
            continue;
        }
        let template = Template::new(
            &entry.value,
            store,
            &label(&entry.key),
            TemplateOptions::default(),
            dynamic,
        )?;
        resolved.push(Entry {
            value: template.resolved().to_owned(),
            ..entry.clone()
        });
        let lower = entry.key.to_lowercase();
        if !duplicated.contains(&lower) {
            templates.insert(lower, template);
        }
    }
    Ok(ResolvedList {
        entries: resolved,
        templates,
    })
}

/// Resolve a list again in place, leaving whatever the scripts wrote alone.
pub fn resolve_list_again(
    list: &mut dyn EntryList,
    templates: &mut IndexMap<String, Template>,
    store: &VariableStore,
    dynamic: &mut dyn DynamicSource,
) -> Result<(), PremanError> {
    for entry in list.all() {
        if entry.is_disabled() {
            continue;
        }
        let Some(template) = templates.get_mut(&entry.key.to_lowercase()) else {
            continue;
        };
        let value = template.send(&entry.value, store, dynamic)?;
        // An entry the auth block added has no template, and one nobody changed needs no write.
        if value != entry.value {
            list.upsert(Entry { value, ..entry });
        }
    }
    Ok(())
}
