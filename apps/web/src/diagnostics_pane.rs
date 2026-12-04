//! The Diagnostics and Resources tabs of `panes/SettingsPane.tsx`: what a bug report needs, the
//! log as it is written (ADR 056) and what the app costs while somebody looks (ADR 040).

use std::collections::HashMap;

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use futures_util::FutureExt;
use protocol::session::{DiagnosticsInfo, LogBatch, LogLine, ResourceSample};

use crate::bridge;
use crate::controls::{Button, CopyButton, CopyRead, IconButton, Tier, Variant, button_class};
use crate::dom;
use crate::icons::{self, ICON_SIZE, glyph};
use crate::model::log::{
    LOG_HEIGHT_DEFAULT, LOG_HEIGHT_MIN, LogSegment, format_clock, level_class, level_name, matching_lines, remember,
    resize_log, split_matches, step_match,
};
use crate::model::resources::{
    SPARKLINE_VIEW_HEIGHT, SPARKLINE_VIEW_WIDTH, format_cpu, format_memory, load_class, sparkline_area,
    sparkline_points, total_of,
};
use crate::session::SessionStore;
use crate::settings::{PANEL, SettingRow, ViewFailure};
use crate::workspace::WorkspaceStore;

const LOG_BOX: &str = "overflow-y-auto overscroll-contain rounded-sm border border-line bg-canvas p-1.5 font-mono text-2xs select-text focus-visible:outline-1 focus-visible:outline-accent";
const LOG_SELECTOR: &str = "#diagnostics-log";
const PIN_SLACK_PX: f64 = 4.0;
const RESIZE_STEP_PX: f64 = 24.0;
/// The log may grow until this much of the window is left for everything else.
const RESIZE_CEILING_MARGIN_PX: f64 = 80.0;
/// `Field mono` with a `lead`, as Electron draws the log's search; controlled here, since the
/// matches follow every keystroke and `controls::Field` reports only on blur.
const SEARCH_BOX: &str = "relative block w-full min-w-0 rounded-sm bg-control";
const SEARCH_FIELD: &str = "h-control-lg w-full min-w-0 border pl-8 pr-2 font-mono text-xs rounded-sm border-line-strong transition-[color,background-color,border-color] duration-(--duration-press) ease-out placeholder:text-ink-faint text-ink bg-transparent";
const SEARCH_LEAD: &str = "absolute inset-y-0 left-0 flex items-center pl-0.5";
const NO_WORKSPACE: &str = "No workspace open";
/// A row's single value, unboxed, at the height of a content control so it sits as a panel's
/// first line would.
const BARE: &str = "flex min-h-control-lg min-w-0 items-center gap-2";
/// What a value not read yet shows, as Electron's `UNKNOWN_VALUE`.
pub const UNKNOWN_VALUE: &str = "…";
const TOOLBAR: &str =
    "absolute top-1 right-2.5 z-chrome flex items-center gap-0.5 rounded-sm border border-line bg-panel p-0.5";
const STOPPED_CAPTION: &str = "Stopped. These are the lines that were collected while it was on.";
const EMPTY_CAPTION: &str = "Streaming. Nothing written yet.";
const STREAMING_CAPTION: &str = "Streaming. Newest at the bottom.";

const FIRST_READING: &str = "Taking the first reading…";
const RESOURCES_HINT: &str = "Each process the app runs, the window's included.";
const MEMORY_CAVEAT: &str = "Memory is resident memory per process. Shared memory counts in every process that maps it, so the total runs high, as in Activity Monitor. CPU is a percentage of one core: two busy cores read 200%.";
/// What a WebKit process is matched by on macOS, where the system and not the shell starts it.
const WEBKIT_CAVEAT: &str = "On macOS the system starts the window's WebKit processes. Any that started after the app are counted, so a WebKit app opened later is counted too.";
const LOAD_LEGEND: &str = "Colour shows size, not health. Amber is a quarter of a core, red most of one.";
const NUMBER_CELL: &str = "text-right font-mono text-2xs tabular-nums";
const HEAD_CELL: &str = "text-2xs font-normal text-ink-faint";
const QUIET_CELL: &str = "text-ink-faint";
const NO_TOTAL: &str = "—";

