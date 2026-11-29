//! Where a floating surface goes: Radix's popper, which every menu and select list in Electron is
//! placed by. Below its trigger (or beside the pointer), aligned to one of the trigger's edges,
//! flipped to the other side when it does not fit, and slid back inside the window.
//!
//! Dioxus has no portal, so a surface is `position: fixed` wherever it is rendered. An ancestor
//! with a `transform` (a dialog is centred with one) then becomes its containing block and moves
//! it; [`place_on`] measures that offset with a probe and takes it back out.

use wasm_bindgen::JsCast;

/// Radix's `sideOffset` on a dropdown and a select: the gap between trigger and surface.
pub const TRIGGER_OFFSET_PX: f64 = 4.0;
/// `ContextMenu.Content`'s `sideOffset`: the pointer and the menu's corner are this far apart.
const POINTER_OFFSET_PX: f64 = 2.0;
/// Radix Select's `CONTENT_MARGIN`; a dropdown and a context menu use no padding at all.
pub const SELECT_PADDING_PX: f64 = 10.0;
pub const MENU_PADDING_PX: f64 = 0.0;

/// The probe's class: a fixed point at the containing block's origin, taking no room and no clicks.
pub const PROBE_CLASS: &str = "pointer-events-none invisible fixed top-0 left-0 size-0";

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn of(element: &web_sys::Element) -> Self {
        let rect = element.get_bounding_client_rect();
        Self {
            left: rect.left(),
            top: rect.top(),
            width: rect.width(),
            height: rect.height(),
        }
    }

    fn right(self) -> f64 {
        self.left + self.width
    }

    fn bottom(self) -> f64 {
        self.top + self.height
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Bottom,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Start,
    End,
}

/// What a surface hangs from, and how: `side`, `align` and `sideOffset` in Radix's terms.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    pub rect: Rect,
    pub side: Side,
    pub align: Align,
    pub offset: f64,
}

impl Anchor {
    /// A dropdown under its trigger: `DropdownContent` and `SelectContent` with `side="bottom"`.
    pub fn below(rect: Rect, align: Align) -> Self {
        Self {
            rect,
            side: Side::Bottom,
            align,
            offset: TRIGGER_OFFSET_PX,
        }
    }

    /// A context menu: Radix anchors it to a zero-size rect at the pointer, `side="right"`.
    pub fn pointer(x: f64, y: f64) -> Self {
        Self {
            rect: Rect {
                left: x,
                top: y,
                width: 0.0,
                height: 0.0,
            },
            side: Side::Right,
            align: Align::Start,
            offset: POINTER_OFFSET_PX,
        }
    }

    /// The trigger the selector names, under it; `None` when it is not on the page.
    pub fn below_element(selector: &str, align: Align) -> Option<Self> {
        let element = web_sys::window()?.document()?.query_selector(selector).ok().flatten()?;
        Some(Self::below(Rect::of(&element), align))
    }

    /// The same hanging from where its trigger is now: a pane that scrolled under an open
    /// surface moved the trigger, and the surface goes with it.
    pub fn moved_to(self, rect: Rect) -> Self {
        Self { rect, ..self }
    }
}

/// Where the surface's top-left corner goes, in viewport pixels, how tall it may grow before it
/// scrolls, and the `transform-origin` its enter scale grows from: the corner nearest the trigger.
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    pub left: f64,
    pub top: f64,
    pub available_height: f64,
    pub origin: String,
}

/// The first of the two sides that fits, or the roomier one when neither does: floating-ui's
/// `flip` with its `bestFit` fallback, along the main axis only.
fn flip(near: f64, far: f64, size: f64) -> bool {
    size > near && far > near
}

/// Slides `start` along an axis so `size` stays inside `[padding, extent - padding]`, pinning
/// the start edge when the surface is bigger than the room: floating-ui's `shift`.
fn shift(start: f64, size: f64, extent: f64, padding: f64) -> f64 {
    start.min(extent - padding - size).max(padding)
}

pub fn place(anchor: Anchor, size: (f64, f64), viewport: (f64, f64), padding: f64) -> Placement {
    let (width, height) = size;
    let (extent_x, extent_y) = viewport;
    let rect = anchor.rect;
    match anchor.side {
        Side::Bottom => {
            let below = extent_y - padding - (rect.bottom() + anchor.offset);
            let above = rect.top - anchor.offset - padding;
            let up = flip(below, above, height);
            let available_height = if up { above } else { below }.max(0.0);
            let top = if up {
                rect.top - anchor.offset - height.min(available_height)
            } else {
                rect.bottom() + anchor.offset
            };
            let start = match anchor.align {
                Align::Start => rect.left,
                Align::End => rect.right() - width,
            };
            let origin_x = match anchor.align {
                Align::Start => "0%",
                Align::End => "100%",
            };
            let origin_y = if up {
                format!("{}px", height.min(available_height))
            } else {
                "0px".to_owned()
            };
            Placement {
                left: shift(start, width, extent_x, padding),
                top,
                available_height,
                origin: format!("{origin_x} {origin_y}"),
            }
        }
        Side::Right => {
            let after = extent_x - padding - (rect.right() + anchor.offset);
            let before = rect.left - anchor.offset - padding;
            let back = flip(after, before, width);
            let left = if back {
                rect.left - anchor.offset - width
            } else {
                rect.right() + anchor.offset
            };
            let origin_x = if back { format!("{width}px") } else { "0px".to_owned() };
            Placement {
                left,
                top: shift(rect.top, height, extent_y, padding),
                available_height: (extent_y - 2.0 * padding).max(0.0),
                origin: format!("{origin_x} 0%"),
            }
        }
    }
}

