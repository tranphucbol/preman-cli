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

thread_local! {
    static PROBE: Option<web_sys::CanvasRenderingContext2d> = probe_context();
}

fn probe_context() -> Option<web_sys::CanvasRenderingContext2d> {
    let canvas = web_sys::window()?.document()?.create_element("canvas").ok()?;
    canvas
        .dyn_into::<web_sys::HtmlCanvasElement>()
        .ok()?
        .get_context("2d")
        .ok()??
        .dyn_into()
        .ok()
}

fn probe_width(context: &web_sys::CanvasRenderingContext2d, font: &str) -> Option<f64> {
    context.set_font(font);
    context
        .measure_text(appearance::fonts::PROBE_TEXT)
        .ok()
        .map(|metrics| metrics.width())
}

/// Whether a font family is installed, which `isFontAvailable` asks of `document.fonts.check`.
///
/// Measured instead: WebKit's `check` answers true for any family no `@font-face` declares, so in
/// this webview it never reported a typo. A family that resolves draws the probe at a width other
/// than at least one generic it falls back to; one that does not draws exactly that generic.
pub fn is_font_available(family: &str) -> bool {
    use appearance::fonts::{PROBE_GENERICS, font_probe};
    PROBE.with(|context| {
        let Some(context) = context else {
            return false;
        };
        PROBE_GENERICS.iter().any(|generic| {
            let (Some(with), Some(without)) = (font_probe(Some(family), generic), font_probe(None, generic)) else {
                return false;
            };
            probe_width(context, &with) != probe_width(context, &without)
        })
    })
}
