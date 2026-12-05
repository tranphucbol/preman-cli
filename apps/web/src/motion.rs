//! The animations Electron runs from script, on the Web Animations API: the overlay crossfade
//! (`OVERLAY_TIMING` in `App.tsx`), the console call detail (`DETAIL_TIMING` in
//! `ConsoleDrawer.tsx`), a banner arriving and leaving (`BANNER_MOTION` in `Banner.tsx`), the tab
//! underline sliding (`layoutId` in `Tabs.tsx`) and the sidebar sliding (`data-sliding` in
//! `App.tsx`). Everything else that moves is CSS in `app.css`, which the page imports.
//!
//! Script animations, not CSS ones, because each must start from a value read at that moment (a
//! measured height, the tab the underline left, a share part-way through a slide) or run before an
//! element leaves. `app.css`'s reduced-motion block does not reach them, so `reduced_motion`
//! restates what `MotionConfig reducedMotion="user"` does: a height, a transform and a layout
//! snap, an opacity still fades. The sidebar is a CSS transition in Electron, which that block
//! does reach, so it snaps too.

use std::cell::RefCell;
use std::collections::HashMap;

use wasm_bindgen::{JsCast, JsValue};

/// `--ease-out`, restated: a custom property is not readable from a keyframe effect's timing.
const EASE_OUT: &str = "cubic-bezier(0.23, 1, 0.32, 1)";
/// `--ease-drawer`, restated for the same reason.
const EASE_DRAWER: &str = "cubic-bezier(0.32, 0.72, 0, 1)";
const REDUCED_MOTION_QUERY: &str = "(prefers-reduced-motion: reduce)";

/// One overlay swap: shorter than any token, because it is a swap and not an arrival.
pub const OVERLAY_FADE_MS: u32 = 140;
/// The call detail and the sidebar's folds, both ways.
pub const DETAIL_MS: u32 = 150;
/// A banner arriving or leaving: `--duration-panel`, as `Banner.tsx`'s `TIMING` restates it.
pub const BANNER_MS: u32 = 180;
/// The tab underline moving to the active tab: `--duration-menu`, as `UNDERLINE_TIMING` has it.
pub const UNDERLINE_MS: u32 = 150;
/// The sidebar opening or shutting: `--duration-panel`, as `App.tsx`'s `SIDEBAR_SLIDE_MS` has it.
pub const SIDEBAR_SLIDE_MS: u32 = 180;

/// `Banner.tsx`'s `LEAVE` and `ENTER`: a banner rises 4px as it fades out, and falls back in.
const BANNER_AWAY_OPACITY: &str = "0";
const BANNER_AWAY_TRANSFORM: &str = "translateY(-4px)";
const BANNER_HERE_OPACITY: &str = "1";
const BANNER_HERE_TRANSFORM: &str = "translateY(0px)";
/// A floating alert travels toward the edge it is anchored to, as a banner's goes toward its bar:
/// in a bottom corner it rises into place and sinks back out, in a top corner it drops and lifts.
const ALERT_BELOW_TRANSFORM: &str = "translateY(8px)";
const ALERT_ABOVE_TRANSFORM: &str = "translateY(-8px)";
const UNDERLINE_HERE: &str = "translateX(0px) scaleX(1)";
/// The tab a tablist's underline last sat under, kept on the tablist element itself: the trigger
/// that gains the underline is a different component from the one that loses it, and only the
/// list they share outlives the swap.
const UNDERLINE_LAST: &str = "__premanUnderlineTrigger";
const OPACITY: &str = "opacity";
const TRANSFORM: &str = "transform";
const FLEX_GROW: &str = "flex-grow";

/// A running keyframe effect, kept so a reversal can stop it.
pub struct Running(JsValue);

impl Running {
    pub fn cancel(&self) {
        call(&self.0, "cancel", &[]);
    }

    /// Jumps to the last frame. WebKit holds a hidden page's animations on their first frame
    /// while its timers still fire, so a fold ends its own opening when its clock says so.
    pub fn finish(&self) {
        call(&self.0, "finish", &[]);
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
        EASE_OUT,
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
        EASE_OUT,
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
        EASE_OUT,
        true,
    )
}

/// A banner arriving. With `interrupted` (its leave, still running) it comes back from wherever
/// that leave got to; without, from `LEAVE`. Under reduced motion it only fades.
pub fn banner_in(element: &web_sys::Element, interrupted: Option<&Running>) -> Option<Running> {
    notice_in(element, interrupted, BANNER_AWAY_TRANSFORM)
}

/// A banner leaving, held at its last frame until the caller removes it. With `interrupted` (its
/// arrival, still running) it leaves from wherever that got to.
pub fn banner_out(element: &web_sys::Element, interrupted: Option<&Running>) -> Option<Running> {
    notice_out(element, interrupted, BANNER_AWAY_TRANSFORM)
}

