//! Port of `packages/core/src/vars/template.ts`: an authored string or list, resolved where no
//! script runs, as a pasted command is built. A run resolves after its scripts instead (repo
//! decision 101).

use preman_errors::PremanError;

use super::interpolate::{DynamicSamples, DynamicSource, interpolate, interpolate_strict};
use super::store::VariableStore;

/// `TemplateOptions`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TemplateOptions {
    /// Fail on an unresolved token: for a url that has to resolve to a host and a method path
    /// that has to name a method.
    pub strict: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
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
        Ok(Self { resolved })
    }

    pub fn resolved(&self) -> &str {
        &self.resolved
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

/// `ResolvedList`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ResolvedList {
    /// Every entry with its value resolved, in authored order.
    pub entries: Vec<Entry>,
}

/// Resolve a header, metadata or query list.
pub fn resolve_list(
    entries: &[Entry],
    store: &VariableStore,
    label: impl Fn(&str) -> String,
    dynamic: &mut dyn DynamicSource,
) -> Result<ResolvedList, PremanError> {
    let mut resolved = Vec::with_capacity(entries.len());
    for entry in entries {
        // A disabled entry is passed through untouched.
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
    }
    Ok(ResolvedList { entries: resolved })
}
