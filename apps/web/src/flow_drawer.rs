//! The flow tab's run drawer: which run is shown, why it stopped, and its events as a timeline of
//! lanes or as the log the CLI prints. Dragging along the timeline scrubs the canvas back to that
//! moment; a log row opens its firing beside the list.

use std::collections::HashSet;

use dioxus::prelude::*;
use futures_util::FutureExt;
use protocol::flow::log::Row;
use protocol::flow::{FlowEvent, StopReason, duration};
use protocol::history::FlowRunRow;

use crate::controls::{
    Button, Choice, CopyButton, CopyRead, IconButton, Segment, Segmented, Select, Tier, Variant, hint,
};
use crate::dom;
use crate::flow_editor::{FlowState, InspectorTab, Pick, Selection, shown_run};
use crate::flow_inspector::{firing_detail, log_tone_class, title_of};
use crate::icons::{self, ICON_SIZE, glyph};
use crate::menu::{ContextMenu, Entry};
use crate::model::flow::problem::plural;
use crate::model::flow::run::{LogLine, PassKey, Run, log_lines, log_text};
use crate::model::response::{Tone, tone_tag_class};
use crate::model::stream::row_window;
use crate::popover::{Align, Anchor};
use crate::session::SessionStore;
use crate::shell::AppearanceStore;

