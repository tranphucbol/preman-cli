//! `panes/CommandPalette.tsx` and `App.tsx`'s `Palette`: one box that reaches every request, every
//! environment and every command. Keyboard first: Up, Down, Enter and Escape are the contract.
//!
//! The ranking stops at `PALETTE_LIMIT` rows, so the list mounts at most that many; Electron
//! virtualises the same capped list, which here is a scroll box of plain rows.

use dioxus::prelude::*;
use wasm_bindgen::JsCast;

use crate::bridge;
use crate::dom;
use crate::icons::{self, ICON_SIZE, glyph};
use crate::model::palette::{
    Held, PALETTE_LIMIT, PaletteItem, PaletteKind, PaletteRow, RowAction, commands, palette_items, rank_palette,
    row_action,
};
use crate::model::reflection::CHOOSE_PROTO_ID;
use crate::search_pane::SearchStore;
use crate::session::{ImportAsk, Overlay, SessionStore, open_node};
use crate::shell::{ask_create_environment, ask_create_workspace, save_active, send_active};
use crate::workspace::WorkspaceStore;

/// No scrim or modal motion: Cmd+K is pressed a hundred times a day (decision 26).
const OVERLAY_CLASS: &str = "fixed inset-0 z-menu bg-black/50";
const CONTENT_CLASS: &str = "fixed left-1/2 top-24 z-menu w-[36rem] max-w-[calc(100vw-2rem)] -translate-x-1/2 overflow-hidden rounded-dialog border border-line-strong bg-panel shadow-dialog";
const INPUT_CLASS: &str = "w-full border-b border-line bg-transparent px-3 py-2.5 text-sm text-ink placeholder:text-ink-faint focus:outline-none";
const ROW_CLASS: &str = "flex w-full items-center gap-2 px-3 text-left";
/// A group's heading takes a row's height, so the list's height stays a count of lines.
const HEADING_CLASS: &str = "flex items-end truncate px-3 pb-1 font-mono text-2xs text-ink-faint";
const NOTICE_CLASS: &str = "flex flex-col gap-2 border-b border-line px-3 py-2.5 text-xs text-ink-dim";
const FOOTER_CLASS: &str = "flex flex-col gap-2 border-t border-line px-3 py-2.5 text-xs text-ink-dim";
const VISIBLE_ROWS: usize = 10;
const PLACEHOLDER: &str = "Go to a request, switch environment, run a command";
const LABEL: &str = "Command palette";
const NOTHING: &str = "Nothing matches.";

fn kind_icon(kind: PaletteKind) -> &'static str {
    match kind {
        PaletteKind::Request => icons::REQUEST,
        PaletteKind::Environment => icons::ENVIRONMENT,
        PaletteKind::Command => icons::PALETTE,
        PaletteKind::Method => icons::COLLECTION,
        PaletteKind::Proto => icons::WARNING,
        PaletteKind::Action => icons::REFRESH,
    }
}

/// An action row's glyph: what it does, since the kind alone says only that it acts.
fn row_icon(item: &PaletteItem) -> &'static str {
    match (item.kind, item.id.as_str()) {
        (PaletteKind::Action, CHOOSE_PROTO_ID) => icons::PROTOS,
        (kind, _) => kind_icon(kind),
    }
}

#[component]
pub fn CommandPalette(sidebar_open: Signal<bool>) -> Element {
    let session = use_context::<SessionStore>();
    if !(session.palette)() {
        return rsx! {};
    }
    // Mounted only while open, so the query and the highlight start fresh every time.
    rsx! {
        PaletteBody { sidebar_open }
    }
}

#[component]
fn PaletteBody(sidebar_open: Signal<bool>) -> Element {
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let search = use_context::<SearchStore>();
    let mut palette = session.palette;
    let items = use_memo(move || {
        let environments = workspace.environments.read();
        palette_items(
            commands(),
            environments.iter().map(|environment| environment.name.as_str()),
            &workspace.tree.read().nodes,
        )
    });
    rsx! {
        PaletteDialog {
            ids: COMMAND_PALETTE,
            label: LABEL,
            placeholder: PLACEHOLDER,
            items,
            on_dismiss: move |()| palette.set(false),
            on_choose: move |item| choose_item(workspace, session, search, sidebar_open, item),
        }
    }
}

