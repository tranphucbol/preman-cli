//! The one module that writes onto `documentElement.style`, as `appearance/apply.ts` is in the
//! Electron renderer. What to write is `appearance::apply`; this only performs it.

use appearance::apply::{Declaration, RETHEME_ATTRIBUTE, preference_declarations};
use appearance::preferences::Preferences;
use wasm_bindgen::JsCast;

fn root() -> Option<web_sys::HtmlElement> {
    web_sys::window()?.document()?.document_element()?.dyn_into().ok()
}

fn write(style: &web_sys::CssStyleDeclaration, declaration: &Declaration) {
    // A property the engine refuses is the stylesheet's literal staying up, which is a wrong
    // colour and not a crash; there is nothing better to do with the error than drop it.
    let _ = match &declaration.value {
        Some(value) => style.set_property(&declaration.name, value),
        None => style.remove_property(&declaration.name).map(drop),
    };
}

/// Every token at once, with transitions off for the frame that changes them: a theme switch is
/// one repaint, not two hundred elements easing between palettes (`data-retheme` in `app.css`).
pub fn apply_preferences(preferences: &Preferences) {
    let Some(root) = root() else {
        return;
    };
    let _ = root.set_attribute(RETHEME_ATTRIBUTE, "");
    let style = root.style();
    for declaration in preference_declarations(preferences.theme(), &preferences.appearance()) {
        write(&style, &declaration);
    }
    // Forces the style flush while transitions are still off, as `applyPreferences` does.
    let _ = root.get_bounding_client_rect();
    let _ = root.remove_attribute(RETHEME_ATTRIBUTE);
}

/// Whether a font family is installed, as `isFontAvailable` asks it.
pub fn is_font_available(family: &str) -> bool {
    let Some(query) = appearance::fonts::font_check_query(family) else {
        return false;
    };
    web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.fonts().check(&query).ok())
        .unwrap_or(false)
}