/// A floating alert in a bottom corner arriving: [`banner_in`], rising from below.
pub fn alert_rise_in(element: &web_sys::Element, interrupted: Option<&Running>) -> Option<Running> {
    notice_in(element, interrupted, ALERT_BELOW_TRANSFORM)
}

/// A floating alert in a bottom corner leaving: [`banner_out`], sinking.
pub fn alert_sink_out(element: &web_sys::Element, interrupted: Option<&Running>) -> Option<Running> {
    notice_out(element, interrupted, ALERT_BELOW_TRANSFORM)
}

/// A floating alert in a top corner arriving: [`banner_in`] with twice its drop.
pub fn alert_drop_in(element: &web_sys::Element, interrupted: Option<&Running>) -> Option<Running> {
    notice_in(element, interrupted, ALERT_ABOVE_TRANSFORM)
}

/// A floating alert in a top corner leaving: [`banner_out`] with twice its lift.
pub fn alert_lift_out(element: &web_sys::Element, interrupted: Option<&Running>) -> Option<Running> {
    notice_out(element, interrupted, ALERT_ABOVE_TRANSFORM)
}

fn notice_in(element: &web_sys::Element, interrupted: Option<&Running>, away: &str) -> Option<Running> {
    let properties = banner_properties();
    let from = match interrupted {
        Some(running) => current(element, properties, running),
        None => banner_frame(properties, BANNER_AWAY_OPACITY, away),
    };
    let to = banner_frame(properties, BANNER_HERE_OPACITY, BANNER_HERE_TRANSFORM);
    animate(element, &[&from[..], &to[..]], BANNER_MS, EASE_OUT, false)
}

fn notice_out(element: &web_sys::Element, interrupted: Option<&Running>, away: &str) -> Option<Running> {
    let properties = banner_properties();
    let from = match interrupted {
        Some(running) => current(element, properties, running),
        None => banner_frame(properties, BANNER_HERE_OPACITY, BANNER_HERE_TRANSFORM),
    };
    let to = banner_frame(properties, BANNER_AWAY_OPACITY, away);
    animate(element, &[&from[..], &to[..]], BANNER_MS, EASE_OUT, true)
}

fn banner_properties() -> &'static [&'static str] {
    if reduced_motion() {
        &[OPACITY]
    } else {
        &[OPACITY, TRANSFORM]
    }
}