fn viewport() -> Option<(f64, f64)> {
    let document = web_sys::window()?.document()?.document_element()?;
    Some((f64::from(document.client_width()), f64::from(document.client_height())))
}

/// Places a mounted surface by its anchor, writing the position straight onto its style so the
/// first frame it paints is the right one. Its size is the layout size, not the bounding box, so
/// the enter scale it starts at does not shrink the measurement; its offset is the probe's,
/// which sits at the containing block's origin.
pub fn place_on(
    surface: &web_sys::Element,
    probe: Option<&web_sys::Element>,
    anchor: Anchor,
    padding: f64,
) -> Option<Placement> {
    let html = surface.dyn_ref::<web_sys::HtmlElement>()?;
    let size = (f64::from(html.offset_width()), f64::from(html.offset_height()));
    let placement = place(anchor, size, viewport()?, padding);
    let origin = probe.map_or((0.0, 0.0), |probe| {
        let rect = Rect::of(probe);
        (rect.left, rect.top)
    });
    let style = html.style();
    let _ = style.set_property("left", &format!("{}px", placement.left - origin.0));
    let _ = style.set_property("top", &format!("{}px", placement.top - origin.1));
    let _ = style.set_property("transform-origin", &placement.origin);
    Some(placement)
}

/// A surface kept placed while it is open: floating-ui's `autoUpdate`, which Radix runs on every
/// popper, re-places it when its own size changes (the token box opens on a loading line and grows
/// when the answer lands). A surface is `w-max`, as Radix's popper wrapper is `min-width:
/// max-content`: a fixed box left at its trigger's edge would otherwise shrink to the room left
/// before the window's edge, be measured that narrow, and widen again once it was moved.
pub struct Follow {
    observer: web_sys::ResizeObserver,
    _callback: wasm_bindgen::closure::Closure<dyn FnMut(js_sys::Array)>,
    scroll: Option<wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>>,
}

impl Drop for Follow {
    fn drop(&mut self) {
        self.observer.disconnect();
        if let (Some(scroll), Some(window)) = (self.scroll.as_ref(), web_sys::window()) {
            let _ =
                window.remove_event_listener_with_callback_and_bool("scroll", scroll.as_ref().unchecked_ref(), true);
        }
    }
}

/// Where an open surface keeps its [`Follow`]: a hook, so it stops when the surface unmounts.
#[derive(Clone, Default)]
pub struct Following(std::rc::Rc<std::cell::RefCell<Option<Follow>>>);

impl Following {
    pub fn set(&self, follow: Option<Follow>) {
        *self.0.borrow_mut() = follow;
    }
}

/// Places `surface` now and again whenever its size changes, until the returned [`Follow`] is
/// dropped; `then` sees each placement (a select caps its height with it). The probe is the
/// surface's previous sibling.
pub fn follow(
    surface: &web_sys::Element,
    anchor: Anchor,
    padding: f64,
    then: impl Fn(&web_sys::Element, &Placement) + 'static,
) -> Option<Follow> {
    follow_from(surface, None, anchor, padding, then)
}

/// [`follow`], and also re-measuring `trigger` whenever anything outside the surface scrolls or
/// the trigger changes size: `autoUpdate`'s `ancestorScroll` and `elementResize` on the reference.
/// A list opened in a pane that then scrolls would otherwise stay where the trigger was.
pub fn follow_trigger(
    surface: &web_sys::Element,
    trigger: &web_sys::Element,
    anchor: Anchor,
    padding: f64,
    then: impl Fn(&web_sys::Element, &Placement) + 'static,
) -> Option<Follow> {
    follow_from(surface, Some(trigger.clone()), anchor, padding, then)
}

