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

/// How long `next_frame_within` waits for a frame before going on without one.
pub const FRAME_WAIT_MS: u32 = 250;
/// The fields a person types into, which commit on `change`. Not a checkbox or a radio: those
/// commit on their click, and a `change` sent again ran the handler twice, turning a toggle back.
const TYPED_FIELD: &str = "input:not([type=checkbox]):not([type=radio]), textarea";
const CHANGE_EVENT: &str = "change";

/// The next frame, or `FRAME_WAIT_MS` if none comes first: a hidden page (a locked screen, an
/// occluded window) runs no animation frames at all, and a wait on one would never end.
pub async fn next_frame_within() {
    use futures_util::future::{FutureExt, select};
    let frame = next_frame().boxed_local();
    let timeout = sleep(FRAME_WAIT_MS).boxed_local();
    select(frame, timeout).await;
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

/// Clicks the element when it is a closed combobox, so its list opens as a press would open it.
pub fn open_combobox(selector: &str) {
    if let Some(element) = query(selector)
        .filter(|element| element.get_attribute("role").as_deref() == Some("combobox"))
        .filter(|element| element.get_attribute("aria-expanded").as_deref() != Some("true"))
        .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok())
    {
        element.click();
    }
}

fn query(selector: &str) -> Option<web_sys::Element> {
    web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.query_selector(selector).ok().flatten())
}

/// How far the element `selector` matches is scrolled from its bottom, in pixels.
pub fn distance_from_bottom(selector: &str) -> Option<f64> {
    query(selector).map(|element| {
        f64::from(element.scroll_height()) - f64::from(element.client_height()) - f64::from(element.scroll_top())
    })
}

/// Moves a list of `row`-pixel rows that came to rest between two rows onto a row's top edge, so
/// the first row it shows is whole. Engines that leave a programmatic scroll unsnapped (WebKitGTK
/// after a click scrolled a row into view) end here as CSS scroll snapping would.
pub fn align_to_rows(selector: &str, row: f64) {
    let Some(element) = query(selector) else {
        return;
    };
    if row <= 0.0 {
        return;
    }
    let top = f64::from(element.scroll_top());
    let most = f64::from(element.scroll_height() - element.client_height()).max(0.0);
    let mut aligned = (top / row).round() * row;
    if aligned > most {
        aligned = (top / row).floor() * row;
    }
    if (aligned - top).abs() >= 1.0 {
        element.set_scroll_top(aligned as i32);
    }
}

/// Scrolls the element `selector` matches to its end.
pub fn scroll_to_bottom(selector: &str) {
    if let Some(element) = query(selector) {
        element.set_scroll_top(element.scroll_height());
    }
}

/// Where the top edge of the element `selector` matches sits in the viewport, in pixels.
pub fn top_of(selector: &str) -> Option<f64> {
    query(selector).map(|element| element.get_bounding_client_rect().top())
}

/// Where the bottom edge of the element `selector` matches sits in the viewport, in pixels.
pub fn bottom_of(selector: &str) -> Option<f64> {
    query(selector).map(|element| element.get_bounding_client_rect().bottom())
}

/// Whether anything in the document matches `selector`.
pub fn exists(selector: &str) -> bool {
    web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.query_selector(selector).ok().flatten())
        .is_some()
}

/// Whether a client point falls inside the element `selector` names.
pub fn covers(selector: &str, x: f64, y: f64) -> bool {
    query(selector).is_some_and(|element| {
        let rect = element.get_bounding_client_rect();
        x >= rect.left() && x <= rect.right() && y >= rect.top() && y <= rect.bottom()
    })
}

/// Whether the reader has text selected: a click that ends a drag across text selects, it does
/// not press what it lands on.
pub fn selecting() -> bool {
    web_sys::window()
        .and_then(|window| window.get_selection().ok().flatten())
        .is_some_and(|selection| !selection.is_collapsed())
}

/// Selects all the text of the element a double-click landed on: one value, where the browser
/// would take one word of it.
pub fn select_target(event: &dioxus::prelude::MouseEvent) {
    let Some(target) = event
        .data()
        .downcast::<web_sys::MouseEvent>()
        .and_then(|event| event.target())
        .and_then(|target| target.dyn_into::<web_sys::Node>().ok())
    else {
        return;
    };
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let (Ok(range), Some(selection)) = (
        document.create_range(),
        web_sys::window().and_then(|window| window.get_selection().ok().flatten()),
    ) else {
        return;
    };
    if range.select_node_contents(&target).is_ok() {
        let _ = selection.remove_all_ranges();
        let _ = selection.add_range(&range);
    }
}

/// The DOM element behind an `onmounted` event, for code that reads geometry synchronously.
pub fn element_of(data: &MountedData) -> Option<web_sys::Element> {
    data.downcast::<web_sys::Element>().cloned()
}

