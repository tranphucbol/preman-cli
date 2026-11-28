//! The application menu: `main.ts`'s template, item for item.
//!
//! Open Workspace… is the shell's own (`main.rs`'s `open_workspace_dialog`); every other item the
//! page acts on is sent to it as a `menu` event carrying the item's id. Check for Updates… is both:
//! the shell starts the check (`updates.rs`) and the page opens Settings to show it. Migrate from
//! Postman… stays disabled until migration is ported, so the menu shows what is coming without
//! offering what is not there.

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

/// The items that are only placeholders until their feature is ported.
const NOT_YET: bool = false;

fn file_menu<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Submenu<R>> {
    let item = |id: &str, text: &str| MenuItemBuilder::with_id(id, text).build(app);
    let open = MenuItemBuilder::with_id(OPEN_WORKSPACE, "Open Workspace…")
        .accelerator("CmdOrCtrl+Shift+O")
        .build(app)?;
    let migrate = MenuItemBuilder::with_id(MIGRATE_POSTMAN, "Migrate from Postman…")
        .enabled(NOT_YET)
        .build(app)?;
    let builder = SubmenuBuilder::new(app, "File")
        .item(&open)
        .item(&item(CREATE_WORKSPACE, "Create New Workspace…")?)
        .item(&migrate)
        .item(&item(IMPORT_COMMAND, "Import from cURL or grpcurl…")?)
        .item(&item(COPY_COMMAND, "Copy as cURL or grpcurl")?);
    let builder = if cfg!(target_os = "macos") {
        builder.separator().close_window()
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
    let view = SubmenuBuilder::new(app, "View").fullscreen().build()?;
    let window = SubmenuBuilder::new(app, "Window")
        .minimize()
        .maximize()
        .separator()
        .close_window()
        .build()?;
    menu.append_items(&[&edit, &view, &window])?;
    Ok(menu)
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
