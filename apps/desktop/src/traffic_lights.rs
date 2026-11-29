//! ADR-029: the macOS window buttons follow the title bar's height live, as Electron's
//! `setWindowButtonPosition` does. The only module in the desktop crates that may write `unsafe`.
//!
//! Tauri sets the position once, at build time, and keeps no public way to change it: tao stores
//! the inset on its view and re-applies that first value on every redraw, so moving the buttons
//! beside it would last until the next resize. The window is therefore built without
//! `traffic_light_position`, and this module owns the placement for the window's whole life: once
//! at creation, again on every density change, and again whenever AppKit lays the title bar out
//! afresh (a resize, leaving full screen, a scale change). The arithmetic is tao's
//! `inset_traffic_lights`, so the first frame matches what the builder option drew.

use std::sync::Mutex;

use objc2::MainThreadMarker;
use objc2_app_kit::{NSView, NSWindow, NSWindowButton};
use tauri::{Manager, Runtime, WebviewWindow, WindowEvent};

use crate::window::TRAFFIC_LIGHT_HEIGHT_PX;

/// Where the buttons go: the position `window::traffic_light_position` gives for the current bar.
#[derive(Default)]
struct Placement(Mutex<(f64, f64)>);

/// Places the buttons now and keeps them there for the window's lifetime.
pub fn attach<R: Runtime>(window: &WebviewWindow<R>, position: (f64, f64)) -> tauri::Result<()> {
    window.manage(Placement(Mutex::new(position)));
    let target = window.clone();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. }) {
            drop(reapply(&target));
        }
    });
    reapply(window)
}

/// Moves the buttons to `position` and remembers it for the next relayout.
pub fn place<R: Runtime>(window: &WebviewWindow<R>, position: (f64, f64)) -> tauri::Result<()> {
    if let Some(placement) = window.try_state::<Placement>() {
        *placement.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = position;
    }
    reapply(window)
}

/// The close button's left, top and height, in points from the window's top-left: what a test
/// reads to see that the buttons moved and sit centred in the bar.
#[cfg(feature = "e2e")]
pub fn close_button_frame<R: Runtime>(window: &WebviewWindow<R>) -> Option<(f64, f64, f64)> {
    with_ns_window(window, |ns_window| {
        let close = ns_window.standardWindowButton(NSWindowButton::CloseButton)?;
        let frame = close.convertRect_toView(close.bounds(), None);
        Some((
            frame.origin.x,
            ns_window.frame().size.height - frame.origin.y - frame.size.height,
            frame.size.height,
        ))
    })
    .flatten()
}

/// What the green and the yellow button do, for a double click on the title bar: `performZoom:`
/// and `performMiniaturize:`, so the zoom is AppKit's own (a fill on a recent macOS) and animates
/// as the button's does.
pub fn perform<R: Runtime>(window: &WebviewWindow<R>, minimise: bool) -> tauri::Result<()> {
    let target = window.clone();
    window.run_on_main_thread(move || {
        with_ns_window(&target, |ns_window| {
            if minimise {
                ns_window.performMiniaturize(None);
            } else {
                ns_window.performZoom(None);
            }
        });
    })
}

fn reapply<R: Runtime>(window: &WebviewWindow<R>) -> tauri::Result<()> {
    let target = window.clone();
    window.run_on_main_thread(move || {
        let position = match target.try_state::<Placement>() {
            Some(placement) => *placement.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()),
            None => return,
        };
        with_ns_window(&target, |ns_window| inset(ns_window, position));
    })
}

/// Runs `body` with the window's `NSWindow`, on the main thread only: AppKit objects are not to be
/// touched from any other.
fn with_ns_window<R: Runtime, T>(window: &WebviewWindow<R>, body: impl FnOnce(&NSWindow) -> T) -> Option<T> {
    MainThreadMarker::new()?;
    let pointer = window.ns_window().ok()?.cast::<NSWindow>();
    // SAFETY: `ns_window` is the `NSWindow *` tao created for this window and keeps alive while the
    // `WebviewWindow` handle exists, which outlives this borrow; null is filtered by `as_ref`; and
    // the marker above proves this is the main thread, the only one AppKit allows here.
    let ns_window = unsafe { pointer.as_ref() }?;
    Some(body(ns_window))
}

/// tao's `inset_traffic_lights`, less its vertical offset: grow the title bar's container until
/// the buttons sit where `y` says, then line the three up from `x`, keeping AppKit's spacing.
///
/// `y` is Electron's: the top of a 12px light, so `(bar - 12) / 2` centres it. tao instead adds
/// `y` to the container and leaves the button wherever AppKit put it inside, which drew the
/// lights 9pt too high; centring the button's own frame on the light is what Electron shows.
fn inset(window: &NSWindow, (x, y): (f64, f64)) -> Option<()> {
    let close = window.standardWindowButton(NSWindowButton::CloseButton)?;
    let miniaturize = window.standardWindowButton(NSWindowButton::MiniaturizeButton)?;
    let zoom = window.standardWindowButton(NSWindowButton::ZoomButton)?;
    // SAFETY: `superview` only reads the view hierarchy; it is `unsafe` in objc2 because the
    // returned view may be mutated elsewhere, and nothing else mutates it on this, the main thread.
    let container: objc2::rc::Retained<NSView> = unsafe { close.superview()?.superview()? };
    let close_frame = close.frame();
    let top = y - (close_frame.size.height - TRAFFIC_LIGHT_HEIGHT_PX) / 2.0;
    let mut bar = container.frame();
    // The container is not flipped: the button's distance from the container's top edge is the
    // container's height less the button's own origin and height.
    bar.size.height = top + close_frame.origin.y + close_frame.size.height;
    bar.origin.y = window.frame().size.height - bar.size.height;
    container.setFrame(bar);
    let spacing = miniaturize.frame().origin.x - close_frame.origin.x;
    let mut left = x;
    for button in [close, miniaturize, zoom] {
        let mut origin = button.frame().origin;
        origin.x = left;
        button.setFrameOrigin(origin);
        left += spacing;
    }
    Some(())
}
