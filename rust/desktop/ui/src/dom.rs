//! The few DOM calls Dioxus has no event or method for: frames, the clock, focus by selector, and
//! the numbers the end-to-end specs read off the document.

use dioxus::prelude::MountedData;
use wasm_bindgen::JsCast;

/// Resolves on the next animation frame; two of them in a row means the last one was painted.
pub async fn next_frame() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        let _ = window.request_animation_frame(&resolve);
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}

/// Milliseconds since the page started, the clock `performance.now()` reads.
pub fn now() -> f64 {
    web_sys::window()
        .and_then(|window| window.performance())
        .map_or(0.0, |performance| performance.now())
}

/// Writes `data-<name>` on the root element, where a spec can read a measurement.
pub fn record(name: &str, value: f64) {
    if let Some(root) = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.document_element())
        && let Ok(root) = root.dyn_into::<web_sys::HtmlElement>()
    {
        let _ = root.dataset().set(name, &format!("{value:.1}"));
    }
}

/// Focuses the first element `selector` matches, if any.
pub fn focus(selector: &str) {
    if let Some(element) = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.query_selector(selector).ok().flatten())
        .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok())
    {
        let _ = element.focus();
    }
}

/// Whether anything in the document matches `selector`.
pub fn exists(selector: &str) -> bool {
    web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.query_selector(selector).ok().flatten())
        .is_some()
}

/// The DOM element behind an `onmounted` event, for code that reads geometry synchronously.
pub fn element_of(data: &MountedData) -> Option<web_sys::Element> {
    data.downcast::<web_sys::Element>().cloned()
}