fn follow_from(
    surface: &web_sys::Element,
    trigger: Option<web_sys::Element>,
    anchor: Anchor,
    padding: f64,
    then: impl Fn(&web_sys::Element, &Placement) + 'static,
) -> Option<Follow> {
    let anchor = std::rc::Rc::new(std::cell::Cell::new(anchor));
    let place = std::rc::Rc::new({
        let surface = surface.clone();
        let trigger = trigger.clone();
        move || {
            if let Some(trigger) = trigger.as_ref() {
                anchor.set(anchor.get().moved_to(Rect::of(trigger)));
            }
            let probe = surface.previous_element_sibling();
            if let Some(placement) = place_on(&surface, probe.as_ref(), anchor.get(), padding) {
                then(&surface, &placement);
            }
        }
    });
    place();
    let callback = wasm_bindgen::closure::Closure::<dyn FnMut(js_sys::Array)>::new({
        let place = place.clone();
        move |_| place()
    });
    let observer = web_sys::ResizeObserver::new(callback.as_ref().unchecked_ref()).ok()?;
    observer.observe(surface);
    let scroll = trigger.map(|trigger| {
        observer.observe(&trigger);
        let surface = surface.clone();
        let scroll = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
            // The list scrolling its own rows moves nothing it hangs from.
            let inside = event
                .target()
                .and_then(|target| target.dyn_into::<web_sys::Node>().ok())
                .is_some_and(|node| surface.contains(Some(&node)));
            if !inside {
                place();
            }
        });
        if let Some(window) = web_sys::window() {
            // Capture: a scroll event does not bubble, so only the window's capture sees every pane's.
            let _ = window.add_event_listener_with_callback_and_bool("scroll", scroll.as_ref().unchecked_ref(), true);
        }
        scroll
    });
    Some(Follow {
        observer,
        _callback: callback,
        scroll,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEWPORT: (f64, f64) = (1200.0, 800.0);

    fn trigger(left: f64, top: f64) -> Rect {
        Rect {
            left,
            top,
            width: 28.0,
            height: 28.0,
        }
    }

    #[test]
    fn given_a_trigger_with_room_below_when_placed_then_the_surface_hangs_under_it_from_its_start() {
        let placement = place(
            Anchor::below(trigger(100.0, 40.0), Align::Start),
            (176.0, 80.0),
            VIEWPORT,
            0.0,
        );
        assert_eq!((placement.left, placement.top), (100.0, 72.0));
        assert_eq!(placement.origin, "0% 0px");
    }

    #[test]
    fn given_end_alignment_when_placed_then_the_right_edges_line_up() {
        let placement = place(
            Anchor::below(trigger(1100.0, 40.0), Align::End),
            (176.0, 80.0),
            VIEWPORT,
            0.0,
        );
        assert_eq!(placement.left, 1128.0 - 176.0);
        assert_eq!(placement.origin, "100% 0px");
    }

    #[test]
    fn given_a_surface_wider_than_the_room_on_its_side_when_placed_then_it_shifts_inside() {
        let placement = place(
            Anchor::below(trigger(1150.0, 40.0), Align::Start),
            (176.0, 80.0),
            VIEWPORT,
            10.0,
        );
        assert_eq!(placement.left, 1200.0 - 10.0 - 176.0);
        let placement = place(
            Anchor::below(trigger(4.0, 40.0), Align::End),
            (176.0, 80.0),
            VIEWPORT,
            10.0,
        );
        assert_eq!(placement.left, 10.0);
    }

    #[test]
    fn given_no_room_below_when_placed_then_it_flips_above_and_grows_from_its_bottom() {
        let placement = place(
            Anchor::below(trigger(100.0, 700.0), Align::Start),
            (176.0, 200.0),
            VIEWPORT,
            0.0,
        );
        assert_eq!(placement.top, 700.0 - 4.0 - 200.0);
        assert_eq!(placement.origin, "0% 200px");
    }

    #[test]
    fn given_no_room_either_side_when_placed_then_the_roomier_side_wins_and_bounds_the_height() {
        let placement = place(
            Anchor::below(trigger(100.0, 300.0), Align::Start),
            (176.0, 900.0),
            VIEWPORT,
            10.0,
        );
        assert_eq!(placement.top, 332.0);
        assert_eq!(placement.available_height, 800.0 - 10.0 - 332.0);
    }

    #[test]
    fn given_a_trigger_that_scrolled_when_the_anchor_moves_then_the_surface_hangs_under_its_new_place() {
        let anchor = Anchor::below(trigger(100.0, 140.0), Align::Start);
        let moved = anchor.moved_to(trigger(100.0, 100.0));
        assert_eq!(
            (moved.side, moved.align, moved.offset),
            (anchor.side, anchor.align, anchor.offset)
        );
        let placement = place(moved, (176.0, 80.0), VIEWPORT, SELECT_PADDING_PX);
        assert_eq!((placement.left, placement.top), (100.0, 132.0));
    }

    #[test]
    fn given_a_pointer_when_placed_then_the_menu_opens_right_and_down_from_it() {
        let placement = place(Anchor::pointer(200.0, 300.0), (176.0, 120.0), VIEWPORT, 0.0);
        assert_eq!((placement.left, placement.top), (202.0, 300.0));
        assert_eq!(placement.origin, "0px 0%");
    }

    #[test]
    fn given_a_pointer_near_the_right_and_bottom_edges_when_placed_then_it_flips_left_and_slides_up() {
        let placement = place(Anchor::pointer(1150.0, 760.0), (176.0, 120.0), VIEWPORT, 0.0);
        assert_eq!((placement.left, placement.top), (1150.0 - 2.0 - 176.0, 800.0 - 120.0));
        assert_eq!(placement.origin, "176px 0%");
    }
}
