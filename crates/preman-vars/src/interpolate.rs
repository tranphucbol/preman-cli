//! Port of `packages/core/src/vars/interpolate.ts`: `{{token}}` substitution.

use crate::dynamic;
use indexmap::IndexSet;
use preman_errors::PremanError;

use super::store::VariableStore;

/// The source of the token pattern, for a consumer that matches tokens itself (`TOKEN_SOURCE`).
/// This module does not use it: [`next_token`] scans for the same matches by hand.
pub const TOKEN_SOURCE: &str = r"\{\{\s*([^{}]+?)\s*\}\}";

const MAX_DEPTH: usize = 10;
const OPEN: &str = "{{";
const CLOSE: &str = "}}";

/// What one resolution produced (`InterpolateResult`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InterpolateResult {
    pub text: String,
    /// Variable names that could not be resolved, in first-seen order.
    pub missing: Vec<String>,
    /// Dynamic variables referenced but not implemented, in first-seen order.
    pub unsupported: Vec<String>,
}

/// The dynamic values one resolution drew, in the order it drew them (`DynamicSamples`).
///
/// Handed back to a second resolution of the same text so it draws the same ones; positional
/// rather than by name, because two `{{$guid}}` in one body are deliberately two different guids.
pub type DynamicSamples = Vec<String>;

/// Where a supported `{{$name}}` gets its value (`generateDynamicValue`).
///
/// Injected, because the generators are faker-js calls that stay in TypeScript until the user
/// decides how faker reaches Rust; whatever is chosen implements this and nothing here changes.
/// Only names `isSupportedDynamicVariable` accepts are asked for.
pub trait DynamicSource {
    fn generate(&mut self, name: &str) -> Result<String, PremanError>;
}

impl<F: FnMut(&str) -> Result<String, PremanError>> DynamicSource for F {
    fn generate(&mut self, name: &str) -> Result<String, PremanError> {
        self(name)
    }
}

/// The source used where none is given: no generator exists in Rust yet, so a resolution that
/// has to draw a new dynamic value fails, naming the variable. Samples handed in are still used.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoGenerators;

impl DynamicSource for NoGenerators {
    fn generate(&mut self, name: &str) -> Result<String, PremanError> {
        Err(PremanError::new(format!(
            "no Rust generator for dynamic variable {{{{{name}}}}} yet"
        )))
    }
}

/// Substitute `{{...}}` tokens in `text`.
///
/// Resolution is recursive, bounded by `MAX_DEPTH` and guarded against cycles. Unresolvable
/// tokens are left verbatim and reported, so the caller can fail loudly instead of sending
/// literal braces over the wire. `samples` is read and extended in place.
pub fn interpolate(
    text: &str,
    store: &VariableStore,
    samples: &mut DynamicSamples,
    source: &mut dyn DynamicSource,
) -> Result<InterpolateResult, PremanError> {
    interpolate_with(text, &|name| Ok(store.get(name)), samples, source)
}

/// [`interpolate`], failing with one actionable error if anything is unresolved.
pub fn interpolate_strict(
    text: &str,
    store: &VariableStore,
    label: &str,
    samples: &mut DynamicSamples,
    source: &mut dyn DynamicSource,
) -> Result<String, PremanError> {
    strict(interpolate(text, store, samples, source)?, label)
}

/// A variable lookup that can fail, as a JS caller's can when its store is not a store.
pub type Lookup<'s, E> = dyn Fn(&str) -> Result<Option<&'s str>, E> + 's;

/// [`interpolate`] over any lookup, failing with the lookup's own error type.
pub fn interpolate_with<'s, E: From<PremanError>>(
    text: &str,
    lookup: &Lookup<'s, E>,
    samples: &mut DynamicSamples,
    source: &mut dyn DynamicSource,
) -> Result<InterpolateResult, E> {
    let mut expansion = Expansion {
        lookup,
        samples,
        source,
        drawn: 0,
        missing: IndexSet::new(),
        unsupported: IndexSet::new(),
    };
    let text = expansion.expand(text, 0, &mut Vec::new())?;
    Ok(InterpolateResult {
        text,
        missing: expansion.missing.into_iter().collect(),
        unsupported: expansion.unsupported.into_iter().collect(),
    })
}

