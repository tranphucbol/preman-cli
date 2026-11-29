//! The 43 bundled themes: preman's own, written by hand, then the 42 converted from the vendored
//! palettes by `generate-themes` (port of `scripts/generate-themes.ts`). Never edit `generated.rs`.

mod generated;
mod preman_dark;

use crate::theme::Theme;

pub use generated::GENERATED;
pub use preman_dark::PREMAN_DARK;

pub const DEFAULT_THEME_ID: &str = "preman-dark";

pub fn preman_dark() -> &'static Theme {
    &PREMAN_DARK
}

/// Every bundled theme, preman-dark first because it is the default.
pub fn themes() -> impl Iterator<Item = &'static Theme> {
    std::iter::once(&PREMAN_DARK).chain(GENERATED.iter())
}

/// The theme with this id, or the default when a stored id names a theme that no longer ships.
pub fn theme(id: &str) -> &'static Theme {
    themes().find(|t| t.id == id).unwrap_or(&PREMAN_DARK)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_the_bundle_when_counted_then_forty_three_unique_ids() {
        let ids: Vec<&str> = themes().map(|t| t.id.as_ref()).collect();
        assert_eq!(ids.len(), 43);
        assert_eq!(ids[0], DEFAULT_THEME_ID);
        let mut unique = ids.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), 43);
    }

    #[test]
    fn given_an_unknown_id_when_looked_up_then_the_default() {
        assert_eq!(theme("gone").id, DEFAULT_THEME_ID);
        assert_eq!(theme("nord-light").id, "nord-light");
    }
}
