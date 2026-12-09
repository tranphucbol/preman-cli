//! The application menu: `main.ts`'s template, item for item.
//!
//! Open Workspace… is the shell's own (`main.rs`'s `open_workspace_dialog`); every other item the
//! page acts on is sent to it as a `menu` event carrying the item's id. The View menu's reload and
//! zoom items are the shell's too, standing in for Electron's `viewMenu` role. Check for Updates…
//! is both: the shell starts the check (`updates.rs`) and the page opens Settings to show it.

use tauri::menu::{Menu, MenuItemBuilder, Submenu, SubmenuBuilder};
use tauri::{AppHandle, Emitter, Runtime};

pub const MENU_EVENT: &str = "menu";
pub const SETTINGS: &str = "settings";
pub const CHECK_FOR_UPDATES: &str = "check-for-updates";
pub const OPEN_WORKSPACE: &str = "open-workspace";
const CREATE_WORKSPACE: &str = "create-workspace";
const MIGRATE_POSTMAN: &str = "migrate-postman";
const IMPORT_COMMAND: &str = "import-command";
const COPY_COMMAND: &str = "copy-command";
pub const RELOAD: &str = "reload";
pub const FORCE_RELOAD: &str = "force-reload";
pub const TOGGLE_DEVTOOLS: &str = "toggle-devtools";
pub const RESET_ZOOM: &str = "reset-zoom";
pub const ZOOM_IN: &str = "zoom-in";
pub const ZOOM_OUT: &str = "zoom-out";

fn file_menu<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Submenu<R>> {
    let item = |id: &str, text: &str| MenuItemBuilder::with_id(id, text).build(app);
    let open = MenuItemBuilder::with_id(OPEN_WORKSPACE, "Open Workspace…")
        .accelerator("CmdOrCtrl+Shift+O")
        .build(app)?;
    let builder = SubmenuBuilder::new(app, "File")
        .item(
            &MenuItemBuilder::with_id("new-request", "New Request…")
                .accelerator("CmdOrCtrl+T")
                .build(app)?,
        )
        .item(&open)
        .item(&item(CREATE_WORKSPACE, "Create New Workspace…")?)
        .item(&item(MIGRATE_POSTMAN, "Migrate from Postman…")?)
        .item(&item(IMPORT_COMMAND, "Import from cURL or grpcurl…")?)
        .item(&item(COPY_COMMAND, "Copy as cURL or grpcurl")?)
        .separator()
        .item(
            &MenuItemBuilder::with_id("close-tab", "Close Tab")
                .accelerator("CmdOrCtrl+W")
                .build(app)?,
        )
        .item(
            &MenuItemBuilder::with_id("force-close-tab", "Force Close Tab")
                .accelerator("Alt+CmdOrCtrl+W")
                .build(app)?,
        );
    let builder = if cfg!(target_os = "macos") {
        builder
    } else {
        builder.separator().item(&settings_item(app)?).separator().quit()
    };
    builder.build()
}

fn settings_item<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<tauri::menu::MenuItem<R>> {
    MenuItemBuilder::with_id(SETTINGS, "Settings…")
        .accelerator("CmdOrCtrl+,")
        .build(app)
}

pub fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    let menu = Menu::new(app)?;
    if cfg!(target_os = "macos") {
        let updates = MenuItemBuilder::with_id(CHECK_FOR_UPDATES, "Check for Updates…").build(app)?;
        let app_menu = SubmenuBuilder::new(app, "preman")
            .about(None)
            .separator()
            .item(&updates)
            .separator()
            .item(&settings_item(app)?)
            .separator()
            .services()
            .separator()
            .hide()
            .hide_others()
            .show_all()
            .separator()
            .quit()
            .build()?;
        menu.append(&app_menu)?;
    }
    menu.append(&file_menu(app)?)?;
    let edit = SubmenuBuilder::new(app, "Edit")
        .undo()
        .redo()
        .separator()
        .cut()
        .copy()
        .paste()
        .select_all()
        .build()?;
    let window = SubmenuBuilder::new(app, "Window").minimize().maximize().build()?;
    menu.append_items(&[&edit, &view_menu(app)?, &window])?;
    Ok(menu)
}