/// `stores/log.ts`. The switch is the reader's and outlives the pane: a stream turned on keeps
/// collecting while Settings is shut, so the lines that explain a bug are there when it reopens.
#[derive(Clone, Copy)]
pub struct LogStore {
    pub lines: Signal<Vec<LogLine>>,
    pub watching: Signal<bool>,
    pub height: Signal<f64>,
}

impl LogStore {
    pub fn new() -> Self {
        Self {
            lines: Signal::new(Vec::new()),
            watching: Signal::new(false),
            height: Signal::new(LOG_HEIGHT_DEFAULT),
        }
    }

    fn set_watching(mut self, watching: bool) {
        if *self.watching.peek() == watching {
            return;
        }
        self.watching.set(watching);
        spawn_forever(async move {
            if let Err(error) = bridge::watch_log(watching).await {
                web_sys::console::info_1(&format!("watch_log: {}", error.message).into());
            }
        });
    }
}

/// `stores/resources.ts`: the last sample and each process's minute, held only while watched.
#[derive(Clone, Copy)]
pub struct ResourcesStore {
    watching: Signal<bool>,
    sample: Signal<Option<ResourceSample>>,
    history: Signal<HashMap<u32, Vec<f64>>>,
}

impl ResourcesStore {
    pub fn new() -> Self {
        Self {
            watching: Signal::new(false),
            sample: Signal::new(None),
            history: Signal::new(HashMap::new()),
        }
    }

    fn apply(mut self, sample: ResourceSample) {
        // A sample already on its way when the tab closed is not drawn into the next opening.
        if !*self.watching.peek() {
            return;
        }
        let next = crate::model::resources::remember(&self.history.peek(), &sample);
        self.history.set(next);
        self.sample.set(Some(sample));
    }

    fn watch(mut self, watching: bool) {
        self.watching.set(watching);
        if !watching {
            // Forgotten rather than kept: a minute-old line drawn as though current is worse
            // than an empty one.
            self.sample.set(None);
            self.history.set(HashMap::new());
        }
        spawn_forever(async move {
            if let Err(error) = bridge::watch_resources(watching).await {
                web_sys::console::info_1(&format!("watch_resources: {}", error.message).into());
            }
        });
    }
}

/// The two listeners, registered once for the life of the page: `listen` never lets go.
pub fn use_diagnostics_listeners(log: LogStore, resources: ResourcesStore) {
    use_future(move || async move {
        let mut lines = log.lines;
        if let Err(error) = bridge::listen(bridge::LOG_LINES_EVENT, move |batch: LogBatch| {
            remember(&mut lines.write(), batch);
        })
        .await
        {
            web_sys::console::info_1(&format!("no log stream: {error}").into());
        }
        if let Err(error) = bridge::listen(bridge::RESOURCE_SAMPLE_EVENT, move |sample: ResourceSample| {
            resources.apply(sample)
        })
        .await
        {
            web_sys::console::info_1(&format!("no resource samples: {error}").into());
        }
    });
}

fn clock(at: f64) -> String {
    let when = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(at));
    format_clock(when.get_hours(), when.get_minutes(), when.get_seconds())
}

fn versions(info: Option<&DiagnosticsInfo>) -> String {
    let known = |value: Option<&str>| value.filter(|value| !value.is_empty()).unwrap_or("…").to_owned();
    format!(
        "preman {} · Tauri {} · WebView {}",
        known(info.map(|info| info.app_version.as_str())),
        known(info.map(|info| info.tauri_version.as_str())),
        known(info.map(|info| info.webview_version.as_str())),
    )
}

