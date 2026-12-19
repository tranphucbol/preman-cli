//! The appearance half of the stored preferences, as both front ends of the file read it.
//!
//! The field names are the Electron app's (`packages/desktop/src/preload/bridge.ts`), so the shell
//! and the page agree on one JSON shape and a preferences file written by either app reads in the
//! other. Unknown values resolve the way the TypeScript resolves them: a theme nobody bundles, a
//! density or a window style nobody knows fall back to the default rather than fail the launch.

use serde::{Deserialize, Serialize};

use crate::alerts::AlertPosition;
use crate::apply::{Appearance, DEFAULT_EDITOR_FONT_SIZE};
use crate::density::{DEFAULT_DENSITY, Density};
use crate::islands::{WindowStyle, window_background};
use crate::sql_mark::SqlMark;
use crate::theme::Theme;
use crate::themes::{DEFAULT_THEME_ID, theme};

/// The Settings pane's bounds on the editor font size (`SettingsPane.tsx`).
pub const MIN_EDITOR_FONT_PX: f64 = 9.0;
pub const MAX_EDITOR_FONT_PX: f64 = 24.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Preferences {
    pub theme_id: String,
    pub density: Density,
    pub window_style: WindowStyle,
    pub editor_font_size: f64,
    pub font_mono: Option<String>,
    pub font_sans: Option<String>,
    pub alert_position: AlertPosition,
    pub sql_mark: SqlMark,
}

impl Default for Preferences {
    fn default() -> Self {
        Preferences {
            theme_id: DEFAULT_THEME_ID.to_owned(),
            density: DEFAULT_DENSITY,
            window_style: WindowStyle::Islands,
            editor_font_size: DEFAULT_EDITOR_FONT_SIZE,
            font_mono: None,
            font_sans: None,
            alert_position: AlertPosition::BottomRight,
            sql_mark: SqlMark::Label,
        }
    }
}

impl Preferences {
    /// The bundled theme these preferences name, or the default one.
    pub fn theme(&self) -> &'static Theme {
        theme(&self.theme_id)
    }

    pub fn appearance(&self) -> Appearance {
        Appearance {
            density: self.density,
            window_style: self.window_style,
            editor_font_size: self.editor_font_size,
            font_mono: self.font_mono.clone(),
            font_sans: self.font_sans.clone(),
        }
    }

    /// The colour behind the page: what the window paints before the first frame and behind an
    /// overscroll, where no stylesheet reaches.
    pub fn window_background(&self) -> String {
        window_background(self.theme(), self.window_style)
    }

    /// The height of the row the traffic lights are centred in.
    pub fn bar_height_px(&self) -> f64 {
        self.density.tokens().bar
    }
}

pub fn clamp_editor_font_size(px: f64) -> f64 {
    px.clamp(MIN_EDITOR_FONT_PX, MAX_EDITOR_FONT_PX)
}

impl Serialize for Density {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Density {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Density::parse(&String::deserialize(deserializer)?))
    }
}

impl Serialize for WindowStyle {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for WindowStyle {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(WindowStyle::parse(&String::deserialize(deserializer)?))
    }
}

impl Serialize for AlertPosition {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for AlertPosition {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(AlertPosition::parse(&String::deserialize(deserializer)?))
    }
}

impl Serialize for SqlMark {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for SqlMark {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(SqlMark::parse(&String::deserialize(deserializer)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_electron_file_when_read_then_fields_and_unknowns_resolve() {
        let stored = r##"{"themeId":"nord-light","density":"compact","windowStyle":"classic","editorFontSize":14,
            "fontMono":"Iosevka","fontSans":null,"background":"#000","barHeightPx":36,"autoCheckUpdates":false}"##;
        let read: Preferences = serde_json::from_str(stored).unwrap_or_default();
        assert_eq!(read.theme_id, "nord-light");
        assert_eq!(read.density, Density::Compact);
        assert_eq!(read.window_style, WindowStyle::Classic);
        assert_eq!(read.font_mono.as_deref(), Some("Iosevka"));
        let odd: Preferences =
            serde_json::from_str(r#"{"themeId":"gone","density":"huge","windowStyle":"x"}"#).unwrap_or_default();
        assert_eq!(odd.theme().id, DEFAULT_THEME_ID);
        assert_eq!(odd.density, DEFAULT_DENSITY);
        assert_eq!(odd.window_style, WindowStyle::Islands);
        assert_eq!(odd.editor_font_size, DEFAULT_EDITOR_FONT_SIZE);
        assert_eq!(odd.alert_position, AlertPosition::BottomRight);
    }

    #[test]
    fn given_a_stored_alert_position_when_read_then_it_holds_and_an_unknown_one_is_bottom_right() {
        let top: Preferences = serde_json::from_str(r#"{"alertPosition":"top-right"}"#).unwrap_or_default();
        assert_eq!(top.alert_position, AlertPosition::TopRight);
        let odd: Preferences = serde_json::from_str(r#"{"alertPosition":"centre"}"#).unwrap_or_default();
        assert_eq!(odd.alert_position, AlertPosition::BottomRight);
    }

    #[test]
    fn given_a_stored_sql_mark_when_read_then_logo_holds_and_an_unknown_one_is_the_label() {
        let logo: Preferences = serde_json::from_str(r#"{"sqlMark":"logo"}"#).unwrap_or_default();
        assert_eq!(logo.sql_mark, SqlMark::Logo);
        let odd: Preferences = serde_json::from_str(r#"{"sqlMark":"emoji"}"#).unwrap_or_default();
        assert_eq!(odd.sql_mark, SqlMark::Label);
    }

    #[test]
    fn given_defaults_when_serialised_then_electron_shape() {
        let json = serde_json::to_string(&Preferences::default()).unwrap_or_default();
        assert_eq!(
            json,
            r#"{"themeId":"preman-dark","density":"default","windowStyle":"islands","editorFontSize":12.0,"fontMono":null,"fontSans":null,"alertPosition":"bottom-right","sqlMark":"label"}"#
        );
        assert_eq!(Preferences::default().window_background(), "#20232c");
        assert_eq!(Preferences::default().bar_height_px(), 40.0);
        assert_eq!(clamp_editor_font_size(30.0), MAX_EDITOR_FONT_PX);
    }
}