/// What the field a focus event happened on holds: an input's or a textarea's value.
pub fn event_value(event: &dioxus::prelude::FocusEvent) -> Option<String> {
    let target = event.data().downcast::<web_sys::FocusEvent>()?.target()?;
    if let Some(input) = target.dyn_ref::<web_sys::HtmlInputElement>() {
        return Some(input.value());
    }
    target
        .dyn_ref::<web_sys::HtmlTextAreaElement>()
        .map(web_sys::HtmlTextAreaElement::value)
}

/// Blurs whatever holds the focus, so Enter in a field commits it the way leaving it does.
pub fn blur_active() {
    if let Some(element) = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.active_element())
        .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok())
    {
        let _ = element.blur();
    }
}

/// Commits the field being typed in, as leaving it would, then leaves it. The page sends its
/// `change` itself: a window without the system's focus gets no blur, so no change either.
pub fn commit_active() {
    let Some(element) = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.active_element())
    else {
        return;
    };
    if element.matches(TYPED_FIELD).unwrap_or(false) {
        let init = web_sys::EventInit::new();
        init.set_bubbles(true);
        if let Ok(change) = web_sys::Event::new_with_event_init_dict(CHANGE_EVENT, &init) {
            let _ = element.dispatch_event(&change);
        }
    }
    blur_active();
}

/// The size, along one axis, of the element holding the focused one: a divider's group.
pub fn focused_parent_extent(column: bool) -> Option<f64> {
    let parent = web_sys::window()?.document()?.active_element()?.parent_element()?;
    let extent = if column {
        parent.client_width()
    } else {
        parent.client_height()
    };
    Some(f64::from(extent))
}

/// Writes `text` to the clipboard; resolves to whether it got there.
pub async fn copy_text(text: &str) -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    let promise = window.navigator().clipboard().write_text(text);
    wasm_bindgen_futures::JsFuture::from(promise).await.is_ok()
}

/// Minutes east of UTC on this machine, for the clock `frame_time` prints.
pub fn utc_offset_minutes() -> i32 {
    // A zone offset is at most ±840 minutes, far inside `i32`.
    -(js_sys::Date::new_0().get_timezone_offset() as i32)
}

/// Epoch milliseconds, the clock run events and `startedAt` are in.
pub fn epoch_ms() -> f64 {
    js_sys::Date::now()
}

/// `HH:MM:SS` on this machine's clock for an epoch-milliseconds instant.
pub fn local_clock(at: f64) -> String {
    let when = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(at));
    crate::model::log::format_clock(when.get_hours(), when.get_minutes(), when.get_seconds())
}

/// The calendar day on this machine an epoch-milliseconds instant falls on.
pub fn local_day(at: f64) -> crate::model::history::Day {
    let when = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(at));
    crate::model::history::Day {
        // A JS date's year fits `i32` for any instant a clock records.
        year: when.get_full_year() as i32,
        month: when.get_month() + 1,
        day: when.get_date(),
    }
}

/// Resolves after `ms` milliseconds: `setTimeout` as a future.
pub async fn sleep(ms: u32) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        let delay = i32::try_from(ms).unwrap_or(i32::MAX);
        let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, delay);
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}

/// An attribute of the element a pointer event landed on, or of its nearest ancestor that has it.
pub fn target_attribute(event: &dioxus::prelude::PointerEvent, name: &str) -> Option<String> {
    let native = event.data().downcast::<web_sys::PointerEvent>().cloned()?;
    attribute_of(native.target(), name)
}

/// [`target_attribute`] for a click or a double-click.
pub fn mouse_target_attribute(event: &dioxus::prelude::MouseEvent, name: &str) -> Option<String> {
    let native = event.data().downcast::<web_sys::MouseEvent>().cloned()?;
    attribute_of(native.target(), name)
}

fn attribute_of(target: Option<web_sys::EventTarget>, name: &str) -> Option<String> {
    target
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())?
        .closest(&format!("[{name}]"))
        .ok()??
        .get_attribute(name)
}

/// Whether a key event was pressed on `selector`'s element itself or on an element matching
/// `owner` (a card), rather than on a control inside them that has keys of its own.
pub fn key_on(event: &dioxus::prelude::KeyboardEvent, selector: &str, owner: &str) -> bool {
    let Some(native) = event.data().downcast::<web_sys::KeyboardEvent>().cloned() else {
        return true;
    };
    let Some(target) = native
        .target()
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
    else {
        return true;
    };
    target.matches(selector).unwrap_or(false) || target.matches(owner).unwrap_or(false)
}

/// Keeps a pointer's moves on the element it pressed, so a drag outlives the pointer leaving it;
/// the browser releases it on `pointerup`.
pub fn capture_pointer(event: &dioxus::prelude::PointerEvent) {
    let Some(native) = event.data().downcast::<web_sys::PointerEvent>().cloned() else {
        return;
    };
    if let Some(element) = native
        .target()
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
    {
        // A pointer already released cannot be captured; the drag then ends at the next move.
        let _ = element.set_pointer_capture(native.pointer_id());
    }
}
