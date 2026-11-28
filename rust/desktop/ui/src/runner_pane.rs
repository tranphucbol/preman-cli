//! The collection runner. Port of `panes/RunnerPane.tsx`.
//!
//! Four options, a live list, a summary and an export, and not one line of run semantics of its
//! own: the four fields are the ones the CLI's flags fill in, the outcome is the one core
//! aggregated, and both report formats are rendered by the engine from the outcome it holds.
//!
//! The list is windowed, because a fifty-request collection over a hundred data rows is five
//! thousand rows arriving one at a time. The detail beside it is the same `ResponseView` a request
//! tab uses.

use dioxus::prelude::*;
use protocol::{CatalogNodeKind, DialogAsk, EngineCall, ReportFormat, RunAcknowledgement, RunArgs, RunReportText};

use crate::controls::{Banner, BannerPresence, BannerTone, Button, IconButton, status_tag};
use crate::icons::{self, ICON_SIZE, glyph};
use crate::model::response::{duration_of, exit_label, exit_tone, format_duration, test_totals, tone_class};
use crate::model::runs::{RequestStatus, Run};
use crate::model::stream::row_window;
use crate::response_pane::ResponseView;
use crate::session::SessionStore;
use crate::shell::{AppearanceStore, Handle, clamp_share};
use crate::workspace::WorkspaceStore;

const OVERSCAN: usize = 12;
const LIST_MIN: f64 = 0.20;
const DETAIL_MIN: f64 = 0.25;
/// Iterations are zero-based on the wire, so a row's ordinal is its iteration plus one.
const SINGLE_ITERATION: u32 = 1;
const NO_DELAY_MS: f64 = 0.0;
const IDLE_HINT: &str = "Nothing has run yet.";
const NOT_RUNNABLE_HINT: &str = "Only a collection or a folder can be run.";
const DATA_HINT: &str = "One iteration per row";
const ITERATIONS_PLACEHOLDER: &str = "auto";
const HINT_CLASS: &str = "p-gutter text-xs text-ink-faint";
const OPTION_LABEL: &str = "flex items-center gap-1.5 text-2xs text-ink-dim";
/// `Field`'s classes on a controlled input: these four are read by the button beside them, and an
/// iterations box that committed on blur would run the old count for anyone who clicked through.
const NUMBER_FIELD: &str = "h-control-lg w-full min-w-0 rounded-sm border border-line-strong bg-control px-2 text-xs text-ink transition-[color,background-color,border-color] duration-(--duration-press) ease-out placeholder:text-ink-faint disabled:text-ink-faint";
/// The viewport before the scroll container has reported one: enough rows for a tall window.
const FALLBACK_VIEWPORT_PX: f64 = 1200.0;

fn format_label(format: ReportFormat) -> &'static str {
    match format {
        ReportFormat::Json => "JSON",
        ReportFormat::Junit => "JUnit",
    }
}

/// The last segment of a path, whichever separator the platform used: the pane is narrow and the
/// directory is not the answer.
fn file_tail(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// `parseInt` on what was typed: digits up to the first that is not one, after a sign.
fn parse_count(text: &str) -> Option<i64> {
    let text = text.trim();
    let (sign, digits) = match text.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, text.strip_prefix('+').unwrap_or(text)),
    };
    let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
    digits[..end].parse::<i64>().ok().map(|value| sign * value)
}

async fn export(run_id: String, format: ReportFormat) -> Result<(), (String, Vec<String>)> {
    let report = crate::bridge::engine::<RunReportText>(EngineCall::RunReport { run_id, format })
        .await
        .map_err(|error| (error.message, error.details))?;
    let ask = DialogAsk::SaveReport {
        suggested_name: report.suggested_name,
        text: report.text,
    };
    crate::bridge::dialog(&ask)
        .await
        .map(drop)
        .map_err(|error| (error.message, error.details))
}

