//! Port of `renderer/appearance/density.ts`: the three sizes every row, control and text step
//! takes. A virtualizer reads its row height from here, never from a literal.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Density {
    Compact,
    Default,
    Comfortable,
}

impl Density {
    pub const ALL: [Density; 3] = [Density::Compact, Density::Default, Density::Comfortable];

    pub const fn as_str(self) -> &'static str {
        match self {
            Density::Compact => "compact",
            Density::Default => "default",
            Density::Comfortable => "comfortable",
        }
    }

    /// An unknown name is the default, as `densityTokens` falls back for a stale preference.
    pub fn parse(name: &str) -> Density {
        Density::ALL
            .into_iter()
            .find(|d| d.as_str() == name)
            .unwrap_or(DEFAULT_DENSITY)
    }

    pub const fn tokens(self) -> DensityTokens {
        match self {
            Density::Compact => COMPACT,
            Density::Default => DEFAULT,
            Density::Comfortable => COMFORTABLE,
        }
    }
}

pub const DEFAULT_DENSITY: Density = Density::Default;

/// Pixel sizes; text sizes are fractional.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DensityTokens {
    pub row: f64,
    pub control: f64,
    pub control_large: f64,
    pub tab: f64,
    pub bar: f64,
    pub text_2xs: f64,
    pub text_xs: f64,
    pub text_sm: f64,
    pub island_gap: f64,
    pub island_radius: f64,
}

const COMPACT: DensityTokens = DensityTokens {
    row: 24.0,
    control: 24.0,
    control_large: 26.0,
    tab: 30.0,
    bar: 36.0,
    text_2xs: 10.5,
    text_xs: 11.0,
    text_sm: 12.5,
    island_gap: 4.0,
    island_radius: 8.0,
};

const DEFAULT: DensityTokens = DensityTokens {
    row: 28.0,
    control: 26.0,
    control_large: 30.0,
    tab: 32.0,
    bar: 40.0,
    text_2xs: 11.0,
    text_xs: 12.0,
    text_sm: 13.5,
    island_gap: 5.0,
    island_radius: 10.0,
};

const COMFORTABLE: DensityTokens = DensityTokens {
    row: 32.0,
    control: 30.0,
    control_large: 34.0,
    tab: 36.0,
    bar: 44.0,
    text_2xs: 12.0,
    text_xs: 13.0,
    text_sm: 14.5,
    island_gap: 6.0,
    island_radius: 10.0,
};

const PALETTE_ROW_EXTRA: f64 = 6.0;
const SEARCH_ROW_EXTRA: f64 = 16.0;

/// A command palette row carries a second line of context, so it is taller than a list row.
pub fn palette_row_height(tokens: &DensityTokens) -> f64 {
    tokens.row + PALETTE_ROW_EXTRA
}

/// A search result shows the matching line under its request name.
pub fn search_row_height(tokens: &DensityTokens) -> f64 {
    tokens.row + SEARCH_ROW_EXTRA
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_unknown_name_when_parsed_then_default() {
        assert_eq!(Density::parse("roomy"), Density::Default);
        assert_eq!(Density::parse("compact"), Density::Compact);
    }

    #[test]
    fn given_default_when_rows_derived_then_palette_and_search_are_taller() {
        let tokens = Density::Default.tokens();
        assert_eq!(palette_row_height(&tokens), 34.0);
        assert_eq!(search_row_height(&tokens), 44.0);
        assert_eq!(tokens.bar, 40.0);
    }
}