fn banner_frame(properties: &[&'static str], opacity: &str, transform: &str) -> Vec<(&'static str, String)> {
    properties
        .iter()
        .map(|&property| {
            let value = if property == OPACITY { opacity } else { transform };
            (property, value.to_owned())
        })
        .collect()
}

/// Where a group's underline last sat, as an offset into its tablist, and when that tablist went.
#[derive(Clone, Copy)]
struct Remembered {
    offset: f64,
    width: f64,
    left_at: Option<f64>,
}

thread_local! {
    /// Per underline group: the request editor's section tabs are one group across every request,
    /// as `useTabUnderline()` is one id across every tab the one `RequestEditor` shows. Here each
    /// request mounts its own editor, so the tab it left is gone by the time the new one mounts;
    /// the group remembers where it was.
    static GROUPS: RefCell<HashMap<&'static str, Remembered>> = RefCell::new(HashMap::new());
}

/// How soon after a group's tablist went another must mount to count as the same list swapped: a
/// tab switch replaces one with the other in a single render, while going to a group document
/// and back mounts a new editor, which Electron does not slide into either.
const SWAP_WINDOW_MS: f64 = 250.0;
/// A slide shorter than this is the same tab in the same place: nothing to show.
const UNDERLINE_STILL_PX: f64 = 0.5;

/// The active trigger of `group` is going away with its tablist; the next one to mount may slide
/// from where it was.
pub fn underline_left(group: &'static str) {
    let now = crate::dom::now();
    GROUPS.with_borrow_mut(|groups| {
        if let Some(remembered) = groups.get_mut(group) {
            remembered.left_at = Some(now);
        }
    });
}

/// The underline that just mounted under the active tab sliding over from the tab it left, as a
/// shared `layoutId` does: from that tab's centre and width to its own. The tab it left is in the
/// same tablist, or - for a `group` - in the one this tablist just replaced. Nothing moves the
/// first time a group shows an underline, or under reduced motion, where Motion drops a layout
/// animation outright.
pub fn slide_underline(underline: &web_sys::Element, group: Option<&'static str>) -> Option<Running> {
    let trigger = underline.parent_element()?;
    let list = trigger.closest("[role=tablist]").ok().flatten()?;
    let key = JsValue::from_str(UNDERLINE_LAST);
    let last = js_sys::Reflect::get(&list, &key)
        .ok()
        .and_then(|value| value.dyn_into::<web_sys::Element>().ok());
    let _ = js_sys::Reflect::set(&list, &key, &trigger);
    let to = trigger.get_bounding_client_rect();
    let origin = list.get_bounding_client_rect().left();
    let previous = group.and_then(|group| {
        GROUPS.with_borrow_mut(|groups| {
            groups.insert(
                group,
                Remembered {
                    offset: to.left() - origin,
                    width: to.width(),
                    left_at: None,
                },
            )
        })
    });
    let from = match last {
        Some(last) if last.is_same_node(Some(&trigger)) => return None,
        Some(last) if last.is_connected() => {
            let rect = last.get_bounding_client_rect();
            (rect.left(), rect.width())
        }
        Some(_) => return None,
        None => {
            let previous = previous?;
            let fresh = previous
                .left_at
                .is_some_and(|left_at| crate::dom::now() - left_at <= SWAP_WINDOW_MS);
            if !fresh {
                return None;
            }
            (origin + previous.offset, previous.width)
        }
    };
    if reduced_motion() || to.width() <= 0.0 {
        return None;
    }
    let shift = (from.0 + from.1 / 2.0) - (to.left() + to.width() / 2.0);
    let scale = from.1 / to.width();
    if shift.abs() < UNDERLINE_STILL_PX && (from.1 - to.width()).abs() < UNDERLINE_STILL_PX {
        return None;
    }
    animate(
        underline,
        &[
            &[(TRANSFORM, format!("translateX({shift}px) scaleX({scale})"))],
            &[(TRANSFORM, UNDERLINE_HERE.to_owned())],
        ],
        UNDERLINE_MS,
        EASE_OUT,
        false,
    )
}

/// The share a sidebar slide has got to: the computed `flex-grow`, which a running animation
/// writes, so a reversal starts from where the slide is rather than from where it was headed.
pub fn grow_of(element: &web_sys::Element) -> Option<f64> {
    computed(element, FLEX_GROW)?.parse().ok()
}

/// One pane of the sidebar row sliding its `flex-grow` from `from` to `to` on `--ease-drawer`.
/// `forwards` holds the last frame, for a pane about to go or to take its resting style.
pub fn slide_grow(element: &web_sys::Element, from: f64, to: f64, forwards: bool) -> Option<Running> {
    animate(
        element,
        &[&[(FLEX_GROW, from.to_string())], &[(FLEX_GROW, to.to_string())]],
        SIDEBAR_SLIDE_MS,
        EASE_DRAWER,
        forwards,
    )
}

/// Whether `element` is `display: contents`, a wrapper with no box of its own to animate.
pub fn displays_contents(element: &web_sys::Element) -> bool {
    computed(element, "display").as_deref() == Some("contents")
}

/// Where `running` has got `properties` to, read before it is cancelled: once cancelled the
/// element would read its resting style instead.
fn current(element: &web_sys::Element, properties: &[&'static str], running: &Running) -> Vec<(&'static str, String)> {
    let frame = properties
        .iter()
        .filter_map(|&property| Some((property, computed(element, property)?)))
        .collect();
    running.cancel();
    frame
}

fn computed(element: &web_sys::Element, property: &str) -> Option<String> {
    let style = web_sys::window()?.get_computed_style(element).ok().flatten()?;
    style
        .get_property_value(property)
        .ok()
        .filter(|value| !value.is_empty())
}

fn animate(
    element: &web_sys::Element,
    frames: &[&[(&str, String)]],
    ms: u32,
    easing: &str,
    forwards: bool,
) -> Option<Running> {
    let keyframes = js_sys::Array::new();
    for frame in frames {
        let keyframe = js_sys::Object::new();
        for (property, value) in *frame {
            set(&keyframe, &keyframe_key(property), &JsValue::from_str(value));
        }
        keyframes.push(&keyframe);
    }
    let options = js_sys::Object::new();
    set(&options, "duration", &JsValue::from(ms));
    set(&options, "easing", &JsValue::from_str(easing));
    set(
        &options,
        "fill",
        &JsValue::from_str(if forwards { "forwards" } else { "none" }),
    );
    let animation = call(element, "animate", &[keyframes.into(), options.into()])?;
    Some(Running(animation))
}

/// A keyframe names a property in camel case, as `element.style` does: `flex-grow` is `flexGrow`.
fn keyframe_key(property: &str) -> String {
    let mut parts = property.split('-');
    let mut key = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let mut letters = part.chars();
        if let Some(first) = letters.next() {
            key.extend(first.to_uppercase());
            key.push_str(letters.as_str());
        }
    }
    key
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_a_css_property_when_keyed_then_it_is_camel_cased_as_a_keyframe_wants() {
        assert_eq!(keyframe_key("flex-grow"), "flexGrow");
        assert_eq!(keyframe_key("opacity"), "opacity");
        assert_eq!(keyframe_key("border-top-left-radius"), "borderTopLeftRadius");
    }
}