#[component]
pub fn RunnerPane(node_id: String, on_dismiss: EventHandler<()>) -> Element {
    let workspace = use_context::<WorkspaceStore>();
    let session = use_context::<SessionStore>();
    let node = workspace.tree.read().get(&node_id).cloned();
    let mut run_id = use_signal(|| None::<String>);
    let mut failure = use_signal(|| None::<(String, Vec<String>)>);
    let mut iteration_count = use_signal(|| None::<u64>);
    let mut iteration_data = use_signal(|| None::<String>);
    let mut bail = use_signal(|| false);
    let mut delay = use_signal(|| NO_DELAY_MS);

    let run = run_id().and_then(|id| session.runs.read().run(&id).cloned());
    let running = run.as_ref().is_some_and(|run| !run.done);
    let done = run.as_ref().is_some_and(|run| run.done);
    let runnable = node.as_ref().is_some_and(|node| node.kind != CatalogNodeKind::Request);
    let is_request = node.as_ref().is_some_and(|node| node.kind == CatalogNodeKind::Request);
    let name = node.as_ref().map_or_else(|| node_id.clone(), |node| node.name.clone());

    let start = {
        let node_id = node_id.clone();
        move |_| {
            let node_id = node_id.clone();
            async move {
                // Nobody clicked Send on any request this is about to enter, so no click is owed.
                let mut runs = session.runs;
                runs.write().drop_all_sends();
                let mut args = RunArgs::new(node_id);
                args.environment = session.environment.peek().clone();
                args.iteration_count = *iteration_count.peek();
                args.iteration_data = iteration_data.peek().clone();
                args.bail = Some(*bail.peek());
                args.delay_request_ms = Some(*delay.peek());
                match crate::bridge::engine::<RunAcknowledgement>(EngineCall::Run { args }).await {
                    Ok(acknowledgement) => {
                        failure.set(None);
                        run_id.set(Some(acknowledgement.run_id));
                    }
                    Err(error) => failure.set(Some((error.message, error.details))),
                }
            }
        }
    };
    let cancel = move |_| async move {
        let Some(id) = run_id.peek().clone() else {
            return;
        };
        if let Err(error) = crate::bridge::engine::<serde_json::Value>(EngineCall::Cancel { run_id: id }).await {
            failure.set(Some((error.message, error.details)));
        }
    };
    let pick_data = move |_| async move {
        if let Ok(picked) = crate::bridge::dialog(&DialogAsk::DataFile).await
            && let Some(path) = picked.into_iter().next()
        {
            iteration_data.set(Some(path));
        }
    };

    rsx! {
        div {
            id: "runner-pane",
            class: "flex min-h-0 flex-1 flex-col",
            "data-node": "{node_id}",
            "data-status": if running { "running" } else if done { "done" } else { "idle" },
            div { class: "flex h-tab shrink-0 items-center gap-2 border-b border-line px-gutter",
                span { class: "text-glyph", {icons::run_all()} }
                span { id: "runner-name", class: "truncate text-xs font-medium text-ink", "{name}" }
                div { class: "flex-1" }
                for format in ReportFormat::ALL {
                    Button {
                        key: "{format_label(format)}",
                        id: format!("runner-export-{}", format.extension()),
                        variant: crate::controls::Variant::Quiet,
                        disabled: !done,
                        onclick: move |_| async move {
                            let id = run_id.peek().clone().unwrap_or_default();
                            match export(id, format).await {
                                Ok(()) => failure.set(None),
                                Err(problem) => failure.set(Some(problem)),
                            }
                        },
                        {glyph(icons::EXPORT, ICON_SIZE, "")}
                        "{format_label(format)}"
                    }
                }
                IconButton { id: "runner-close", label: "Close runner", onclick: move |_| on_dismiss.call(()), {glyph(icons::CLOSE, ICON_SIZE, "")} }
            }
            div { class: "flex shrink-0 flex-wrap items-center gap-3 border-b border-line px-gutter py-1.5",
                label { class: OPTION_LABEL,
                    "Iterations"
                    span { class: "w-16",
                        input {
                            id: "runner-iterations",
                            r#type: "number",
                            min: "{SINGLE_ITERATION}",
                            class: NUMBER_FIELD,
                            placeholder: ITERATIONS_PLACEHOLDER,
                            value: iteration_count().map(|count| count.to_string()).unwrap_or_default(),
                            oninput: move |event| {
                                iteration_count.set(parse_count(&event.value()).and_then(|count| u64::try_from(count).ok()));
                            },
                        }
                    }
                }
                label { class: OPTION_LABEL,
                    "Delay"
                    span { class: "w-16",
                        input {
                            id: "runner-delay",
                            r#type: "number",
                            min: "0",
                            class: NUMBER_FIELD,
                            value: "{delay()}",
                            oninput: move |event| {
                                #[expect(clippy::cast_precision_loss, reason = "a delay in ms is far below 2^52")]
                                delay.set(parse_count(&event.value()).map_or(NO_DELAY_MS, |ms| ms as f64));
                            },
                        }
                    }
                    "ms"
                }
                label { class: OPTION_LABEL,
                    input {
                        id: "runner-bail",
                        r#type: "checkbox",
                        class: "size-3 accent-accent",
                        checked: bail(),
                        onchange: move |event| bail.set(event.checked()),
                    }
                    "Stop on failure"
                }
                match iteration_data() {
                    None => rsx! {
                        Button { id: "runner-data-file", variant: crate::controls::Variant::Quiet, onclick: pick_data, "Data file…" }
                    },
                    Some(path) => rsx! {
                        span { class: "flex items-center gap-1 text-2xs text-ink-dim",
                            span { id: "runner-data-name", class: "max-w-48 truncate font-mono", title: "{path}", "{file_tail(&path)}" }
                            span { class: "text-ink-faint", "{DATA_HINT}" }
                            IconButton { label: "Clear data file", onclick: move |_| iteration_data.set(None), {glyph(icons::CLOSE, ICON_SIZE, "")} }
                        }
                    },
                }
                div { class: "flex-1" }
                if running {
                    Button { id: "runner-cancel", variant: crate::controls::Variant::Danger, onclick: cancel, {icons::cancel()} "Cancel" }
                } else {
                    Button { id: "runner-run", variant: crate::controls::Variant::Primary, disabled: !runnable, onclick: start, {icons::send()} "Run" }
                }
            }
            BannerPresence {
                shown: failure(),
                render: move |(message, details): (String, Vec<String>)| rsx! { Banner { tone: BannerTone::Danger, message, details } },
            }
            match run {
                None => rsx! { p { class: HINT_CLASS, if is_request { "{NOT_RUNNABLE_HINT}" } else { "{IDLE_HINT}" } } },
                Some(run) => rsx! {
                    Summary { run: run.clone() }
                    Exchange { run }
                },
            }
        }
    }
}

