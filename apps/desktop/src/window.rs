//! The one window, and what the page finds on `window` before its first script runs.

use appearance::apply::preference_declarations;
use appearance::color::rgb;
use appearance::preferences::Preferences;
use protocol::session::Layout;
use serde::Serialize;
use tauri::window::Color;
use tauri::{AppHandle, Manager, Runtime, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use crate::store::WindowBounds;

pub const MAIN_LABEL: &str = "main";
const TITLE: &str = "preman";
/// `main.ts`'s floor; the first-launch size is the store's default bounds.
const MIN_WIDTH: f64 = 900.0;
const MIN_HEIGHT: f64 = 560.0;
/// The content size the app tests pin, as `test/app/harness.ts` does for Electron, so a layout
/// assertion never depends on the screen it runs on: the first-launch size of a throwaway profile.
#[cfg(feature = "e2e")]
const E2E_SIZE: (f64, f64) = (1200.0, 800.0);
/// The frontend half of the WebDriver plugin (`tests/e2e/vite.plugin.config.ts` writes it). Only an
/// `e2e` build has it, so the page itself never imports test code.
#[cfg(feature = "e2e")]
const E2E_PLUGIN_SCRIPT: &str = include_str!("../e2e/generated/wdio-plugin.js");
/// How far the traffic lights sit from the window's left edge, and how tall they are: the bar is
/// what centres them vertically.
#[cfg(any(target_os = "macos", test))]
pub const TRAFFIC_LIGHT_INSET_PX: f64 = 12.0;
#[cfg(any(target_os = "macos", test))]
pub const TRAFFIC_LIGHT_HEIGHT_PX: f64 = 12.0;
/// The room the traffic lights take at the start of the title bar; constant across densities.
pub const TITLE_BAR_GUTTER_PX: f64 = 76.0;
const OPAQUE: u8 = 255;

/// The `window.__PREMAN_BOOT__` the page reads (`apps/web/src/bridge.rs`'s `Boot`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Boot<'a> {
    preferences: &'a Preferences,
    title_bar_gutter: f64,
    layout: &'a Layout,
}

/// Where the traffic lights go for a bar of this height: `main.ts`'s `trafficLightPosition`.
#[cfg(any(target_os = "macos", test))]
pub fn traffic_light_position(bar_height_px: f64) -> (f64, f64) {
    (
        TRAFFIC_LIGHT_INSET_PX,
        ((bar_height_px - TRAFFIC_LIGHT_HEIGHT_PX) / 2.0).round(),
    )
}

pub fn background(preferences: &Preferences) -> Color {
    let colour = rgb(&preferences.window_background());
    // Channels out of `rgb` are whole numbers in 0..=255 by construction.
    Color(colour.r as u8, colour.g as u8, colour.b as u8, OPAQUE)
}

fn gutter() -> f64 {
    if cfg!(target_os = "macos") {
        TITLE_BAR_GUTTER_PX
    } else {
        0.0
    }
}

/// Runs before any script of the page: the stored preferences for the page to start from, and
/// every custom property already written, so the first frame the webview paints is the chosen
/// theme rather than `app.css`'s literals corrected once the wasm has loaded. ADR-022's synchronous
/// preload read, in the shape a webview offers it.
pub fn boot_script(preferences: &Preferences, layout: &Layout) -> String {
    let boot = Boot {
        preferences,
        title_bar_gutter: gutter(),
        layout,
    };
    let declarations: Vec<(String, Option<String>)> =
        preference_declarations(preferences.theme(), &preferences.appearance())
            .into_iter()
            .map(|declaration| (declaration.name, declaration.value))
            .collect();
    let boot = serde_json::to_string(&boot).unwrap_or_else(|_| "{}".to_owned());
    let declarations = serde_json::to_string(&declarations).unwrap_or_else(|_| "[]".to_owned());
    format!(
        "window.__PREMAN_BOOT__ = {boot};\n\
         (function () {{\n\
           var apply = function () {{\n\
             var style = document.documentElement.style;\n\
             {declarations}.forEach(function (d) {{ d[1] === null ? style.removeProperty(d[0]) : style.setProperty(d[0], d[1]); }});\n\
           }};\n\
           if (document.documentElement) apply(); else document.addEventListener('readystatechange', apply, {{ once: true }});\n\
           var report = function (message) {{\n\
             var tauri = window.__TAURI__;\n\
             if (tauri) tauri.core.invoke('page_error', {{ message: String(message) }});\n\
           }};\n\
           window.addEventListener('error', function (e) {{ report(e.message + ' at ' + e.filename + ':' + e.lineno); }});\n\
           window.addEventListener('unhandledrejection', function (e) {{ report(e.reason && e.reason.stack || e.reason); }});\n\
           var error = console.error;\n\
           console.error = function () {{ report(Array.prototype.join.call(arguments, ' ')); error.apply(console, arguments); }};\n\
         }})();\n"
    )
}