#[component]
pub fn DiagnosticsSection() -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let log = use_context::<LogStore>();
    let view_failure = use_context::<ViewFailure>();
    let info = use_resource(|| async { bridge::diagnostics().await.ok() });
    let info = info.read().clone().flatten();
    let root = (workspace.root)();
    let failed = (session.host_failure)().is_some();
    let watching = (log.watching)();
    let directory = info.as_ref().map(|info| info.directory.clone()).unwrap_or_default();
    let versions_line = versions(info.as_ref());
    let copy_versions: CopyRead = {
        let line = versions_line.clone();
        Callback::new(move |()| {
            let line = line.clone();
            async move { Some(line) }.boxed_local()
        })
    };
    rsx! {
        // One value is not boxed: a panel groups controls, and these rows hold a line each.
        SettingRow { id: "diagnostics", title: "Versions", hint: "The first thing a bug report needs.",
            div { class: BARE,
                span { id: "diagnostics-versions", class: "min-w-0 text-xs text-ink", "{versions_line}" }
                CopyButton { label: "Copy versions", read: copy_versions }
            }
        }
        SettingRow { title: "Engine", hint: "The workspace this window's engine process serves.",
            div { class: BARE,
                div { class: "flex min-w-0 items-center gap-2",
                    span {
                        id: "diagnostics-engine-root",
                        class: "min-w-0 truncate font-mono text-2xs text-ink-dim",
                        title: root.clone().unwrap_or_default(),
                        {root.clone().unwrap_or_else(|| NO_WORKSPACE.to_owned())}
                    }
                    span {
                        id: "diagnostics-engine-state",
                        class: "flex shrink-0 items-center gap-1.5 text-2xs text-ink-dim",
                        span { aria_hidden: "true", class: if failed { "size-1.5 rounded-full bg-danger" } else { "size-1.5 rounded-full bg-ok" } }
                        span { class: if failed { "text-danger" } else { "" }, if failed { "Stopped" } else { "Running" } }
                    }
                }
            }
        }
        SettingRow { title: "Log", hint: "Where the app writes its log.",
            div { class: PANEL,
                div { class: "flex min-w-0 items-center gap-2",
                    span { id: "diagnostics-log-file", class: "min-w-0 flex-1 truncate font-mono text-2xs text-ink-dim",
                        {info.as_ref().map_or_else(|| UNKNOWN_VALUE.to_owned(), |info| info.log_file.clone())}
                    }
                    // Words, not glyphs: neither action has an icon a reader would know.
                    button {
                        r#type: "button",
                        id: "diagnostics-stream",
                        class: button_class(Variant::Neutral, Some(Tier::Chrome)),
                        aria_pressed: "{watching}",
                        onclick: move |_| log.set_watching(!watching),
                        if watching { "Stop" } else { "Stream" }
                    }
                    Button {
                        id: "diagnostics-reveal",
                        variant: Variant::Neutral,
                        tier: Some(Tier::Chrome),
                        disabled: directory.is_empty(),
                        onclick: move |_| {
                            let directory = directory.clone();
                            spawn(async move {
                                if let Err(error) = bridge::reveal_in_file_manager(&directory).await {
                                    view_failure.fail(error);
                                }
                            });
                        },
                        "Show folder"
                    }
                }
                LogStream {}
            }
        }
    }
}