/// What [`interpolate_strict`] makes of a result: its text, or the error naming what did not
/// resolve under `label`.
pub fn strict(result: InterpolateResult, label: &str) -> Result<String, PremanError> {
    if result.missing.is_empty() && result.unsupported.is_empty() {
        return Ok(result.text);
    }
    let braced = |names: &[String]| {
        names
            .iter()
            .map(|name| format!("{OPEN}{name}{CLOSE}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut details = Vec::new();
    if !result.missing.is_empty() {
        details.push(format!("undefined variables: {}", braced(&result.missing)));
        details.push("define them in the environment file, or pass --var key=value".to_owned());
    }
    if !result.unsupported.is_empty() {
        details.push(format!(
            "unsupported dynamic variables: {}",
            braced(&result.unsupported)
        ));
        for name in &result.unsupported {
            details.extend(
                dynamic::unsupported_dynamic_variable_details(name.clone())
                    .map_err(PremanError::new)?,
            );
        }
    }
    Err(
        PremanError::new(format!("could not resolve all variables in {label}"))
            .with_details(details),
    )
}

struct Expansion<'a, 's, E> {
    lookup: &'a Lookup<'s, E>,
    samples: &'a mut DynamicSamples,
    source: &'a mut dyn DynamicSource,
    drawn: usize,
    missing: IndexSet<String>,
    unsupported: IndexSet<String>,
}

impl<E: From<PremanError>> Expansion<'_, '_, E> {
    fn expand(&mut self, input: &str, depth: usize, chain: &mut Vec<String>) -> Result<String, E> {
        if depth > MAX_DEPTH {
            let details = if chain.is_empty() {
                Vec::new()
            } else {
                vec![format!("chain: {}", chain.join(" -> "))]
            };
            return Err(PremanError::new(format!(
                "variable expansion exceeded {MAX_DEPTH} levels"
            ))
            .with_details(details)
            .into());
        }
        let mut out = String::with_capacity(input.len());
        let mut rest = input;
        while let Some((start, end, inner)) = next_token(rest) {
            out.push_str(&rest[..start]);
            let token = &rest[start..end];
            let name = js_trim(inner);
            self.replace(token, name, depth, chain, &mut out)?;
            rest = &rest[end..];
        }
        out.push_str(rest);
        Ok(out)
    }

    fn replace(
        &mut self,
        token: &str,
        name: &str,
        depth: usize,
        chain: &mut Vec<String>,
        out: &mut String,
    ) -> Result<(), E> {
        if dynamic::is_dynamic_variable(name.to_owned()).map_err(PremanError::new)? {
            if !dynamic::is_supported_dynamic_variable(name.to_owned()).map_err(PremanError::new)? {
                self.unsupported.insert(name.to_owned());
                out.push_str(token);
                return Ok(());
            }
            // Evaluated per occurrence, and never re-expanded.
            let index = self.drawn;
            self.drawn += 1;
            if index >= self.samples.len() {
                let value = self.source.generate(name)?;
                self.samples.push(value);
            }
            out.push_str(&self.samples[index]);
            return Ok(());
        }
        if chain.iter().any(|link| link == name) {
            let cycle = chain
                .iter()
                .map(String::as_str)
                .chain([name])
                .collect::<Vec<_>>()
                .join(" -> ");
            return Err(PremanError::new(format!("variable cycle detected: {cycle}")).into());
        }
        match (self.lookup)(name)? {
            None => {
                self.missing.insert(name.to_owned());
                out.push_str(token);
            }
            Some(value) if value.contains(OPEN) => {
                chain.push(name.to_owned());
                let expanded = self.expand(value, depth + 1, chain);
                chain.pop();
                out.push_str(&expanded?);
            }
            Some(value) => out.push_str(value),
        }
        Ok(())
    }
}

/// The next match of `TOKEN_SOURCE` in `text`: its start and end, and the text between the
/// braces. The inner text may hold no brace, so a match runs from a `{{` to the first brace after
/// it, which must open a `}}`; the regex's `\s*` on either side only trims what `trim` trims next.
pub fn next_token(text: &str) -> Option<(usize, usize, &str)> {
    let bytes = text.as_bytes();
    let mut from = 0;
    while let Some(found) = text[from..].find(OPEN) {
        let start = from + found;
        let inner = start + OPEN.len();
        let brace = bytes[inner..]
            .iter()
            .position(|b| *b == b'{' || *b == b'}')
            .map_or(bytes.len(), |at| inner + at);
        if brace > inner && text[brace..].starts_with(CLOSE) {
            return Some((start, brace + CLOSE.len(), &text[inner..brace]));
        }
        from = start + 1;
    }
    None
}

/// `String#trim`: JS `WhiteSpace` and `LineTerminator`, which is Unicode `White_Space` less U+0085
/// plus U+FEFF.
fn js_trim(text: &str) -> &str {
    text.trim_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}')
}
