//! Port of `renderer/appearance/fonts.ts`: a user's font family, made safe to put in a CSS value.
//! Whether the family is installed is asked of the page (`document.fonts.check`), so that half
//! lives in the UI crate.

pub const MONO_VARIABLE: &str = "--font-user-mono";
pub const SANS_VARIABLE: &str = "--font-user-sans";
pub const EDITOR_FONT_SIZE_VARIABLE: &str = "--editor-font-size";

pub const MONO_SUGGESTIONS: [&str; 10] = [
    "JetBrains Mono",
    "SF Mono",
    "Menlo",
    "Consolas",
    "Cascadia Code",
    "IBM Plex Mono",
    "Fira Code",
    "Source Code Pro",
    "Iosevka",
    "Hack",
];

pub const SANS_SUGGESTIONS: [&str; 8] = [
    "Inter",
    "SF Pro Text",
    "Segoe UI",
    "Roboto",
    "IBM Plex Sans",
    "Helvetica Neue",
    "Source Sans 3",
    "Public Sans",
];

/// Characters that would let a family name close the quoted string or the declaration.
const UNSAFE: [char; 6] = ['"', '\'', '\\', ';', '{', '}'];

pub fn sanitise_family(family: &str) -> String {
    family
        .chars()
        .filter(|c| !UNSAFE.contains(c))
        .collect::<String>()
        .trim()
        .to_owned()
}

/// The quoted family for the CSS variable, or `None` to fall back to the stack in `app.css`.
pub fn user_font_value(family: Option<&str>) -> Option<String> {
    let clean = sanitise_family(family?);
    (!clean.is_empty()).then(|| format!("\"{clean}\""))
}

/// The `document.fonts.check` query for a family, or `None` when there is nothing to check.
pub fn font_check_query(family: &str) -> Option<String> {
    let clean = sanitise_family(family);
    (!clean.is_empty()).then(|| format!("12px \"{clean}\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_a_hostile_family_when_sanitised_then_it_cannot_escape() {
        assert_eq!(sanitise_family(" Fira\"; } body{ "), "Fira  body");
    }

    #[test]
    fn given_no_or_blank_family_when_valued_then_none() {
        assert_eq!(user_font_value(None), None);
        assert_eq!(user_font_value(Some(" ;; ")), None);
        assert_eq!(user_font_value(Some("Iosevka")).as_deref(), Some("\"Iosevka\""));
    }
}
