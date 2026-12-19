//! `desktop::ui::appearance`: themes, density, fonts and the window frame of the preman desktop
//! app, ported from `packages/desktop/src/renderer/appearance/` and `packages/desktop/scripts/`.
//!
//! Pure data and arithmetic. The page (`preman-web`) writes [`apply::preference_declarations`] onto
//! the document; the shell (`preman-desktop`) paints [`islands::window_background`] behind it.

pub mod alerts;
pub mod apply;
pub mod color;
pub mod density;
pub mod fonts;
pub mod islands;
pub mod oklab;
#[cfg(feature = "serde")]
pub mod preferences;
pub mod sql_mark;
pub mod theme;
pub mod themes;

#[cfg(feature = "generator")]
pub mod audit;
#[cfg(feature = "generator")]
pub mod generate;
#[cfg(feature = "generator")]
pub mod palettes;