#[component]
fn LogStream() -> Element {
    let mut log = use_context::<LogStore>();
    let lines = log.lines.read();
    let watching = (log.watching)();
    let mut searching = use_signal(|| false);
    let mut query = use_signal(String::new);
    let mut active = use_signal(|| None::<usize>);
    let mut pinned = use_signal(|| true);

    let matches = matching_lines(&lines, &query(), clock);
    let count = matches.len();
    // What the reader stepped to, clamped to what is still there; before any step, the first
    // match, so that Next means "second" the first time it is pressed.
    let current = count.checked_sub(1).map(|last| active().unwrap_or(0).min(last));
    let highlighted = current.and_then(|index| matches.get(index).copied());

    // Newest at the bottom, and kept there unless the reader scrolled up to read.
    let line_count = lines.len();
    let last_seq = lines.last().map(|line| line.seq);
    use_effect(use_reactive!(|(line_count, last_seq)| {
        let _ = (line_count, last_seq);
        if *pinned.peek() {
            spawn(async move {
                dom::next_frame_within().await;
                dom::scroll_to_bottom(LOG_SELECTOR);
            });
        }
    }));
    use_effect(use_reactive!(|highlighted| {
        if let Some(index) = highlighted {
            spawn(async move {
                dom::next_frame_within().await;
                reveal_line(index);
            });
        }
    }));

    if !watching && lines.is_empty() {
        return rsx! {};
    }
    let caption = match (watching, lines.is_empty()) {
        (false, _) => STOPPED_CAPTION,
        (true, true) => EMPTY_CAPTION,
        (true, false) => STREAMING_CAPTION,
    };
    let height = (log.height)();
    let mut step = move |delta: i64| active.set(step_match(count, current, delta));
    let mut close_search = move || {
        searching.set(false);
        query.set(String::new());
        active.set(None);
    };
    let needle = query();
    rsx! {
        div { class: "flex flex-col gap-1.5",
        p { id: "log-caption", class: "min-w-0 text-2xs text-ink-faint", {caption} }
        div { class: "relative",
            div {
                id: "diagnostics-log",
                role: "log",
                aria_label: "Application log",
                tabindex: "0",
                class: LOG_BOX,
                style: "height: {height}px",
                "data-lines": "{line_count}",
                onscroll: move |_| {
                    let distance = dom::distance_from_bottom(LOG_SELECTOR).unwrap_or(0.0);
                    pinned.set(distance <= PIN_SLACK_PX);
                },
                for (index , line) in lines.iter().enumerate() {
                    div {
                        key: "{line.seq}",
                        class: if highlighted == Some(index) { "flex gap-2 bg-hover" } else { "flex gap-2" },
                        "data-log-index": "{index}",
                        span { class: "shrink-0 text-ink-faint tabular-nums", {marked(&clock(line.at), &needle, highlighted == Some(index))} }
                        span { class: "w-10 shrink-0 {level_class(line.level)}", {marked(level_name(line.level), &needle, highlighted == Some(index))} }
                        span { class: "min-w-0 break-all whitespace-pre-wrap text-ink-dim", {marked(&line.text, &needle, highlighted == Some(index))} }
                    }
                }
            }
            LogResize { height: log.height }
            div { class: TOOLBAR,
                if searching() {
                    div { class: "w-48",
                    span { class: SEARCH_BOX,
                    input {
                        id: "log-search",
                        class: SEARCH_FIELD,
                        placeholder: "Find",
                        aria_label: "Find in the log",
                        spellcheck: "false",
                        autocomplete: "off",
                        value: "{needle}",
                        onmounted: move |event| async move {
                            let _ = event.set_focus(true).await;
                        },
                        oninput: move |event| {
                            query.set(event.value());
                            active.set(None);
                        },
                        onkeydown: move |event: KeyboardEvent| match event.key() {
                            Key::Escape => {
                                // Claimed, so the pane under the search does not close as well.
                                event.prevent_default();
                                event.stop_propagation();
                                close_search();
                            }
                            Key::Enter => {
                                event.prevent_default();
                                step(if event.modifiers().shift() { -1 } else { 1 });
                            }
                            _ => {}
                        },
                    }
                    span { class: SEARCH_LEAD, {glyph(icons::SEARCH, ICON_SIZE, "text-glyph")} }
                    }
                    }
                    span { id: "log-search-count", class: "px-1 text-2xs text-ink-faint tabular-nums",
                        "{current.map_or(0, |index| index + 1)}/{count}"
                    }
                    IconButton { label: "Previous match", disabled: count == 0, onclick: move |_| step(-1),
                        {glyph(icons::PREVIOUS_MATCH, ICON_SIZE, "")}
                    }
                    IconButton { label: "Next match", disabled: count == 0, onclick: move |_| step(1),
                        {glyph(icons::NEXT_MATCH, ICON_SIZE, "")}
                    }
                    IconButton { label: "Close the search", onclick: move |_| close_search(),
                        {glyph(icons::CLOSE, ICON_SIZE, "")}
                    }
                } else {
                    IconButton { id: "log-find", label: "Find in the log", onclick: move |_| searching.set(true),
                        {glyph(icons::SEARCH, ICON_SIZE, "")}
                    }
                    IconButton { id: "log-clear", label: "Clear what is on screen", disabled: line_count == 0,
                        onclick: move |_| log.lines.set(Vec::new()),
                        {glyph(icons::CLEAR, ICON_SIZE, "")}
                    }
                }
            }
        }
        }
    }
}