/// Progress, then the worst outcome, then the warnings, read off the run and never folded here.
#[component]
fn Summary(run: Run) -> Element {
    let totals = run.tests;
    rsx! {
        div { id: "runner-summary", class: "flex shrink-0 flex-wrap items-center gap-3 border-b border-line px-gutter py-1.5 text-2xs",
            span { class: "text-ink-dim",
                span { class: "text-ink", "{run.items.len()}" }
                " of {run.total}"
            }
            if run.iterations > SINGLE_ITERATION {
                span { class: "text-ink-dim", "{run.iterations} iterations" }
            }
            if totals.passed > 0 {
                span { class: "text-ok", "{totals.passed} passed" }
            }
            if totals.failed > 0 {
                span { class: "text-danger", "{totals.failed} failed" }
            }
            if run.cancelled {
                span { class: "text-warn", "cancelled" }
            }
            if let Some(exit_code) = run.exit_code {
                span { id: "runner-exit", class: tone_class(exit_tone(exit_code)), "{exit_label(exit_code)}" }
            }
            if let Some(error) = &run.error {
                span { class: "text-danger", "{error.message}" }
            }
            for warning in run.warnings.iter() {
                span { key: "{warning}", class: "text-warn", "{warning}" }
            }
        }
    }
}

/// The list and the response, side by side.
#[component]
fn Exchange(run: Run) -> Element {
    let session = use_context::<SessionStore>();
    let mut share = use_context::<crate::layout::LayoutStore>().runner;
    let mut width = use_signal(|| 0.0_f64);
    let focused = session.runs.read().focused_request().cloned();
    rsx! {
        div {
            class: "flex min-h-0 flex-1",
            onresize: move |event| {
                if let Ok(size) = event.data().get_content_box_size() {
                    width.set(size.width);
                }
            },
            div { class: "flex min-w-0 flex-col", style: "flex: {share()} 1 0%",
                ItemList { run }
            }
            Handle {
                column: true,
                label: "Resize the runner's list",
                on_drag: move |delta: f64| {
                    let total = *width.peek();
                    if total > 0.0 {
                        let current = *share.peek();
                        share.set(clamp_share(current + delta / total, LIST_MIN, DETAIL_MIN));
                    }
                },
            }
            div { id: "runner-detail", class: "flex min-w-0 flex-col", style: "flex: {1.0 - share()} 1 0%",
                ResponseView { run: focused }
            }
        }
    }
}

