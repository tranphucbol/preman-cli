//! The page's side of the shell: what the Tauri runtime injected, and the two calls it offers.
//!
//! Hand-written bindings to `window.__TAURI__` (`withGlobalTauri`), because no maintained crate
//! wraps Tauri 2's JavaScript API for wasm and the page needs three functions of it. Every call is
//! `catch`: outside the shell — a plain browser on the dev server — `__TAURI__` is undefined, and
//! the page then runs on its defaults rather than failing.

use appearance::preferences::Preferences;
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

/// What the shell writes onto `window` before any script of the page runs, so the first frame is
/// already the stored theme. The shell's `boot_script` writes the same shape.
pub const BOOT_GLOBAL: &str = "__PREMAN_BOOT__";

/// Menu items arrive as this event, with the item's id as the payload.
pub const MENU_EVENT: &str = "menu";

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Boot {
    pub preferences: Preferences,
    /// The space the window's own controls take at the start of the title bar; 0 when it has a
    /// native frame.
    pub title_bar_gutter: f64,
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "core"], js_name = invoke, catch)]
    async fn tauri_invoke(command: &str, args: JsValue) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "event"], js_name = listen, catch)]
    async fn tauri_listen(event: &str, handler: &Closure<dyn FnMut(JsValue)>) -> Result<JsValue, JsValue>;
}

pub fn boot() -> Boot {
    let Some(window) = web_sys::window() else {
        return Boot::default();
    };
    js_sys::Reflect::get(&window, &JsValue::from_str(BOOT_GLOBAL))
        .ok()
        .filter(|value| !value.is_undefined())
        .and_then(|value| serde_wasm_bindgen::from_value(value).ok())
        .unwrap_or_default()
}

#[derive(Serialize)]
struct SavePreferences<'a> {
    preferences: &'a Preferences,
}

/// Persist, and let the shell repaint what no stylesheet reaches: the window's background.
pub async fn save_preferences(preferences: &Preferences) -> Result<(), String> {
    let args = to_js(&SavePreferences { preferences })?;
    tauri_invoke("save_preferences", args).await.map(drop).map_err(describe)
}

/// The first frame is on screen: the shell shows the window, which it kept hidden until now so
/// the first thing the user sees is the page and not an empty frame.
pub async fn page_ready() -> Result<(), String> {
    tauri_invoke("page_ready", JsValue::UNDEFINED)
        .await
        .map(drop)
        .map_err(describe)
}

#[derive(Deserialize)]
struct MenuEvent {
    payload: String,
}

/// Calls `handler` with the id of every menu item the user picks, for the page's lifetime.
pub async fn on_menu(handler: impl FnMut(String) + 'static) -> Result<(), String> {
    let mut handler = handler;
    let closure = Closure::<dyn FnMut(JsValue)>::new(move |event: JsValue| {
        if let Ok(MenuEvent { payload }) = serde_wasm_bindgen::from_value(event) {
            handler(payload);
        }
    });
    tauri_listen(MENU_EVENT, &closure).await.map_err(describe)?;
    // The page never unlistens: the menu outlives every component.
    closure.forget();
    Ok(())
}

/// Serializes the way `JSON.stringify` would, so `None` reaches JavaScript as `null` — which the
/// stored preferences and the island's `setUnresolved` both expect — and not as `undefined`.
pub fn to_js(value: &impl Serialize) -> Result<JsValue, String> {
    value
        .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .map_err(|error| error.to_string())
}

fn describe(error: JsValue) -> String {
    error.as_string().unwrap_or_else(|| format!("{error:?}"))
}