fn marked(text: &str, query: &str, active: bool) -> Element {
    let segments = split_matches(text, query);
    let hit = if active {
        "rounded-xs bg-match-active"
    } else {
        "rounded-xs bg-match"
    };
    rsx! {
        for LogSegment { text , hit: is_hit } in segments {
            if is_hit {
                // A span, as Electron's `Marked`: the user agent styles `mark` with its own colour.
                span { class: hit, "{text}" }
            } else {
                "{text}"
            }
        }
    }
}

fn reveal_line(index: usize) {
    let selector = format!("{LOG_SELECTOR} [data-log-index=\"{index}\"]");
    if let Some(element) = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.query_selector(&selector).ok().flatten())
    {
        let options = web_sys::ScrollIntoViewOptions::new();
        options.set_block(web_sys::ScrollLogicalPosition::Nearest);
        element.scroll_into_view_with_scroll_into_view_options(&options);
    }
}

fn ceiling() -> f64 {
    web_sys::window()
        .and_then(|window| window.inner_height().ok())
        .and_then(|height| height.as_f64())
        .map_or(f64::MAX, |height| height - RESIZE_CEILING_MARGIN_PX)
}

#[component]
fn LogResize(height: Signal<f64>) -> Element {
    let mut height = height;
    // The box's top and the ceiling, read when the drag starts. The height is measured from that
    // top to the pointer rather than summed from deltas, so the edge never drifts off the cursor
    // and a drag back from the floor grows on its first pixel.
    let mut drag = use_signal(|| None::<(f64, f64)>);
    rsx! {
        div {
            role: "separator",
            aria_orientation: "horizontal",
            aria_label: "Resize the log",
            aria_valuenow: "{height}",
            aria_valuemin: "{LOG_HEIGHT_MIN}",
            tabindex: "0",
            class: "group -mb-1 flex h-2 cursor-row-resize touch-none items-center justify-center focus-visible:outline-1 focus-visible:outline-accent",
            onpointerdown: move |event| {
                let Some(top) = dom::top_of(LOG_SELECTOR) else {
                    return;
                };
                event.prevent_default();
                dom::capture_pointer(&event);
                drag.set(Some((top, ceiling())));
            },
            onpointermove: move |event| {
                let Some((top, limit)) = *drag.peek() else {
                    return;
                };
                height.set(resize_log(event.client_coordinates().y - top, limit));
            },
            onpointerup: move |_| drag.set(None),
            onpointercancel: move |_| drag.set(None),
            onkeydown: move |event: KeyboardEvent| {
                let delta = match event.key() {
                    Key::ArrowDown => RESIZE_STEP_PX,
                    Key::ArrowUp => -RESIZE_STEP_PX,
                    _ => return,
                };
                event.prevent_default();
                let next = resize_log(*height.peek() + delta, ceiling());
                height.set(next);
            },
            div { class: "h-px w-10 rounded-full bg-line transition-colors duration-(--duration-glyph) ease-out group-hover:bg-glyph group-active:bg-accent" }
        }
    }
}

