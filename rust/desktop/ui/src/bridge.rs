//! The page's side of the shell: what the Tauri runtime injected, and the two calls it offers.
//!
//! Hand-written bindings to `window.__TAURI__` (`withGlobalTauri`), because no maintained crate
//! wraps Tauri 2's JavaScript API for wasm and the page needs three functions of it. Every call is
//! `catch`: outside the shell — a plain browser on the dev server — `__TAURI__` is undefined, and
//! the page then runs on its defaults rather than failing.

use appearance::preferences::Preferences;
use protocol::{Catalog, GitStatus, Intent};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

/// What the shell writes onto `window` before any script of the page runs, so the first frame is
/// already the stored theme. The shell's `boot_script` writes the same shape.
pub const BOOT_GLOBAL: &str = "__PREMAN_BOOT__";

/// Menu items arrive as this event, with the item's id as the payload.
pub const MENU_EVENT: &str = "menu";

/// A whole new catalog, pushed by the shell: the engine's `catalog` push, which today only the
/// e2e build sends when a spec switches sample workspaces.
pub const CATALOG_EVENT: &str = "catalog";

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

/// The open workspace's catalog, or `None` when there is none.
///
/// The shell answers with the JSON's bytes rather than a parsed object: reading five thousand
/// nodes back out of JavaScript objects one property at a time costs several times what parsing
/// the text in wasm does.
pub async fn catalog() -> Result<Option<Catalog>, String> {
    let value = tauri_invoke("catalog", JsValue::UNDEFINED).await.map_err(describe)?;
    let bytes = js_sys::Uint8Array::new(&value).to_vec();
    serde_json::from_slice(&bytes).map_err(|error| error.to_string())
}

/// A catalog the shell pushed as `CATALOG_EVENT`, whose payload is the catalog's JSON text.
pub fn parse_catalog(text: &str) -> Result<Option<Catalog>, String> {
    serde_json::from_str(text).map_err(|error| error.to_string())
}

/// The workspace's git status, or `None` outside a repository.
pub async fn git_status() -> Result<Option<GitStatus>, String> {
    let value = tauri_invoke("git_status", JsValue::UNDEFINED).await.map_err(describe)?;
    serde_wasm_bindgen::from_value(value).map_err(|error| error.to_string())
}

#[derive(Serialize)]
struct SendIntent<'a> {
    intent: &'a Intent,
}

/// Hands the shell something only an engine can do; today the shell logs it.
pub fn intent(intent: Intent) {
    wasm_bindgen_futures::spawn_local(async move {
        let sent = match to_js(&SendIntent { intent: &intent }) {
            Ok(args) => tauri_invoke("intent", args).await.map(drop).map_err(describe),
            Err(error) => Err(error),
        };
        if let Err(error) = sent {
            web_sys::console::info_1(&format!("intent {intent:?} not delivered: {error}").into());
        }
    });
}

#[derive(Deserialize)]
struct Event<T> {
    payload: T,
}

/// Calls `handler` with the payload of every `event` the shell emits, for the page's lifetime.
pub async fn listen<T: DeserializeOwned + 'static>(
    event: &str,
    handler: impl FnMut(T) + 'static,
) -> Result<(), String> {
    let mut handler = handler;
    let closure = Closure::<dyn FnMut(JsValue)>::new(move |event: JsValue| {
        if let Ok(Event { payload }) = serde_wasm_bindgen::from_value(event) {
            handler(payload);
        }
    });
    tauri_listen(event, &closure).await.map_err(describe)?;
    // The page never unlistens: the shell's events outlive every component.
    closure.forget();
    Ok(())
}

/// Calls `handler` with the id of every menu item the user picks, for the page's lifetime.
pub async fn on_menu(handler: impl FnMut(String) + 'static) -> Result<(), String> {
    listen(MENU_EVENT, handler).await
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