/// Electron's `viewMenu` role: reload, the developer tools where the build has them, zoom, and
/// full screen. Tauri has no such role, so the items are the shell's own (`main.rs`'s `on_menu`).
fn view_menu<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Submenu<R>> {
    let item = |id: &str, text: &str, keys: &str| MenuItemBuilder::with_id(id, text).accelerator(keys).build(app);
    let builder = SubmenuBuilder::new(app, "View")
        .item(&item(RELOAD, "Reload", "CmdOrCtrl+R")?)
        .item(&item(FORCE_RELOAD, "Force Reload", "CmdOrCtrl+Shift+R")?);
    // Tauri compiles the inspector into debug builds only; a release has no tools to toggle.
    let builder = if cfg!(debug_assertions) {
        builder.item(&item(TOGGLE_DEVTOOLS, "Toggle Developer Tools", "Alt+CmdOrCtrl+I")?)
    } else {
        builder
    };
    builder
        .separator()
        .item(&item(RESET_ZOOM, "Actual Size", "CmdOrCtrl+0")?)
        .item(&item(ZOOM_IN, "Zoom In", "CmdOrCtrl+=")?)
        .item(&item(ZOOM_OUT, "Zoom Out", "CmdOrCtrl+-")?)
        .separator()
        .fullscreen()
        .build()
}

/// Chromium's zoom step: each level is 20% more than the last, as Electron's `zoomIn` moves it.
const ZOOM_BASE: f64 = 1.2;
const ZOOM_STEP: f64 = 0.5;
const ZOOM_LIMIT: f64 = 9.0;

/// The zoom level after `id`, from `level`; `None` for an item that is not a zoom.
pub fn zoom_level(id: &str, level: f64) -> Option<f64> {
    match id {
        RESET_ZOOM => Some(0.0),
        ZOOM_IN => Some((level + ZOOM_STEP).min(ZOOM_LIMIT)),
        ZOOM_OUT => Some((level - ZOOM_STEP).max(-ZOOM_LIMIT)),
        _ => None,
    }
}

/// The page scale a zoom level stands for.
pub fn zoom_factor(level: f64) -> f64 {
    ZOOM_BASE.powf(level)
}

/// The menu bar as text, for the e2e suite to compare with Electron's template.
#[cfg(feature = "e2e")]
pub fn describe<R: Runtime>(bar: &Menu<R>) -> Vec<(String, Vec<String>)> {
    use tauri::menu::MenuItemKind;
    let text = |item: &MenuItemKind<R>| -> String {
        let (text, enabled) = match item {
            MenuItemKind::MenuItem(item) => (item.text(), item.is_enabled()),
            MenuItemKind::Predefined(item) => (item.text(), Ok(true)),
            MenuItemKind::Submenu(item) => (item.text(), item.is_enabled()),
            MenuItemKind::Check(item) => (item.text(), item.is_enabled()),
            MenuItemKind::Icon(item) => (item.text(), item.is_enabled()),
        };
        let text = text.unwrap_or_default();
        match enabled {
            Ok(false) => format!("{text} (disabled)"),
            _ if text.is_empty() => SEPARATOR_TEXT.to_owned(),
            _ => text,
        }
    };
    bar.items()
        .unwrap_or_default()
        .iter()
        .filter_map(|kind| match kind {
            MenuItemKind::Submenu(submenu) => Some((
                submenu.text().unwrap_or_default(),
                submenu.items().unwrap_or_default().iter().map(text).collect(),
            )),
            _ => None,
        })
        .collect()
}

#[cfg(feature = "e2e")]
const SEPARATOR_TEXT: &str = "-";

/// Every custom item reaches the page; the predefined ones never get here.
pub fn forward<R: Runtime>(app: &AppHandle<R>, id: &str) {
    let _ = app.emit(MENU_EVENT, id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_zoom_items_when_chosen_then_the_level_moves_as_chromium_moves_it() {
        assert_eq!(zoom_level(ZOOM_IN, 0.0), Some(0.5));
        assert_eq!(zoom_level(ZOOM_OUT, 0.0), Some(-0.5));
        assert_eq!(zoom_level(RESET_ZOOM, 3.5), Some(0.0));
        assert_eq!(zoom_level(ZOOM_IN, ZOOM_LIMIT), Some(ZOOM_LIMIT));
        assert_eq!(zoom_level(RELOAD, 1.0), None);
        assert!((zoom_factor(1.0) - 1.2).abs() < f64::EPSILON);
    }
}