/// What the app costs. Mounted only while the tab shows: mounting turns the shell's sampler on,
/// and unmounting (leaving the tab or closing Settings) turns it off.
#[component]
pub fn ResourcesSection() -> Element {
    let resources = use_context::<ResourcesStore>();
    use_hook(move || resources.watch(true));
    use_drop(move || resources.watch(false));

    let sample = (resources.sample)();
    let history = resources.history.read();
    let Some(sample) = sample else {
        return rsx! {
            SettingRow { title: "Processes", hint: RESOURCES_HINT,
                div { class: PANEL,
                    p { id: "resources-first", class: "text-xs text-ink-faint", {FIRST_READING} }
                }
            }
        };
    };
    let (cpu, memory) = total_of(&sample.processes);
    rsx! {
        SettingRow { title: "Processes", hint: RESOURCES_HINT,
            div { class: PANEL,
            table { id: "resources", class: "w-full table-fixed", "data-taken-at": "{sample.taken_at}",
                thead {
                    tr { class: "h-row border-b border-line",
                        th { class: "{HEAD_CELL} text-left", "Process" }
                        th { class: "{HEAD_CELL} w-24 text-left", "Last minute" }
                        th { class: "{HEAD_CELL} w-20 text-right", "CPU" }
                        th { class: "{HEAD_CELL} w-24 text-right", "Memory" }
                        th { class: "{HEAD_CELL} w-24 text-right", "Peak" }
                    }
                }
                tbody {
                    for process in sample.processes.iter() {
                        tr { key: "{process.pid}", class: "h-row", "data-pid": "{process.pid}",
                            th { scope: "row", class: "truncate text-left text-xs font-normal text-ink", "{process.label}" }
                            td {
                                div { class: "h-4 w-20",
                                    Sparkline {
                                        series: history.get(&process.pid).cloned().unwrap_or_default(),
                                        class: load_class(process.cpu_percent),
                                    }
                                }
                            }
                            td { class: "{NUMBER_CELL} {load_class(process.cpu_percent)}", "{format_cpu(process.cpu_percent)}" }
                            td { class: "{NUMBER_CELL} {QUIET_CELL}", "{format_memory(process.memory_kb)}" }
                            td { class: "{NUMBER_CELL} {QUIET_CELL}", "{format_memory(process.peak_memory_kb)}" }
                        }
                    }
                }
                tfoot {
                    tr { class: "h-row border-t border-line",
                        th { scope: "row", class: "text-left text-xs font-medium text-ink", "Total" }
                        td {}
                        td { class: "{NUMBER_CELL} text-ink", "{format_cpu(cpu)}" }
                        td { class: "{NUMBER_CELL} text-ink", "{format_memory(memory)}" }
                        td { class: "{NUMBER_CELL} {QUIET_CELL}", {NO_TOTAL} }
                    }
                }
            }
            // Under the table they explain, small: a row of their own read as a setting.
            div { id: "resources-notes", class: "flex max-w-prose flex-col gap-1 text-2xs text-ink-faint",
                p { {LOAD_LEGEND} }
                p { {MEMORY_CAVEAT} }
                if is_mac() {
                    p { {WEBKIT_CAVEAT} }
                }
            }
            }
        }
    }
}

fn is_mac() -> bool {
    web_sys::window()
        .and_then(|window| window.navigator().platform().ok())
        .is_some_and(|platform| platform.starts_with("Mac"))
}

/// `ui/Sparkline.tsx`: one `currentColor` stroke over its own wash, so one class colours both.
#[component]
fn Sparkline(series: Vec<f64>, class: &'static str) -> Element {
    let points = sparkline_points(&series);
    let view_box = format!("0 0 {SPARKLINE_VIEW_WIDTH} {SPARKLINE_VIEW_HEIGHT}");
    rsx! {
        svg {
            "aria-hidden": "true",
            view_box,
            preserve_aspect_ratio: "none",
            class: "h-full w-full {class}",
            if !points.is_empty() {
                polygon { points: sparkline_area(&series), fill: "currentColor", fill_opacity: "0.16", stroke: "none" }
                polyline {
                    points,
                    fill: "none",
                    stroke: "currentColor",
                    stroke_width: "1.5",
                    stroke_linejoin: "round",
                    vector_effect: "non-scaling-stroke",
                }
            }
        }
    }
}