/// Where a palette's three parts are found: the e2e suite and the scroll effect both look for them.
#[derive(Clone, Copy, PartialEq)]
pub struct PaletteIds {
    pub dialog: &'static str,
    pub input: &'static str,
    pub rows: &'static str,
}

const COMMAND_PALETTE: PaletteIds = PaletteIds {
    dialog: "command-palette",
    input: "palette-input",
    rows: "palette-rows",
};

/// `CommandPalette` itself, for whichever items it is handed: the Cmd+K box and the request
/// editor's method picker are the same dialog, as they are in Electron. Mount it only while open,
/// so the query and the highlight start fresh every time.
///
/// `notice` sits between the box and the rows: why the list is short, with what to do about it.
/// With one, an empty unfiltered list says nothing more.
///
/// `footer` sits under the rows and says more about the active one, when it has more to say.
/// `on_action` takes Enter with a modifier on a row that has actions (`row_action`), which then
/// stays open: the footer's buttons are its keys.
#[component]
pub fn PaletteDialog(
    ids: PaletteIds,
    label: &'static str,
    placeholder: &'static str,
    items: ReadSignal<Vec<PaletteItem>>,
    on_dismiss: EventHandler<()>,
    on_choose: EventHandler<PaletteItem>,
    #[props(default)] notice: Option<Element>,
    #[props(default)] footer: Option<Callback<PaletteItem, Option<Element>>>,
    #[props(default)] on_action: Option<EventHandler<(PaletteItem, RowAction)>>,
) -> Element {
    let appearance = use_context::<crate::shell::AppearanceStore>();
    let mut query = use_signal(String::new);
    let mut active = use_signal(|| 0_usize);

    let rows = use_memo(move || rank_palette(&items.read(), &query.read(), PALETTE_LIMIT));
    let row_height = appearance::density::palette_row_height(&appearance.preferences.read().density.tokens());

    // The highlight stays inside the viewport, so the arrows are navigation and not a guess.
    use_effect(move || {
        let index = active();
        if let Some(row) = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| {
                document
                    .query_selector(&format!("#{} [data-index=\"{index}\"]", ids.rows))
                    .ok()
                    .flatten()
            })
            .and_then(|row| row.dyn_into::<web_sys::Element>().ok())
        {
            let options = web_sys::ScrollIntoViewOptions::new();
            options.set_block(web_sys::ScrollLogicalPosition::Nearest);
            row.scroll_into_view_with_scroll_into_view_options(&options);
        }
    });

    // Dismissed first, then chosen, as Electron's `choose`.
    let choose = move |index: usize| {
        let Some(row) = rows.peek().get(index).cloned() else {
            return;
        };
        on_dismiss.call(());
        on_choose.call(row.item);
    };

    let current = rows();
    let count = current.len();
    // Headings only while unfiltered: a ranked list interleaves the groups, and each row's detail
    // then names its own.
    let grouped = query.read().trim().is_empty();
    let headings = if grouped { group_starts(&current) } else { Vec::new() };
    let lines = count + headings.iter().filter(|start| start.is_some()).count();
    let divided = action_starts(&current);
    let quiet = count == 0 && grouped && notice.is_some();
    let active_footer = footer
        .zip(current.get(active()).map(|row| row.item.clone()))
        .and_then(|(footer, item)| footer.call(item));
    rsx! {
        div { class: OVERLAY_CLASS, onclick: move |_| on_dismiss.call(()) }
        div {
            id: ids.dialog,
            role: "dialog",
            "aria-modal": "true",
            "aria-label": label,
            class: CONTENT_CLASS,
            input {
                id: ids.input,
                autofocus: true,
                spellcheck: "false",
                autocomplete: "off",
                value: "{query}",
                placeholder,
                aria_label: placeholder,
                class: INPUT_CLASS,
                onmounted: move |event| {
                    if let Some(field) = dom::element_of(&event.data()).and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok()) {
                        let _ = field.focus();
                    }
                },
                oninput: move |event| {
                    query.set(event.value());
                    active.set(0);
                },
                onkeydown: move |event: KeyboardEvent| match event.key() {
                    Key::ArrowDown => {
                        event.prevent_default();
                        let last = rows.peek().len().saturating_sub(1);
                        let next = (*active.peek() + 1).min(last);
                        active.set(next);
                    }
                    Key::ArrowUp => {
                        event.prevent_default();
                        let next = active.peek().saturating_sub(1);
                        active.set(next);
                    }
                    Key::Enter => {
                        event.prevent_default();
                        let modifiers = event.modifiers();
                        let held = Held {
                            command: modifiers.meta() || modifiers.ctrl(),
                            alt: modifiers.alt(),
                            shift: modifiers.shift(),
                        };
                        let item = rows.peek().get(*active.peek()).map(|row| row.item.clone());
                        let action = item.as_ref().and_then(|item| row_action(item.kind, held));
                        match (on_action, item, action) {
                            (Some(on_action), Some(item), Some(action)) => on_action.call((item, action)),
                            _ => choose(*active.peek()),
                        }
                    }
                    Key::Escape => {
                        event.prevent_default();
                        event.stop_propagation();
                        on_dismiss.call(());
                    }
                    _ => {}
                },
            }
            if let Some(notice) = notice {
                div { class: NOTICE_CLASS, {notice} }
            }
            if count == 0 {
                if !quiet {
                    p { class: "px-3 py-6 text-center text-xs text-ink-faint", {NOTHING} }
                }
            } else {
                div {
                    id: ids.rows,
                    role: "listbox",
                    class: "overflow-y-auto overscroll-contain",
                    style: "height: {lines.min(VISIBLE_ROWS) as f64 * row_height}px",
                    for (index, row) in current.into_iter().enumerate() {
                        RowView {
                            divided: divided.get(index).copied().unwrap_or(false),
                            key: "{row.item.kind.name()}:{row.item.id}",
                            index,
                            heading: headings.get(index).cloned().flatten(),
                            grouped: grouped && row.item.group.is_some(),
                            row,
                            height: row_height,
                            active: index == active(),
                            on_choose: choose,
                        }
                    }
                }
            }
            if let Some(more) = active_footer {
                // A button there that took the focus on its click would take the keys with it.
                div { class: FOOTER_CLASS, onclick: move |_| dom::focus(&format!("#{}", ids.input)), {more} }
            }
        }
    }
}