/// The window where it was last closed (`createWindow`): the stored size, and the stored place
/// when there is one.
pub fn create<R: Runtime>(
    app: &AppHandle<R>,
    preferences: &Preferences,
    layout: &Layout,
    bounds: WindowBounds,
) -> tauri::Result<WebviewWindow<R>> {
    let builder = WebviewWindowBuilder::new(app, MAIN_LABEL, WebviewUrl::default())
        .title(TITLE)
        .inner_size(bounds.width, bounds.height)
        .min_inner_size(MIN_WIDTH, MIN_HEIGHT)
        .background_color(background(preferences))
        // Shown once the page has painted (`page_ready`), as Electron's `ready-to-show`.
        .visible(false)
        .initialization_script(boot_script(preferences, layout));
    let builder = match (bounds.x, bounds.y) {
        (Some(x), Some(y)) => builder.position(x, y),
        _ => builder,
    };
    #[cfg(feature = "e2e")]
    let builder = match bounds.x {
        None => builder.inner_size(E2E_SIZE.0, E2E_SIZE.1),
        Some(_) => builder,
    }
    .initialization_script(E2E_PLUGIN_SCRIPT);
    // No `traffic_light_position`: tao would re-apply that first value on every redraw and undo a
    // live move, so `traffic_lights` places the buttons instead (ADR-029).
    #[cfg(target_os = "macos")]
    let builder = builder
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true);
    let window = builder.build()?;
    #[cfg(target_os = "macos")]
    crate::traffic_lights::attach(&window, traffic_light_position(preferences.bar_height_px()))?;
    Ok(window)
}

/// `getBounds()` in logical points, what the store keeps: the frame's place, and the inner size
/// that `create` and `set_size` take. On macOS the overlay title bar makes the two sizes one; on
/// Linux the outer one adds the decorations, and storing it grew the window by them on every
/// launch.
pub fn bounds<R: Runtime>(window: &WebviewWindow<R>) -> Option<WindowBounds> {
    let scale = window.scale_factor().ok()?;
    let position = window.outer_position().ok()?.to_logical::<f64>(scale);
    let size = window.inner_size().ok()?.to_logical::<f64>(scale);
    Some(WindowBounds {
        x: Some(position.x.round()),
        y: Some(position.y.round()),
        width: size.width.round(),
        height: size.height.round(),
    })
}

/// Repaints what no stylesheet reaches after a preference changed: the background, and on macOS
/// the window buttons, which centre in a bar whose height is the density's.
pub fn apply_chrome<R: Runtime>(app: &AppHandle<R>, preferences: &Preferences) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window(MAIN_LABEL) {
        window.set_background_color(Some(background(preferences)))?;
        #[cfg(target_os = "macos")]
        crate::traffic_lights::place(&window, traffic_light_position(preferences.bar_height_px()))?;
    }
    Ok(())
}

/// What a double click on the title bar does: System Settings' "Double-click a window's title
/// bar to", which Electron reads for a `hiddenInset` window's drag region and so does this.
#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoubleClick {
    Zoom,
    Minimise,
    Nothing,
}

/// `AppleActionOnDoubleClick` as Electron maps it: `Minimize` and `None` are the two that are not
/// a zoom; `Maximize`, `Fill`, a missing key and anything newer all zoom.
#[cfg(any(target_os = "macos", test))]
pub fn double_click_action(setting: Option<&str>) -> DoubleClick {
    match setting {
        Some("Minimize") => DoubleClick::Minimise,
        Some("None") => DoubleClick::Nothing,
        _ => DoubleClick::Zoom,
    }
}

#[cfg(target_os = "macos")]
fn double_click_setting() -> Option<String> {
    use objc2_foundation::{NSString, NSUserDefaults};
    let key = NSString::from_str("AppleActionOnDoubleClick");
    NSUserDefaults::standardUserDefaults()
        .stringForKey(&key)
        .map(|value| value.to_string())
}

/// A double click on the title bar, done the way the system says: on macOS with AppKit's own
/// zoom and miniaturize, elsewhere as the maximise toggle the window's own button is.
pub fn title_bar_double_click<R: Runtime>(window: &WebviewWindow<R>) -> tauri::Result<()> {
    #[cfg(target_os = "macos")]
    {
        match double_click_action(double_click_setting().as_deref()) {
            DoubleClick::Zoom => crate::traffic_lights::perform(window, false),
            DoubleClick::Minimise => crate::traffic_lights::perform(window, true),
            DoubleClick::Nothing => Ok(()),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        if window.is_maximized()? {
            window.unmaximize()
        } else {
            window.maximize()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use appearance::density::Density;

    #[test]
    fn given_the_double_click_setting_when_mapped_then_only_minimize_and_none_are_not_a_zoom() {
        assert_eq!(double_click_action(Some("Minimize")), DoubleClick::Minimise);
        assert_eq!(double_click_action(Some("None")), DoubleClick::Nothing);
        assert_eq!(double_click_action(Some("Maximize")), DoubleClick::Zoom);
        assert_eq!(double_click_action(Some("Fill")), DoubleClick::Zoom);
        assert_eq!(double_click_action(None), DoubleClick::Zoom);
    }

    #[test]
    fn traffic_lights_centre_in_each_bar() {
        assert_eq!(traffic_light_position(Density::Default.tokens().bar), (12.0, 14.0));
        assert_eq!(traffic_light_position(Density::Compact.tokens().bar), (12.0, 12.0));
        assert_eq!(traffic_light_position(Density::Comfortable.tokens().bar), (12.0, 16.0));
    }

    #[test]
    fn boot_script_carries_preferences_and_every_token() {
        let script = boot_script(&Preferences::default(), &Layout::default());
        assert!(script.starts_with("window.__PREMAN_BOOT__ = {\"preferences\":{\"themeId\":\"preman-dark\""));
        assert!(script.contains(r##"["--color-canvas","#0e1016"]"##));
        assert!(script.contains(r##"["--color-frame","#20232c"]"##));
        assert!(script.contains(r#"["--font-user-mono",null]"#));
        assert_eq!(background(&Preferences::default()), Color(0x20, 0x23, 0x2c, OPAQUE));
    }
}
