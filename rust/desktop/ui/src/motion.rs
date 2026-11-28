//! The two Motion animations Electron runs from script, on the Web Animations API: the overlay
//! crossfade (`OVERLAY_TIMING` in `App.tsx`) and the console call detail (`DETAIL_TIMING` in
//! `ConsoleDrawer.tsx`). Everything else that moves is CSS in `app.css`, which the page imports.
//!
//! Script animations, not CSS ones, because each must start from a value read at that moment (a
//! measured height) or run before an element leaves. `app.css`'s reduced-motion block does not
//! reach them, so `reduced_motion` restates what `MotionConfig reducedMotion="user"` does: a height
//! snaps, an opacity still fades.

use wasm_bindgen::{JsCast, JsValue};

/// `--ease-out`, restated: a custom property is not readable from a keyframe effect's timing.
const EASE_OUT: &str = "cubic-bezier(0.23, 1, 0.32, 1)";
const REDUCED_MOTION_QUERY: &str = "(prefers-reduced-motion: reduce)";

/// One overlay swap: shorter than any token, because it is a swap and not an arrival.
pub const OVERLAY_FADE_MS: u32 = 140;
/// The call detail, both ways.
pub const DETAIL_MS: u32 = 150;

/// A running keyframe effect, kept so a reversal can stop it.
pub struct Running(JsValue);

impl Running {
    pub fn cancel(&self) {
        call(&self.0, "cancel", &[]);
    }
}

pub fn reduced_motion() -> bool {
    web_sys::window()
        .and_then(|window| window.match_media(REDUCED_MOTION_QUERY).ok().flatten())
        .is_some_and(|query| query.matches())
}

/// `opacity` from `from` to `to`. `forwards` holds the last frame, for an element about to go.
pub fn fade(element: &web_sys::Element, from: f64, to: f64, ms: u32, forwards: bool) -> Option<Running> {
    animate(
        element,
        &[&[("opacity", from.to_string())], &[("opacity", to.to_string())]],
        ms,
        forwards,
    )
}

/// The call detail opening: from nothing to its measured height, fading in. Under reduced motion
/// only the fade runs.
pub fn open_height(element: &web_sys::Element) -> Option<Running> {
    if reduced_motion() {
        return fade(element, 0.0, 1.0, DETAIL_MS, false);
    }
    let height = format!("{}px", element.scroll_height());
    animate(
        element,
        &[
            &[("height", "0px".to_owned()), ("opacity", "0".to_owned())],
            &[("height", height), ("opacity", "1".to_owned())],
        ],
        DETAIL_MS,
        false,
    )
}

/// The call detail shutting, held at its last frame until the caller removes it.
pub fn shut_height(element: &web_sys::Element) -> Option<Running> {
    if reduced_motion() {
        return fade(element, 1.0, 0.0, DETAIL_MS, true);
    }
    let height = format!("{}px", element.get_bounding_client_rect().height());
    animate(
        element,
        &[
            &[("height", height), ("opacity", "1".to_owned())],
            &[("height", "0px".to_owned()), ("opacity", "0".to_owned())],
        ],
        DETAIL_MS,
        true,
    )
}

fn animate(element: &web_sys::Element, frames: &[&[(&str, String)]], ms: u32, forwards: bool) -> Option<Running> {
    let keyframes = js_sys::Array::new();
    for frame in frames {
        let keyframe = js_sys::Object::new();
        for (property, value) in *frame {
            set(&keyframe, property, &JsValue::from_str(value));
        }
        keyframes.push(&keyframe);
    }
    let options = js_sys::Object::new();
    set(&options, "duration", &JsValue::from(ms));
    set(&options, "easing", &JsValue::from_str(EASE_OUT));
    set(
        &options,
        "fill",
        &JsValue::from_str(if forwards { "forwards" } else { "none" }),
    );
    let animation = call(element, "animate", &[keyframes.into(), options.into()])?;
    Some(Running(animation))
}

fn set(target: &js_sys::Object, key: &str, value: &JsValue) {
    let _ = js_sys::Reflect::set(target, &JsValue::from_str(key), value);
}

/// A method call web-sys would only offer behind more features than these two calls are worth.
fn call(target: &JsValue, method: &str, arguments: &[JsValue]) -> Option<JsValue> {
    let function = js_sys::Reflect::get(target, &JsValue::from_str(method))
        .ok()?
        .dyn_into::<js_sys::Function>()
        .ok()?;
    let arguments = arguments.iter().collect::<js_sys::Array>();
    function.apply(target, &arguments).ok()
}
