//! The flow tab's run drawer: which run is shown, why it stopped, and its events as a timeline of
//! lanes or as the log the CLI prints. Dragging along the timeline scrubs the canvas back to that
//! moment; a log row opens its firing beside the list.

use dioxus::prelude::*;
use futures_util::FutureExt;
use protocol::flow::log::Row;
use protocol::history::{FlowRunQuery, FlowRunRow};

use crate::bridge;
use crate::controls::{Button, Choice, CopyButton, CopyRead, Segment, Segmented, Select, Tier, Variant, hint};
use crate::dom;
use crate::flow_editor::{FlowState, InspectorTab, Pick, Selection, shown_run};
use crate::flow_inspector::{firing_detail, log_tone_class, title_of};
use crate::model::flow::run::{Run, log_text};
use crate::model::stream::row_window;
use crate::session::SessionStore;
use crate::shell::AppearanceStore;
use crate::workspace::WorkspaceStore;

/// One node's lane: its id, title, bars as (left, width, class) and ticks.
type Lane = (String, String, Vec<(f64, f64, &'static str)>, Vec<f64>);

const LOG: &str = "#flow-log";
const OVERSCAN: usize = 8;
const FOLLOW_THRESHOLD_PX: f64 = 40.0;
/// Runs of this flow the picker lists from history.
const HISTORY_LIMIT: u32 = 20;
const SESSION_PREFIX: &str = "s:";
const HISTORY_PREFIX: &str = "h:";
const LOG_ROW: &str = "absolute inset-x-0 flex h-row cursor-default items-center gap-3 px-2 text-left text-xs";
const LANE_LABEL: &str = "flex h-row w-40 shrink-0 items-center truncate px-2 text-xs text-ink";

fn picker_label(started: f64, verdict: &str, ms: Option<f64>) -> String {
    let clock = dom::local_clock(started);
    match ms {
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

#[component]
pub fn RunDrawer(height: f64) -> Element {
    let mut state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let workspace = use_context::<WorkspaceStore>();
    let mut view = use_signal(|| "log".to_owned());

    // History is read again each time a run of this launch ends, so it lists that run too.
    let ended = use_memo(move || {
        let file = state.node_id.read();
        session.flow_runs.read().of(&file).filter(|run| !run.live).count()
    });
    let history = use_resource(move || {
        let _ = ended();
        let root = workspace.root.read().clone();
        let file = state.node_id.read().clone();
        async move {
            let Some(root) = root else {
                return Vec::new();
            };
            let query = FlowRunQuery {
                root,
                file: Some(file),
                limit: Some(HISTORY_LIMIT),
            };
            bridge::flow_runs(&query).await.unwrap_or_default()
        }
    });

    let open_history = move |id: i64| {
        spawn(async move {
            match bridge::flow_run(id).await {
                Ok(Some(record)) => {
                    let row = record.row;
                    let mut run = Run::recorded(row.run_id, row.file, row.started as f64, id, &record.events);
                    run.finish(None);
                    state.replayed.set(Some(run));
                    state.pick.set(Some(Pick::History(id)));
                    state.scrub.set(None);
                    state.row.set(None);
                    state.lineage.set(None);
                }
                Ok(None) => {}
                Err(error) => session.fail(error),
            }
        });
    };

    // Reopened after a relaunch, the flow shows its newest recorded run.
    use_effect(move || {
        let rows = history.read();
        let Some(newest) = rows.as_ref().and_then(|rows| rows.first()) else {
            return;
        };
        let file = state.node_id.peek().clone();
        if state.pick.peek().is_none() && session.flow_runs.peek().of(&file).next().is_none() {
            open_history(newest.id);
        }
    });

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
                picker_label(run.started, run.verdict(), ms),
            )
        })
        .collect();
    if let Some(rows) = history.read().as_ref() {
        for row in rows.iter().filter(|row| !session_ids.contains(&row.run_id)) {
            choices.push(Choice::new(
                format!("{HISTORY_PREFIX}{}", row.id),
                picker_label(row.started as f64, history_verdict(row), row.duration_ms),
            ));
        }
    }
    let value = match (&pick, run) {
        (Some(Pick::History(id)), _) => format!("{HISTORY_PREFIX}{id}"),
        (_, Some(run)) => format!("{SESSION_PREFIX}{}", run.id),
        _ => String::new(),
    };
    let scrubbed = state.scrub.read().is_some();
    let live = run.is_some_and(|run| run.live);
    let follow = (state.follow)();
    let (sentence, sentence_class) = match run {
        Some(run) if run.live => (run.sentence(), "text-ink-dim"),
        Some(run) if run.passed() => (run.sentence(), "text-ink-dim"),
        Some(run) => (run.sentence(), "text-danger"),
        None => (String::new(), "text-ink-dim"),
    };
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
    drop(runs);
    drop(replayed);

    rsx! {
        section {
            id: "flow-drawer",
            "aria-label": "Runs",
            class: "flex min-h-0 shrink-0 flex-col bg-panel",
            style: "height: {height}px",
            div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-2",
                if choices.is_empty() {
                    span { class: "shrink-0 text-xs text-ink-faint", "No runs yet" }
                } else {
                    Select {
                        id: "flow-run-picker",
                        label: "Run",
                        tier: Tier::Chrome,
                        value,
                        choices,
                        on_change: move |value: String| {
                            if let Some(run_id) = value.strip_prefix(SESSION_PREFIX) {
                                state.pick.set(Some(Pick::Session(run_id.to_owned())));
                                state.replayed.set(None);
                                state.scrub.set(None);
                                state.row.set(None);
                                state.lineage.set(None);
                            } else if let Some(id) = value.strip_prefix(HISTORY_PREFIX).and_then(|id| id.parse().ok()) {
                                open_history(id);
                            }
                        },
                    }
                }
                span { id: "flow-stop", class: "min-w-0 flex-1 truncate text-xs {sentence_class}", title: "{sentence}", "{sentence}" }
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
                    segments: vec![
                        Segment { id: "flow-view-timeline".to_owned(), value: "timeline".to_owned(), label: "Timeline".to_owned() },
                        Segment { id: "flow-view-log".to_owned(), value: "log".to_owned(), label: "Log".to_owned() },
                    ],
                    selected: view(),
                    on_pick: move |picked| view.set(picked),
                }
                if live {
                    Button {
                        variant: Variant::Quiet,
                        tier: Tier::Chrome,
                        id: "flow-follow".to_owned(),
                        class: if follow { "text-ink".to_owned() } else { "text-ink-faint".to_owned() },
                        onclick: move |_| {
                            let on = !*state.follow.peek();
                            state.follow.set(on);
                            if on {
                                dom::scroll_to_bottom(LOG);
                            }
                        },
                        "Follow"
                    }
                }
                if has_run {
                    CopyButton { label: "Copy log".to_owned(), read: copy }
                }
            }
            div { class: "flex min-h-0 flex-1",
                if !has_run {
                    div { class: "flex min-h-0 flex-1 flex-col",
                        {hint("Run the flow with Cmd+Enter; its events show here.")}
                    }
                } else if view() == "timeline" {
                    Timeline {}
                } else {
                    LogList {}
                }
                Detail {}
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
    let window = row_window(&vec![row; rows.len()], scroll_top(), viewport(), OVERSCAN);
    let shown: Vec<(f64, Row)> = (window.first..window.last)
        .filter_map(|index| Some((window.tops[index], rows.get(index)?.clone())))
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
                for (top, entry) in shown {
                    {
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
                                span { class: "shrink-0 {log_tone_class(entry.tone)}", "{entry.outcome}" }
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
            let bars = run
                .fold
                .firings_of(id)
                .map(|firing| {
                    let until = firing.ended_ms.unwrap_or(end);
                    let class = match firing.status {
                        None => {
                            "bg-[repeating-linear-gradient(135deg,var(--color-line-strong)_0_2px,transparent_2px_5px)]"
                        }
                        Some(protocol::flow::FiringStatus::Failed) => "bg-danger",
                        _ if firing.requests.iter().any(|request| request.failed > 0) => "bg-danger",
                        _ => "bg-line-strong",
                    };
                    let left = scale(firing.started_ms);
                    (left, (scale(until) - left).max(2.0), class)
                })
                .collect();
            let ticks = run
                .fold
                .ticks
                .iter()
                .filter(|tick| tick.node == *id)
                .map(|tick| scale(tick.t_ms))
                .collect();
            (id.clone(), title.clone(), bars, ticks)
        })
        .collect();
    drop(runs);
    drop(replayed);
    let at = move |x: f64| {
        let rect = lanes.peek().as_ref().map(|element| element.get_bounding_client_rect());
        rect.map_or(0.0, |rect| (x - rect.left()) / rect.width().max(1.0) * span)
    };

    rsx! {
        div { id: "flow-timeline", class: "flex min-h-0 min-w-0 flex-1 overflow-y-auto",
            div { class: "flex shrink-0 flex-col",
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
                for (id, _, bars, ticks) in lanes_data.iter() {
                    div { key: "{id}", class: "relative h-row border-b border-line/50", "data-lane": "{id}",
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

/// The picked log row's firing, beside the list.
#[component]
fn Detail() -> Element {
    let state = use_context::<FlowState>();
    let session = use_context::<SessionStore>();
    let Some(seq) = *state.row.read() else {
        return rsx! {};
    };
    let runs = session.flow_runs.read();
    let replayed = state.replayed.read();
    let file = state.node_id.read().clone();
    let Some(run) = shown_run(&runs, &replayed, &state.pick.read(), &file) else {
        return rsx! {};
    };
    let Some(row) = run.rows.iter().find(|row| row.seq == seq) else {
        return rsx! {};
    };
    let type_id = state
        .draft
        .read()
        .as_ref()
        .and_then(|draft| draft.view.as_ref())
        .and_then(|view| view.nodes.iter().find(|node| node.id == row.node))
        .map(|node| node.type_id.clone())
        .unwrap_or_default();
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
        aside { id: "flow-detail", class: "flex w-80 shrink-0 flex-col gap-2 overflow-y-auto border-l border-line p-gutter",
            p { class: "text-sm text-ink", "{title}" }
            match firing {
                Some(firing) => firing_detail(state, run, firing, &type_id),
                None => rsx! { p { class: "text-xs text-ink-dim", "{row.detail}" } },
            }
        }
    }
}