#[component]
fn ItemList(run: Run) -> Element {
    let appearance = use_context::<AppearanceStore>();
    let row = appearance.preferences.read().density.tokens().row;
    let mut scroll_top = use_signal(|| 0.0_f64);
    let mut viewport = use_signal(|| FALLBACK_VIEWPORT_PX);
    let heights = vec![row; run.items.len()];
    let window = row_window(&heights, scroll_top(), viewport(), OVERSCAN);
    let iterated = run.iterations > SINGLE_ITERATION;
    rsx! {
        div {
            id: "runner-list",
            class: "min-h-0 flex-1 overflow-auto",
            onscroll: move |event| scroll_top.set(event.data().scroll_top()),
            onresize: move |event| {
                if let Ok(size) = event.data().get_content_box_size() {
                    viewport.set(size.height);
                }
            },
            div { class: "relative w-full", style: "height: {window.total}px",
                for index in window.first..window.last {
                    ItemRow { key: "{run.items[index]}", item_key: run.items[index].clone(), iterated, top: window.tops[index] }
                }
            }
        }
    }
}

/// One request in the run, read by key so a five-thousand-row run repaints the row that changed.
#[component]
fn ItemRow(item_key: String, iterated: bool, top: f64) -> Element {
    let session = use_context::<SessionStore>();
    let runs = session.runs.read();
    let Some(item) = runs.request(&item_key).cloned() else {
        return rsx! {};
    };
    let focused = runs.active_item_key.as_deref() == Some(item_key.as_str());
    drop(runs);
    let status = item.head.as_ref().map(|head| head.status.clone());
    let ms = duration_of(item.head.as_ref());
    let failed = test_totals(&item.tests).failed;
    let surface = if focused { "bg-selected" } else { "hover:bg-hover" };
    rsx! {
        button {
            r#type: "button",
            class: "absolute inset-x-0 flex h-row items-center gap-2 px-gutter text-left {surface}",
            style: "top: {top}px",
            "data-item": "{item.name}",
            onclick: move |_| {
                let mut runs = session.runs;
                runs.write().focus(&item_key);
            },
            if iterated {
                span { class: "w-8 shrink-0 font-mono text-2xs text-ink-faint", "#{item.iteration + SINGLE_ITERATION}" }
            }
            span { class: "min-w-0 flex-1 truncate text-xs text-ink", "{item.name}" }
            if failed > 0 {
                span { class: "shrink-0 text-2xs text-danger", "{failed}" }
            }
            match status {
                None => rsx! {
                    span { class: "shrink-0 text-2xs text-ink-faint", if item.status == RequestStatus::Running { "…" } }
                },
                Some(status) => status_tag(&status),
            }
            if let Some(ms) = ms {
                span { class: "w-12 shrink-0 text-right text-2xs text-ink-faint", "{format_duration(ms)}" }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_a_path_when_shown_then_only_its_last_segment_is() {
        assert_eq!(file_tail("/data/rows.csv"), "rows.csv");
        assert_eq!(file_tail("C:\\data\\rows.json"), "rows.json");
        assert_eq!(file_tail("rows.csv"), "rows.csv");
    }

    #[test]
    fn given_typed_text_when_parsed_then_it_reads_as_parse_int_does() {
        assert_eq!(parse_count("3"), Some(3));
        assert_eq!(parse_count("12abc"), Some(12));
        assert_eq!(parse_count("-2"), Some(-2));
        assert_eq!(parse_count(""), None);
        assert_eq!(parse_count("abc"), None);
    }
}