/// One node's lane: its id, title, bars as (left, width, class) and ticks.
type Lane = (String, String, Vec<(f64, f64, &'static str)>, Vec<f64>);

const LOG: &str = "#flow-log";
const OVERSCAN: usize = 8;
const FOLLOW_THRESHOLD_PX: f64 = 40.0;
const SESSION_PREFIX: &str = "s:";
const HISTORY_PREFIX: &str = "h:";
const LOG_ROW: &str = "absolute inset-x-0 flex h-row cursor-default items-center gap-3 px-2 text-left text-xs";
/// The least width a firing's bar takes on the timeline, however quick it was.
const BAR_LEAST: f64 = 3.0;
/// The timeline's scale is labelled at its start, its end and the quarters between.
const SCALE_STEPS: u32 = 4;
const LANE_LABEL: &str = "flex h-row w-40 shrink-0 items-center truncate px-2 text-xs text-ink";
/// Below this drawer width Follow and Copy log fold into "More", so the header's controls fit
/// beside a run picker and a line of the stop sentence.
const FOLD_BELOW: f64 = 720.0;
const EARLIER_VERSION: &str =
    "This run ran an earlier version of the flow. Nodes it ran that the file no longer has are drawn dashed.";
const NO_ENVIRONMENT: &str = "None";
/// The Earlier version tag, folded into the picker's label when the drawer is narrow.
const EARLIER_SHORT: &str = "earlier version";
/// The run picker gives way to the stop sentence, but never below "13:46:15 failed".
const PICKER: &str = "min-w-36 max-w-64 shrink";

/// A line of the log as the list draws it.
enum Shown {
    Row(Row),
    Pass {
        key: PassKey,
        pass: String,
        rows: usize,
        open: bool,
    },
}

/// What the header's "More" menu does.
#[derive(Clone, Copy, PartialEq)]
enum More {
    Follow,
    Copy,
}

/// A run as the picker names it. A narrow drawer keeps the time and the verdict and drops the rest,
/// so the picker never shrinks to "Run …".
fn picker_label(started: f64, verdict: &str, ms: Option<f64>, narrow: bool) -> String {
    let clock = dom::local_clock(started);
    match ms {
        _ if narrow => format!("{clock} {verdict}"),
        Some(ms) => format!("Run {clock} · {verdict} · {}", protocol::flow::duration(ms)),
        None => format!("Run {clock} · {verdict}"),
    }
}

fn history_verdict(row: &FlowRunRow) -> &'static str {
    match row.outcome.as_deref() {
        Some("completed") => "passed",
        Some("cancelled") => "cancelled",
        None => "running",
        Some(_) => "failed",
    }
}

/// The runs of this flow, this launch's first and then the recorded ones, newest first; and the
/// value of the one shown.
fn run_choices(state: FlowState, session: SessionStore, narrow: bool) -> (Vec<Choice>, String) {
    let runs = session.flow_runs.read();
    let replayed = state.replayed.read();
    let file = state.node_id.read().clone();
    let pick = state.pick.read().clone();
    let run = shown_run(&runs, &replayed, &pick, &file);
    let session_ids: Vec<String> = runs.of(&file).map(|run| run.id.clone()).collect();
    let mut choices: Vec<Choice> = runs
        .of(&file)
        .map(|run| {
            let ms = (!run.live).then(|| run.span_ms());
            Choice::new(
                format!("{SESSION_PREFIX}{}", run.id),
                picker_label(run.started, run.verdict(), ms, narrow),
            )
        })
        .collect();
    if let Some(rows) = state.history.read().as_ref() {
        for row in rows.iter().filter(|row| !session_ids.contains(&row.run_id)) {
            choices.push(Choice::new(
                format!("{HISTORY_PREFIX}{}", row.id),
                picker_label(row.started as f64, history_verdict(row), row.duration_ms, narrow),
            ));
        }
    }
    let value = match (&pick, run) {
        (Some(Pick::History(id)), _) => format!("{HISTORY_PREFIX}{id}"),
        (_, Some(run)) => format!("{SESSION_PREFIX}{}", run.id),
        _ => String::new(),
    };
    (choices, value)
}

/// Shows the run a choice of `run_choices` names.
fn pick_run(state: FlowState, session: SessionStore, value: &str) {
    if let Some(run_id) = value.strip_prefix(SESSION_PREFIX) {
        state.open_session_run(run_id);
    } else if let Some(id) = value.strip_prefix(HISTORY_PREFIX).and_then(|id| id.parse().ok()) {
        state.open_history(session, id);
    }
}

#[component]
pub fn RunDrawer() -> Element {
    let mut state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let mut view = use_signal(|| "log".to_owned());
    let mut width = use_signal(|| f64::INFINITY);
    let mut more = use_signal(|| None::<Anchor>);

    let folded = width() < FOLD_BELOW;
    let (mut choices, value) = run_choices(state, session, folded);
    let runs = session.flow_runs.read();
    let replayed = state.replayed.read();
    let file = state.node_id.read().clone();
    let pick = state.pick.read().clone();
    let run = shown_run(&runs, &replayed, &pick, &file);
    let scrubbed = state.scrub.read().is_some();
    let live = run.is_some_and(|run| run.live);
    let follow = (state.follow)();
    let sentence = run.map(Run::sentence).unwrap_or_default();
    let copy_text = run.map(
        |run| match state.draft.peek().as_ref().and_then(|draft| draft.view.clone()) {
            Some(view) => log_text(run, &view),
            None => log_text(run, &()),
        },
    );
    let copy: CopyRead = Callback::new(move |()| {
        let text = copy_text.clone();
        async move { text }.boxed_local()
    });
    let has_run = run.is_some();
    // A run of another version of the flow says so beside its name; its nodes the file no
    // longer has are the dashed ones on the canvas.
    let earlier = run.and_then(|run| run.graph_hash()).is_some_and(|hash| {
        state
            .draft
            .read()
            .as_ref()
            .and_then(|draft| draft.view.as_ref())
            .is_some_and(|view| view.graph_hash != hash)
    });
    drop(runs);
    drop(replayed);
    // A narrow drawer has no room for the tag beside the picker: the shown run's name says it.
    if folded
        && earlier
        && let Some(shown) = choices.iter_mut().find(|choice| choice.value == value)
    {
        shown.label = format!("{}, {EARLIER_SHORT}", shown.label);
    }
    // How the run ended is said once: in the aside while it shows the end, otherwise in the
    // header, beside the picker or on its own line when the drawer is narrow.
    let aside_says_end = has_run && !folded && state.row.read().is_none();
    let header_says_end = !folded && !aside_says_end;
    let toggle_follow = move || {
        let mut following = state.follow;
        let on = !*following.peek();
        following.set(on);
        if on {
            dom::scroll_to_bottom(LOG);
        }
    };
    let mut entries = Vec::new();
    if folded && live {
        let label = if follow { "Stop following" } else { "Follow" };
        entries.push(Entry::item(label, glyph(icons::INBOUND, ICON_SIZE, ""), More::Follow));
    }
    if folded && has_run {
        entries.push(Entry::item("Copy log", glyph(icons::COPY, ICON_SIZE, ""), More::Copy));
    }
    let more_copy = copy;

    rsx! {
        section {
            id: "flow-drawer",
            "aria-label": "Runs",
            class: "flex min-h-0 min-w-0 flex-1 flex-col bg-panel",
            onresize: move |event| {
                if let Ok(size) = event.data().get_content_box_size() {
                    width.set(size.width);
                }
            },
            // The run and why it stopped take the free width and give way; the controls at the
            // right never shrink, and fold into "More" when the drawer is narrow. The header is at
            // least a tab row high and grows with a two-line stop sentence: at a large text size
            // two lines are taller than the row, and a fixed height let them spill over the log.
            div { id: "flow-drawer-header", class: "flex min-h-tab shrink-0 items-center gap-2 border-b border-line px-gutter py-0.5",
                div { class: "flex min-w-0 flex-1 items-center gap-2",
                    if choices.is_empty() {
                        span { class: "shrink-0 text-xs text-ink-faint", "No runs yet" }
                    } else {
                        div { class: PICKER,
                            Select {
                                id: "flow-run-picker",
                                label: "Run",
                                tier: Tier::Chrome,
                                full: true,
                                value,
                                choices,
                                on_change: move |value: String| pick_run(state, session, &value),
                            }
                        }
                    }
                    if earlier && !folded {
                        span {
                            id: "flow-run-earlier",
                            class: "shrink-0 rounded-sm px-1.5 py-px text-2xs {tone_tag_class(Tone::Warn)}",
                            title: "{EARLIER_VERSION}",
                            "Earlier version"
                        }
                    }
                    if header_says_end {
                        span {
                            id: "flow-stop",
                            class: "line-clamp-2 min-w-0 flex-1 text-xs leading-tight break-words text-ink",
                            title: "{sentence}",
                            "{sentence}"
                        }
                    }
                }
                div { class: "flex shrink-0 items-center gap-1",
                    if scrubbed {
                        Button {
                            variant: Variant::Quiet,
                            tier: Tier::Chrome,
                            id: "flow-unscrub".to_owned(),
                            onclick: move |_| state.scrub.set(None),
                            "Show the end"
                        }
                    }
                    Segmented {
                        name: "flow-drawer-view",
                        label: "Run view",
                        tier: Tier::Chrome,
                        segments: vec![
                            Segment { id: "flow-view-timeline".to_owned(), value: "timeline".to_owned(), label: "Timeline".to_owned() },
                            Segment { id: "flow-view-log".to_owned(), value: "log".to_owned(), label: "Log".to_owned() },
                        ],
                        selected: view(),
                        on_pick: move |picked| view.set(picked),
                    }
                    if live && !folded {
                        Button {
                            variant: Variant::Quiet,
                            tier: Tier::Chrome,
                            id: "flow-follow".to_owned(),
                            class: if follow { "text-ink".to_owned() } else { "text-ink-faint".to_owned() },
                            onclick: move |_| toggle_follow(),
                            if follow { "Following" } else { "Follow" }
                        }
                    }
                    if has_run && !folded {
                        CopyButton { label: "Copy log".to_owned(), read: copy }
                    }
                    if !entries.is_empty() {
                        IconButton {
                            id: "flow-drawer-more".to_owned(),
                            label: "More".to_owned(),
                            active: Some(more.read().is_some()),
                            onclick: move |_| more.set(Anchor::below_element("#flow-drawer-more", Align::End)),
                            {glyph(icons::MORE, ICON_SIZE, "")}
                        }
                    }
                    IconButton {
                        id: "flow-drawer-close".to_owned(),
                        label: "Close the run drawer".to_owned(),
                        onclick: move |_| state.drawer.set(false),
                        {glyph(icons::CLOSE, ICON_SIZE, "")}
                    }
                }
            }
            // A narrow drawer has no width left beside the picker: why the run stopped gets a
            // line of its own under the header.
            if folded {
                p {
                    id: "flow-stop",
                    class: "line-clamp-2 shrink-0 border-b border-line px-gutter py-1 text-xs leading-tight break-words text-ink",
                    title: "{sentence}",
                    "{sentence}"
                }
            }
            if let Some(anchor) = more().filter(|_| !entries.is_empty()) {
                ContextMenu {
                    anchor,
                    entries,
                    on_pick: move |action| match action {
                        More::Follow => toggle_follow(),
                        More::Copy => {
                            let read = more_copy;
                            spawn(async move {
                                if let Some(text) = read.call(()).await {
                                    dom::copy_text(&text).await;
                                }
                            });
                        }
                    },
                    on_dismiss: move |()| more.set(None),
                }
            }
            div { class: "flex min-h-0 flex-1",
                if !has_run {
                    div { class: "flex min-h-0 flex-1 flex-col",
                        {hint("Run the flow with Run or Cmd+Enter; its events show here.")}
                    }
                } else if view() == "timeline" {
                    Timeline {}
                } else {
                    LogList {}
                }
                if has_run && !(folded && state.row.read().is_none()) {
                    Detail { narrow: folded }
                }
            }
        }
    }
}

#[component]
fn LogList() -> Element {
    let mut state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let row = use_context::<AppearanceStore>().preferences.read().density.tokens().row;
    let mut scroll_top = use_signal(|| 0.0);
    let mut viewport = use_signal(|| 0.0);
    let mut opened = use_signal(HashSet::<PassKey>::new);
    let runs = session.flow_runs.read();
    let replayed = state.replayed.read();
    let file = state.node_id.read().clone();
    let Some(run) = shown_run(&runs, &replayed, &state.pick.read(), &file) else {
        return rsx! {};
    };
    let scrub = *state.scrub.read();
    let count = scrub.map_or(run.rows.len(), |seq| run.rows.partition_point(|row| row.seq <= seq));
    let rows: &[Row] = &run.rows[..count];
    let picked = *state.row.read();
    let live = run.live;
    let lines = log_lines(rows, &run.fold, &opened.read(), picked);
    let window = row_window(&vec![row; lines.len()], scroll_top(), viewport(), OVERSCAN);
    let shown: Vec<(f64, Shown)> = (window.first..window.last)
        .filter_map(|index| {
            let line = match lines.get(index)? {
                LogLine::Row(at) => Shown::Row(rows.get(*at)?.clone()),
                LogLine::Pass { key, pass, rows, open } => Shown::Pass {
                    key: key.clone(),
                    pass: pass.clone(),
                    rows: *rows,
                    open: *open,
                },
            };
            Some((window.tops[index], line))
        })
        .collect();
    let total = window.total;

    // While the run streams and Follow is on, the newest row stays in view.
    use_effect(use_reactive!(|count| {
        if live && *state.follow.peek() && count > 0 {
            dom::scroll_to_bottom(LOG);
        }
    }));

    rsx! {
        div {
            id: "flow-log",
            role: "list",
            "aria-label": "Run log",
            class: "relative min-h-0 min-w-0 flex-1 overflow-y-auto",
            "data-rows": "{count}",
            onscroll: move |event| {
                scroll_top.set(event.data().scroll_top());
                let near = dom::distance_from_bottom(LOG).is_none_or(|distance| distance <= FOLLOW_THRESHOLD_PX);
                if *state.follow.peek() != near {
                    state.follow.set(near);
                }
            },
            onresize: move |event| {
                if let Ok(size) = event.data().get_content_box_size() {
                    viewport.set(size.height);
                }
            },
            div { class: "relative w-full", style: "height: {total}px",
                for (top, line) in shown {
                    match line {
                        Shown::Pass { key, pass, rows, open } => {
                            let title = title_of(state, &key.0);
                            let caret = if open { icons::CARET_DOWN } else { icons::CARET_RIGHT };
                            let id = format!("{}-{}-{}", key.0, key.1, key.2);
                            let what = plural(rows, "row");
                            rsx! {
                                button {
                                    key: "p{id}",
                                    class: "{LOG_ROW} hover:bg-hover",
                                    style: "top: {top}px",
                                    "aria-expanded": "{open}",
                                    "data-log-pass": "{id}",
                                    onclick: move |_| {
                                        let mut opened = opened.write();
                                        if !opened.remove(&key) {
                                            opened.insert(key.clone());
                                        }
                                    },
                                    span { class: "flex w-14 shrink-0 items-center text-ink-faint",
                                        {glyph(caret, icons::CARET_SIZE, "")}
                                    }
                                    span { class: "w-40 shrink-0 truncate text-ink", "{title}" }
                                    span { class: "min-w-0 flex-1 truncate font-mono text-2xs text-ink-dim tabular-nums",
                                        "pass {pass}"
                                    }
                                    span { class: "shrink-0 text-ink-faint", "{what}" }
                                }
                            }
                        }
                        Shown::Row(entry) => {
                            let seq = entry.seq;
                            let node = entry.node.clone();
                            let title = title_of(state, &entry.node);
                            let offset = protocol::flow::log::offset(entry.t_ms);
                            let selected = picked == Some(seq);
                            rsx! {
                                div {
                                    key: "{seq}",
                                    role: "listitem",
                                    class: if selected { "{LOG_ROW} bg-selected" } else { "{LOG_ROW} hover:bg-hover" },
                                    style: "top: {top}px",
                                    "data-seq": "{seq}",
                                    onclick: move |_| {
                                        state.row.set(Some(seq));
                                        state.selected.set(Selection::Nodes(vec![node.clone()]));
                                        state.tab.set(InspectorTab::LastRun);
                                    },
                                    span { class: "w-14 shrink-0 font-mono text-2xs text-ink-faint tabular-nums", "{offset}" }
                                    span { class: "w-40 shrink-0 truncate text-ink", "{title}" }
                                    span { class: "min-w-0 flex-1 truncate font-mono text-2xs text-ink-dim", "{entry.detail}" }
                                    if let Some(pass) = entry.pass {
                                        span { class: "shrink-0 font-mono text-2xs text-ink-faint tabular-nums", "{pass}" }
                                    }
                                    span { class: "shrink-0 {log_tone_class(entry.tone)}", "{entry.outcome}" }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// One lane per node, a bar per firing, a tick per item a source received; a press or a drag
/// along it scrubs the run to that moment.
#[component]
fn Timeline() -> Element {
    let state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let mut width = use_signal(|| 0.0);
    let mut lanes = use_signal(|| None::<web_sys::Element>);
    let mut pressed = use_signal(|| false);
    let runs = session.flow_runs.read();
    let replayed = state.replayed.read();
    let file = state.node_id.read().clone();
    let Some(run) = shown_run(&runs, &replayed, &state.pick.read(), &file) else {
        return rsx! {};
    };
    let draft = state.draft.read();
    let mut nodes: Vec<(String, String)> = draft
        .as_ref()
        .and_then(|draft| draft.view.as_ref())
        .map(|view| {
            view.nodes
                .iter()
                .map(|node| (node.id.clone(), node.title.clone()))
                .collect()
        })
        .unwrap_or_default();
    for known in run.fold.known() {
        if !nodes.iter().any(|(id, _)| id == known) {
            nodes.push((known.clone(), known.clone()));
        }
    }
    drop(draft);
    let span = run.span_ms().max(1.0);
    let w = width();
    let scale = |t: f64| (t / span * w).clamp(0.0, w);
    let end = if run.live { (state.clock)() - run.started } else { span }.max(run.fold.t_ms);
    let cursor = state.scrub.read().and_then(|seq| {
        let index = run
            .events
            .partition_point(|envelope| envelope.seq <= seq)
            .checked_sub(1)?;
        Some(scale(run.events[index].t_ms))
    });
    let lanes_data: Vec<Lane> = nodes
        .iter()
        .map(|(id, title)| {
            // A node's firings inside a loop draw as one bar, a tick for each pass, so a
            // thousand passes stay one readable lane.
            let (looped, single): (Vec<_>, Vec<_>) =
                run.fold.firings_of(id).partition(|firing| !firing.frame.is_empty());
            let class_of = |firing: &protocol::flow::log::Firing| match firing.status {
                None => "bg-[repeating-linear-gradient(135deg,var(--color-line-strong)_0_2px,transparent_2px_5px)]",
                Some(protocol::flow::FiringStatus::Failed) => "bg-danger",
                _ if firing.requests.iter().any(|request| request.failed > 0) => "bg-danger",
                _ => "bg-line-strong",
            };
            // A firing too quick to see at this scale still gets a bar a reader can find, kept
            // inside the axis so a bar at the end never scrolls the timeline sideways.
            let bar = |from: f64, until: f64, class| {
                let left = scale(from);
                let width = (scale(until) - left).max(BAR_LEAST);
                (left.min((w - width).max(0.0)), width, class)
            };
            let mut bars: Vec<_> = single
                .iter()
                .map(|firing| bar(firing.started_ms, firing.ended_ms.unwrap_or(end), class_of(firing)))
                .collect();
            let mut ticks: Vec<f64> = run
                .fold
                .ticks
                .iter()
                .filter(|tick| tick.node == *id)
                .map(|tick| scale(tick.t_ms))
                .collect();
            if let Some(first) = looped.first() {
                let until = looped
                    .iter()
                    .map(|firing| firing.ended_ms.unwrap_or(end))
                    .fold(first.started_ms, f64::max);
                let class = looped
                    .iter()
                    .map(|firing| class_of(firing))
                    .find(|class| *class != "bg-line-strong")
                    .unwrap_or("bg-line-strong");
                bars.push(bar(first.started_ms, until, class));
                ticks.extend(looped.iter().map(|firing| scale(firing.started_ms)));
            }
            (id.clone(), title.clone(), bars, ticks)
        })
        .collect();
    drop(runs);
    drop(replayed);
    let at = move |x: f64| {
        let rect = lanes.peek().as_ref().map(|element| element.get_bounding_client_rect());
        rect.map_or(0.0, |rect| (x - rect.left()) / rect.width().max(1.0) * span)
    };
    let marks: Vec<(f64, String, &'static str)> = (0..=SCALE_STEPS)
        .map(|step| {
            let t = span * f64::from(step) / f64::from(SCALE_STEPS);
            let align = match step {
                0 => "",
                SCALE_STEPS => "-translate-x-full",
                _ => "-translate-x-1/2",
            };
            (scale(t), duration(t), align)
        })
        .collect();

    rsx! {
        div { id: "flow-timeline", class: "flex min-h-0 min-w-0 flex-1 overflow-x-hidden overflow-y-auto",
            div { class: "flex shrink-0 flex-col",
                div { class: "h-row shrink-0 border-b border-line/50" }
                for (id, title, _, _) in lanes_data.iter() {
                    div { key: "{id}", class: LANE_LABEL, "{title}" }
                }
            }
            div {
                id: "flow-timeline-axis",
                class: "relative min-w-0 flex-1 cursor-col-resize touch-none",
                onmounted: move |event| lanes.set(dom::element_of(&event.data())),
                onresize: move |event| {
                    if let Ok(size) = event.data().get_content_box_size() {
                        width.set(size.width);
                    }
                },
                onpointerdown: move |event: PointerEvent| {
                    dom::capture_pointer(&event);
                    pressed.set(true);
                    scrub_to(state, session, at(event.client_coordinates().x));
                },
                onpointermove: move |event: PointerEvent| {
                    if pressed() {
                        scrub_to(state, session, at(event.client_coordinates().x));
                    }
                },
                onpointerup: move |_| pressed.set(false),
                onpointercancel: move |_| pressed.set(false),
                div { id: "flow-timeline-scale", class: "relative h-row border-b border-line/50",
                    for (index, (x, label, align)) in marks.iter().enumerate() {
                        span {
                            key: "{index}",
                            class: "pointer-events-none absolute top-1/2 -translate-y-1/2 font-mono text-2xs whitespace-nowrap text-ink-faint tabular-nums {align}",
                            style: "left: {x}px",
                            "{label}"
                        }
                    }
                }
                for (id, _, bars, ticks) in lanes_data.iter() {
                    div {
                        key: "{id}",
                        class: "relative h-row border-b border-line/50",
                        "data-lane": "{id}",
                        "data-ticks": "{ticks.len()}",
                        for (index, (left, bar_width, class)) in bars.iter().enumerate() {
                            span {
                                key: "{index}",
                                class: "absolute top-1/2 h-2 -translate-y-1/2 rounded-xs {class}",
                                style: "left: {left}px; width: {bar_width}px",
                            }
                        }
                        for (index, tick) in ticks.iter().enumerate() {
                            span {
                                key: "t{index}",
                                class: "absolute top-1/2 h-3 w-px -translate-y-1/2 bg-ink-dim",
                                style: "left: {tick}px",
                            }
                        }
                    }
                }
                if let Some(x) = cursor {
                    span { class: "pointer-events-none absolute inset-y-0 w-px bg-accent", style: "left: {x}px" }
                }
            }
        }
    }
}

/// Scrubs the run shown to the last event at or before `t_ms`.
fn scrub_to(mut state: FlowState, session: SessionStore, t_ms: f64) {
    let seq = {
        let runs = session.flow_runs.peek();
        let replayed = state.replayed.peek();
        let file = state.node_id.peek();
        shown_run(&runs, &replayed, &state.pick.peek(), &file).and_then(|run| {
            run.seq_at(t_ms)
                .or_else(|| run.events.first().map(|envelope| envelope.seq))
        })
    };
    if let Some(seq) = seq {
        state.scrub.set(Some(seq));
    }
}

/// Beside the list: the picked log row's firing, or until one is picked, how the run ended, so a
/// short log never leaves the drawer empty. A narrow drawer keeps its width for the log and shows
/// only a picked firing, in half of it.
#[component]
fn Detail(narrow: bool) -> Element {
    let state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let runs = session.flow_runs.read();
    let replayed = state.replayed.read();
    let file = state.node_id.read().clone();
    let Some(run) = shown_run(&runs, &replayed, &state.pick.read(), &file) else {
        return rsx! {};
    };
    let type_of = |node: &str| {
        state
            .draft
            .read()
            .as_ref()
            .and_then(|draft| draft.view.as_ref())
            .and_then(|view| view.nodes.iter().find(|view| view.id == node))
            .map(|view| view.type_id.clone())
            .unwrap_or_default()
    };
    let picked = state
        .row
        .read()
        .and_then(|seq| run.rows.iter().find(|row| row.seq == seq));
    let body = match picked {
        Some(row) => {
            let firing = row.firing.and_then(|number| {
                run.fold
                    .reader
                    .digest
                    .firings
                    .iter()
                    .find(|firing| firing.node == row.node && firing.firing == number)
            });
            let title = title_of(state, &row.node);
            rsx! {
                p { class: "text-sm text-ink", "{title}" }
                match firing {
                    Some(firing) => firing_detail(state, run, firing, &type_of(&row.node)),
                    None => rsx! { p { class: "text-xs text-ink-dim", "{row.detail}" } },
                }
            }
        }
        None => {
            let culprit = run.fold.stop.as_ref().and_then(stopped_at);
            let firing = culprit.and_then(|node| run.fold.latest(node));
            let facts = run_facts(run);
            rsx! {
                // A live run's sentence is only "Running.", so it is the heading itself.
                if run.live {
                    p { id: "flow-stop", class: "text-sm text-ink", "{run.sentence()}" }
                } else {
                    p { class: "text-sm text-ink", "How it ended" }
                    p { id: "flow-stop", class: "text-xs break-words text-ink", "{run.sentence()}" }
                }
                dl { class: "grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-xs",
                    for (term, value) in facts {
                        dt { key: "{term}", class: "text-ink-faint", "{term}" }
                        dd { class: "min-w-0 truncate text-ink tabular-nums", "{value}" }
                    }
                }
                if let (Some(node), Some(firing)) = (culprit, firing) {
                    p { class: "pt-2 text-sm text-ink", {title_of(state, node)} }
                    {firing_detail(state, run, firing, &type_of(node))}
                } else {
                    p { class: "text-xs text-ink-faint", "Pick a row to see its firing." }
                }
            }
        }
    };
    rsx! {
        aside {
            id: "flow-detail",
            class: if narrow { "flex w-1/2 shrink-0 flex-col gap-2 overflow-y-auto border-l border-line p-gutter" } else { "flex w-80 shrink-0 flex-col gap-2 overflow-y-auto border-l border-line p-gutter" },
            {body}
        }
    }
}

/// The node a run stopped at, when its stop names one.
fn stopped_at(stop: &StopReason) -> Option<&str> {
    match stop {
        StopReason::NodeFailed { node, .. }
        | StopReason::TestsFailed { node, .. }
        | StopReason::Stuck { node, .. }
        | StopReason::LoopLimit { node, .. } => Some(node),
        _ => None,
    }
}

/// When the run started and what it ran with. How long it took and how much fired are in the
/// sentence above them, so they are not said again.
fn run_facts(run: &Run) -> Vec<(&'static str, String)> {
    let mut facts = vec![("Started", dom::local_clock(run.started))];
    if let Some(FlowEvent::RunStart {
        scenario, environment, ..
    }) = run.events.first().map(|envelope| &envelope.event)
    {
        facts.push((
            "Environment",
            environment.clone().unwrap_or_else(|| NO_ENVIRONMENT.to_owned()),
        ));
        if let Some(scenario) = scenario {
            facts.push(("Scenario", scenario.clone()));
        }
    }
    facts
}
