//! Settings' views (record 096): which ones there are, how the side list groups them, where the
//! arrow keys move, and how the theme list is ordered.

use appearance::theme::Variant;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SettingsView {
    Appearance,
    Protos,
    Mcp,
    History,
    Updates,
    CommandLine,
    Diagnostics,
    Resources,
}

/// The side list, top to bottom: what this machine prefers, and what the app says about itself.
/// MCP and History sit with the preferences: a group of one item is a heading over a single link.
pub const GROUPS: [(&str, &[SettingsView]); 2] = [
    (
        "Preferences",
        &[
            SettingsView::Appearance,
            SettingsView::Protos,
            SettingsView::Mcp,
            SettingsView::History,
        ],
    ),
    (
        "This app",
        &[
            SettingsView::Updates,
            SettingsView::CommandLine,
            SettingsView::Diagnostics,
            SettingsView::Resources,
        ],
    ),
];

/// Every view in the side list's order, for the arrow keys.
pub const ORDER: [SettingsView; 8] = [
    SettingsView::Appearance,
    SettingsView::Protos,
    SettingsView::Mcp,
    SettingsView::History,
    SettingsView::Updates,
    SettingsView::CommandLine,
    SettingsView::Diagnostics,
    SettingsView::Resources,
];

impl SettingsView {
    pub fn id(self) -> &'static str {
        match self {
            Self::Appearance => "appearance",
            Self::Protos => "protos",
            Self::Mcp => "mcp",
            Self::History => "history",
            Self::Updates => "updates",
            Self::CommandLine => "cli",
            Self::Diagnostics => "diagnostics",
            Self::Resources => "resources",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Protos => "Protos",
            Self::Mcp => "MCP",
            Self::History => "History",
            Self::Updates => "Updates",
            Self::CommandLine => "Command line",
            Self::Diagnostics => "Diagnostics",
            Self::Resources => "Resources",
        }
    }

    /// The view's heading: the side list's word is short, the heading says what is in it.
    pub fn title(self) -> &'static str {
        match self {
            Self::Mcp => "MCP server",
            other => other.label(),
        }
    }

    /// The line under the heading, where the view has something to say that its rows do not.
    pub fn summary(self) -> Option<&'static str> {
        match self {
            Self::Appearance => Some("Changes apply at once."),
            Self::Protos => Some("Where a declared proto path is found on this machine."),
            Self::Mcp => Some("Lets agents on this machine list, read and run requests."),
            Self::History => Some("Every request preman sends, with its response. Kept on this computer only."),
            Self::Resources => Some("Sampled once a second while this view is open."),
            Self::CommandLine => Some("The preman command, from this app and updated with it."),
            Self::Updates | Self::Diagnostics => None,
        }
    }

    /// The view `delta` steps away in the side list, wrapping at both ends as a tab list does.
    pub fn step(self, delta: isize) -> Self {
        let count = ORDER.len() as isize;
        let at = ORDER.iter().position(|view| *view == self).unwrap_or(0) as isize;
        ORDER[(at + delta).rem_euclid(count) as usize]
    }
}

/// The theme list's order: every dark theme, then every light one, each in shipped order, and
/// where the light ones start, which is where the list draws its one separator.
pub fn dark_then_light<T>(themes: impl IntoIterator<Item = T>, variant: impl Fn(&T) -> Variant) -> (Vec<T>, usize) {
    let (mut ordered, light): (Vec<T>, Vec<T>) = themes.into_iter().partition(|theme| variant(theme) == Variant::Dark);
    let first_light = ordered.len();
    ordered.extend(light);
    (ordered, first_light)
}

/// "Dark" or "Light" for a theme whose name does not already say it. Several families ship
/// both under one name ("Aura" twice), and "preman Dark Dark" would say it twice.
pub fn variant_note(name: &str, variant: Variant) -> Option<&'static str> {
    let word = match variant {
        Variant::Dark => "Dark",
        Variant::Light => "Light",
    };
    (!name.to_lowercase().contains(&word.to_lowercase())).then_some(word)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_a_name_that_says_its_variant_when_noted_then_nothing_is_added() {
        assert_eq!(variant_note("preman Dark", Variant::Dark), None);
        assert_eq!(variant_note("Solarized light", Variant::Light), None);
    }

    #[test]
    fn given_a_family_name_when_noted_then_the_variant_is_added() {
        assert_eq!(variant_note("Aura", Variant::Dark), Some("Dark"));
        assert_eq!(variant_note("Aura", Variant::Light), Some("Light"));
    }

    #[test]
    fn given_the_groups_when_flattened_then_they_are_the_arrow_key_order() {
        let flattened: Vec<SettingsView> = GROUPS.iter().flat_map(|(_, views)| views.iter().copied()).collect();
        assert_eq!(flattened, ORDER.to_vec());
    }

    #[test]
    fn given_the_last_view_when_stepped_down_then_it_wraps_to_the_first() {
        assert_eq!(SettingsView::Resources.step(1), SettingsView::Appearance);
        assert_eq!(SettingsView::Appearance.step(-1), SettingsView::Resources);
        assert_eq!(SettingsView::History.step(1), SettingsView::Updates);
        assert_eq!(SettingsView::Updates.step(1), SettingsView::CommandLine);
    }

    #[test]
    fn given_mixed_themes_when_ordered_then_the_dark_ones_come_first_and_the_split_is_where_light_starts() {
        let themes = [
            ("Solarized Light", Variant::Light),
            ("Nord", Variant::Dark),
            ("Aura", Variant::Light),
            ("Aura", Variant::Dark),
        ];
        let (ordered, first_light) = dark_then_light(themes, |(_, variant)| *variant);
        assert_eq!(
            ordered,
            vec![
                ("Nord", Variant::Dark),
                ("Aura", Variant::Dark),
                ("Solarized Light", Variant::Light),
                ("Aura", Variant::Light),
            ]
        );
        assert_eq!(first_light, 2);
    }

    #[test]
    fn given_every_view_when_titled_then_each_has_an_id_and_any_summary_is_a_sentence() {
        for view in ORDER {
            assert!(!view.id().is_empty());
            assert!(view.summary().is_none_or(|summary| summary.ends_with('.')));
        }
    }
}