/// For each row, the heading to draw above it: its group, where the row before had another.
fn group_starts(rows: &[PaletteRow]) -> Vec<Option<String>> {
    let mut previous: Option<&str> = None;
    rows.iter()
        .map(|row| {
            let group = row.item.group.as_deref();
            let starts = group.is_some() && group != previous;
            previous = group;
            starts.then(|| group.unwrap_or_default().to_owned())
        })
        .collect()
}

/// For each row, whether it is the first action after rows that are not: a line sets the ways on
/// apart from what they act on.
fn action_starts(rows: &[PaletteRow]) -> Vec<bool> {
    let mut previous: Option<PaletteKind> = None;
    rows.iter()
        .map(|row| {
            let starts =
                row.item.kind == PaletteKind::Action && previous.is_some_and(|kind| kind != PaletteKind::Action);
            previous = Some(row.item.kind);
            starts
        })
        .collect()
}

#[component]
fn RowView(
    index: usize,
    divided: bool,
    heading: Option<String>,
    row: PaletteRow,
    grouped: bool,
    height: f64,
    active: bool,
    on_choose: EventHandler<usize>,
) -> Element {
    let state = if active { "bg-selected" } else { "hover:bg-hover" };
    let divider = if divided { "border-t border-line" } else { "" };
    // Under a heading the detail would repeat it; the note is what is left to say.
    let detail = if grouped {
        row.item.note.clone()
    } else {
        row.item.detail.clone()
    };
    let glyph_tone = if row.item.kind == PaletteKind::Proto {
        "shrink-0 text-danger"
    } else {
        "shrink-0 text-ink-faint"
    };
    rsx! {
        if let Some(heading) = heading {
            div {
                role: "presentation",
                "data-group": "{heading}",
                class: HEADING_CLASS,
                style: "height: {height}px",
                "{heading}"
            }
        }
        button {
            r#type: "button",
            role: "option",
            "aria-selected": "{active}",
            "data-index": "{index}",
            "data-kind": row.item.kind.name(),
            "data-id": "{row.item.id}",
            class: "{ROW_CLASS} {state} {divider}",
            style: "height: {height}px",
            // The input holds focus; a click would blur it before the choice lands.
            onmousedown: move |event| {
                event.prevent_default();
                on_choose.call(index);
            },
            // A press the mouse-down already chose unmounts the row first; a click that arrives
            // without one (the keyboard, assistive tech, WebDriver) still chooses.
            onclick: move |_| on_choose.call(index),
            {glyph(row_icon(&row.item), ICON_SIZE, glyph_tone)}
            span { class: "min-w-0 flex-1 truncate text-xs text-ink",
                Highlighted { label: row.item.label.clone(), hits: row.hits.clone() }
            }
            if let Some(detail) = detail {
                span { class: "max-w-56 shrink-0 truncate font-mono text-2xs text-ink-faint",
                    Highlighted { label: detail, hits: row.detail_hits.clone() }
                }
            }
        }
    }
}

/// The matched characters, emphasised: a subsequence match is often not obvious from the result.
#[component]
fn Highlighted(label: String, hits: Vec<usize>) -> Element {
    if hits.is_empty() {
        return rsx! { "{label}" };
    }
    rsx! {
        for (index, character) in label.chars().enumerate() {
            if hits.contains(&index) {
                span { key: "{index}", class: "font-medium text-accent", "{character}" }
            } else {
                span { key: "{index}", "{character}" }
            }
        }
    }
}

fn choose_item(
    workspace: WorkspaceStore,
    session: SessionStore,
    search: SearchStore,
    sidebar_open: Signal<bool>,
    item: PaletteItem,
) {
    match item.kind {
        PaletteKind::Command => run_command(workspace, session, search, sidebar_open, &item.id),
        PaletteKind::Environment => session.choose_environment(Some(item.id)),
        PaletteKind::Request => open_node(workspace, &item.id),
        // The method picker chooses its own items; none reach the Cmd+K palette.
        PaletteKind::Method | PaletteKind::Proto | PaletteKind::Action => {}
    }
}

/// `runCommand` in `App.tsx`.
fn run_command(
    workspace: WorkspaceStore,
    session: SessionStore,
    search: SearchStore,
    mut sidebar_open: Signal<bool>,
    id: &str,
) {
    let mut overlay = session.overlay;
    match id {
        "search" => {
            sidebar_open.set(true);
            search.go_to();
        }
        "variables" => overlay.set(Some(Overlay::Variables { environment: None })),
        "protos" => overlay.set(Some(Overlay::Protos {
            declare: Vec::new(),
            focus: None,
        })),
        "sidebar" => sidebar_open.toggle(),
        "console" => {
            let mut console = session.console_open;
            console.toggle();
        }
        "save" => save_active(workspace, session),
        "send" => send_active(workspace, session),
        "open-workspace" => {
            spawn(async move {
                match bridge::pick_workspace().await {
                    Ok(Some(root)) => {
                        if let Err(error) = bridge::open_workspace(&root).await {
                            session.fail(error);
                        }
                    }
                    Ok(None) => {}
                    Err(error) => session.fail(error),
                }
            });
        }
        "create-workspace" => ask_create_workspace(session),
        "migrate" => {
            let mut migrate = session.migrate;
            migrate.set(true);
        }
        "import" => {
            if workspace.root.peek().is_some() {
                let mut import = session.import;
                import.set(Some(ImportAsk { parent_id: None }));
            }
        }
        "copy-command" => {
            let mut command = session.command_open;
            command.toggle();
        }
        "create-environment" => ask_create_environment(workspace, session, false),
        "create-personal-environment" => ask_create_environment(workspace, session, true),
        "settings" => overlay.set(Some(Overlay::Settings)),
        "history" => overlay.set(Some(Overlay::History { focus: None })),
        "mock" => overlay.set(Some(Overlay::Mock { focus: None })),
        "mock-start" if workspace.root.peek().is_some() => {
            start_mock(session);
            overlay.set(Some(Overlay::Mock { focus: None }));
        }
        _ => {}
    }
}

/// Starts the mock server as it ran last: the stored port and address, the window's environment.
fn start_mock(session: SessionStore) {
    let mock = consume_context::<crate::mock_pane::MockStore>();
    if matches!(*mock.state.peek(), protocol::mock::MockState::Listening { .. }) {
        return;
    }
    let settings = protocol::mock::MockSettings {
        environment: session.environment.peek().clone().flatten(),
        ..mock.settings.peek().clone()
    };
    let remembered = *mock.remembered.peek();
    mock.start(settings, remembered);
}
